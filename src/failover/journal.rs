//! The session journal: one file per client that says which gateway
//! sessions the next leader can resume.

use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard as StdMutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use super::lock::LeaderLock;
use super::{blocking, io_error, private_mode};
use crate::error::DiscordError;
use crate::gateway::{GatewayHandoff, GatewaySession};

/// Version of the journal file's format. A file with another version is not
/// read: its client identifies.
const FORMAT_VERSION: u32 = 1;

/// The longest journal name: it is part of a file name.
const MAX_NAME_LEN: usize = 64;

/// A journal file's content.
#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    /// When it was written, in milliseconds since the Unix epoch. For logs
    /// and for people; whether a session can still be resumed is Discord's
    /// decision, not the age's.
    written_at_ms: u64,
    sessions: Vec<GatewaySession>,
}

/// How a write ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stored {
    Written,
    /// The file already holds these sessions.
    Unchanged,
    /// The journal's last word was written: nothing is written after it.
    Sealed,
}

/// The file behind a [`SessionJournal`].
///
/// ```text
/// [Decision Log]
/// - 목적과 의도: 리더의 세션을 다음 리더가 읽을 수 있게 파일로 남긴다. 리더가 어느 순간에 죽어도 파일은
///   온전한 스냅샷 하나를 담고 있어야 하고, 의도한 인계(handoff)나 정상 종료가 남긴 "마지막 말"을 그보다
///   오래된 주기 기록이 덮어쓰면 안 된다.
/// - 기존 구현 및 제약 조건: 3.2.0은 스냅샷 파일을 앱이 관리하게 했다(위치·권한이 배포 환경마다 달라서).
///   크래시 대비 기록은 주기적으로 써야 하고 잠금과 짝이 맞아야 해서(리더만 쓰고, 잠금을 쥔 뒤에만
///   읽는다) 앱마다 다시 만들면 틀리기 쉽다. 파일 쓰기는 blocking pool에서 돌고, 그 작업은 기다리던
///   future가 버려져도 끝까지 실행된다.
/// - 검토한 주요 대안: (1) 제자리 덮어쓰기: 쓰는 도중 죽으면 잘린 파일이 남는다. (2) 임시 파일에 쓰고
///   rename, 매번 fsync: 전원 장애에도 남지만 초당 한 번의 fsync는 디스크에 따라 수십 ms다. (3) 임시 파일
///   + rename, fsync 없음. 쓰기 순서는: (a) 주기 작업을 abort만 한다: 이미 시작한 blocking 쓰기가 마지막
///   말 뒤에 rename될 수 있다. (b) 모든 쓰기를 한 잠금 안에서 하고, 마지막 말을 쓴 뒤에는 봉인한다.
/// - 선택한 방식: (3)과 (b). 위치는 앱이 정하고(`Failover::new`), 파일 형식·권한(0600)·교체는 여기서 한다.
/// - 다른 대안 대신 이 방식을 선택한 이유: 이 저널이 대비하는 것은 프로세스 종료이고, 그때 페이지 캐시의
///   내용은 남는다. 호스트가 꺼지면 세션도 대개 이어받을 수 없고, 깨진 파일은 "세션 없음"으로 읽혀
///   IDENTIFY로 간다(안전한 쪽). (b)는 순서를 실행 순서가 아니라 잠금으로 보장하고, 저널이 리더 잠금을
///   함께 쥐므로 쓰기가 끝나기 전에는 다음 리더가 생기지 않는다.
/// - 장점, 단점 및 영향: 쓰는 동안 std 뮤텍스를 쥔다(blocking pool 안, await 없음). 전원 장애 뒤에는
///   저널을 믿지 않는다. 같은 내용은 다시 쓰지 않으므로 조용한 봇은 디스크를 건드리지 않는다.
/// ```
struct JournalFile {
    name: String,
    path: PathBuf,
    /// Written first and then renamed over `path`, so `path` always holds
    /// one whole record.
    scratch: PathBuf,
    // Held by every write for its whole duration (on the blocking pool,
    // never across an await), by the follower task and by the final write.
    gate: StdMutex<Gate>,
    // Keeps this process the leader for as long as a write may still run.
    lock: Arc<LeaderLock>,
}

struct Gate {
    /// The journal's last word has been written.
    sealed: bool,
    /// What the file holds, when this process knows (it read or wrote it).
    stored: Option<Vec<GatewaySession>>,
}

impl JournalFile {
    /// Reads what the previous leader left. Blocking file calls.
    fn load(&self) -> Vec<GatewaySession> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                warn!(
                    "failover journal `{}`: {} cannot be read ({error}); identifying anew",
                    self.name,
                    self.path.display()
                );
                return Vec::new();
            }
        };
        let record = match serde_json::from_slice::<Record>(&bytes) {
            Ok(record) if record.version == FORMAT_VERSION => record,
            Ok(record) => {
                warn!(
                    "failover journal `{}`: format version {} is not supported (this is {}); \
                     identifying anew",
                    self.name, record.version, FORMAT_VERSION
                );
                return Vec::new();
            }
            Err(error) => {
                warn!(
                    "failover journal `{}`: {} is not a journal ({error}); identifying anew",
                    self.name,
                    self.path.display()
                );
                return Vec::new();
            }
        };
        if !record.sessions.is_empty() {
            info!(
                "failover journal `{}`: {} session(s) to resume, written {:?} ago",
                self.name,
                record.sessions.len(),
                Duration::from_millis(now_ms().saturating_sub(record.written_at_ms))
            );
        }
        self.lock_gate().stored = Some(record.sessions.clone());
        record.sessions
    }

    /// Makes `sessions` the journal's content. With `last`, nothing is
    /// written after it. Blocking file calls.
    fn store(&self, sessions: &[GatewaySession], last: bool) -> Result<Stored, DiscordError> {
        let mut gate = self.lock_gate();
        if gate.sealed {
            return Ok(Stored::Sealed);
        }
        let unchanged = gate.stored.as_deref() == Some(sessions);
        if !unchanged {
            let record = Record {
                version: FORMAT_VERSION,
                written_at_ms: now_ms(),
                sessions: sessions.to_vec(),
            };
            let bytes = serde_json::to_vec(&record)
                .map_err(|error| DiscordError::Json(error.to_string()))?;
            replace_file(&self.scratch, &self.path, &bytes)?;
            gate.stored = Some(record.sessions);
        }
        // Sealed only once the last word is on disk: a failed final write
        // may be tried again.
        gate.sealed = last;
        Ok(if unchanged {
            Stored::Unchanged
        } else {
            Stored::Written
        })
    }

    fn lock_gate(&self) -> StdMutexGuard<'_, Gate> {
        self.gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for JournalFile {
    fn drop(&mut self) {
        self.lock.release_journal(&self.name);
    }
}

/// Writes `bytes` to `scratch` and renames it over `path`, so a reader (the
/// next leader) finds either the old record or the new one, never a part.
fn replace_file(scratch: &Path, path: &Path, bytes: &[u8]) -> Result<(), DiscordError> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    private_mode(&mut options);
    let mut file = options
        .open(scratch)
        .map_err(|error| io_error("open", scratch, &error))?;
    file.write_all(bytes)
        .map_err(|error| io_error("write", scratch, &error))?;
    // Closed before the rename: Windows does not rename an open file.
    drop(file);
    std::fs::rename(scratch, path).map_err(|error| io_error("replace", path, &error))
}

fn now_ms() -> u64 {
    // A clock before 1970 reads as 0; the value is informational.
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO);
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

fn is_valid_name(name: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Stops the follower task when dropped.
struct Follower(JoinHandle<()>);

impl Drop for Follower {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The gateway sessions of one client, kept in a file for the next leader.
///
/// Opened with `Leader::journal`. In order:
///
/// 1. [`take_sessions`](Self::take_sessions): what the previous leader left,
///    for [`ClientBuilder::resume_sessions`](crate::ClientBuilder::resume_sessions).
/// 2. [`follow`](Self::follow): keep the file current while the client runs.
/// 3. When the client has stopped: [`hand_off`](Self::hand_off) after a
///    requested handoff, or [`clear`](Self::clear) after a normal shutdown.
///
/// Dropping the journal without the third step is what a crash looks like:
/// the last checkpoint stays, and the next leader tries to resume from it.
/// After a normal shutdown that attempt fails (Discord ended the sessions),
/// which costs the next leader a warning and about two seconds before it
/// identifies. So call [`clear`](Self::clear).
///
/// The journal keeps its process the leader until it is dropped.
pub struct SessionJournal {
    file: Arc<JournalFile>,
    sessions: Vec<GatewaySession>,
    interval: Duration,
    follower: Option<Follower>,
}

impl SessionJournal {
    pub(super) async fn open(
        lock: Arc<LeaderLock>,
        directory: &Path,
        name: &str,
        interval: Duration,
    ) -> Result<Self, DiscordError> {
        if !is_valid_name(name) {
            return Err(DiscordError::Io(format!(
                "failover: `{name}` cannot name a journal: use 1 to {MAX_NAME_LEN} ASCII \
                 letters, digits, `-` or `_`"
            )));
        }
        if !lock.claim_journal(name) {
            return Err(DiscordError::Io(format!(
                "failover: the journal `{name}` is already open in this process"
            )));
        }
        // From here on dropping `file` gives the name back.
        let file = Arc::new(JournalFile {
            name: name.to_owned(),
            path: directory.join(format!("{name}.sessions.json")),
            scratch: directory.join(format!("{name}.sessions.json.tmp")),
            gate: StdMutex::new(Gate {
                sealed: false,
                stored: None,
            }),
            lock,
        });
        let reader = Arc::clone(&file);
        let sessions = blocking(move || Ok(reader.load())).await?;
        Ok(Self {
            file,
            sessions,
            interval,
            follower: None,
        })
    }

    /// The name it was opened with.
    pub fn name(&self) -> &str {
        &self.file.name
    }

    /// The sessions the previous leader left: its last checkpoint if it
    /// stopped without notice, the exact sessions if it handed off. Empty on
    /// a first start, after a [`clear`](Self::clear), and on later calls.
    ///
    /// The file keeps them until this process has sessions of its own to
    /// write, so a leader that stops before it connected still leaves them
    /// for the next one.
    pub fn take_sessions(&mut self) -> Vec<GatewaySession> {
        std::mem::take(&mut self.sessions)
    }

    /// Writes the sessions of the client that `handoff` is registered with
    /// ([`ClientBuilder::handoff`](crate::ClientBuilder::handoff)) to the
    /// file, every `Failover::journal_interval`, until the journal is
    /// dropped or finished. Nothing is written before the client has
    /// started, and nothing when the sessions have not changed.
    ///
    /// A write that fails is reported once with a warning and tried again at
    /// the next interval; the bot keeps running, with an older checkpoint in
    /// the file. Calling it again replaces the handle that is followed.
    ///
    /// Must be called within a Tokio runtime.
    pub fn follow(&mut self, handoff: &GatewayHandoff) {
        let file = Arc::clone(&self.file);
        let handoff = handoff.clone();
        let interval = self.interval;
        self.follower = Some(Follower(tokio::spawn(async move {
            let mut failing = false;
            loop {
                tokio::time::sleep(interval).await;
                let Some(sessions) = handoff.checkpoint_once_started() else {
                    continue;
                };
                let writer = Arc::clone(&file);
                // Reported once per run of failures and once when it ends:
                // at one write an interval, a disk that stays broken would
                // otherwise fill the log.
                match blocking(move || writer.store(&sessions, false)).await {
                    Ok(_) => {
                        if failing {
                            info!("failover journal `{}`: writing works again", file.name);
                        }
                        failing = false;
                    }
                    Err(error) => {
                        if !failing {
                            warn!(
                                "failover journal `{}`: {error}; trying again every {interval:?}",
                                file.name
                            );
                        }
                        failing = true;
                    }
                }
            }
        })));
    }

    /// Ends the journal with the exact sessions of a requested handoff
    /// ([`GatewayHandoff::take_sessions`]), for the next leader to resume
    /// without repeating an event. Call it once the client has stopped.
    ///
    /// The next leader takes over when this process releases the lock: when
    /// the `Leader` and every journal are dropped, or the process exits.
    pub async fn hand_off(self, sessions: Vec<GatewaySession>) -> Result<(), DiscordError> {
        self.finish(sessions).await
    }

    /// Ends the journal with no sessions: the client closed them (a normal
    /// shutdown), so the next leader identifies.
    pub async fn clear(self) -> Result<(), DiscordError> {
        self.finish(Vec::new()).await
    }

    async fn finish(mut self, sessions: Vec<GatewaySession>) -> Result<(), DiscordError> {
        // The follower may have a write under way that cannot be stopped.
        // The gate makes it finish before this write, and later ones find
        // the journal sealed.
        self.follower = None;
        let writer = Arc::clone(&self.file);
        blocking(move || writer.store(&sessions, true)).await?;
        Ok(())
    }

    /// A write as the follower does it, outliving the journal: what a write
    /// that was already running does after the journal was finished.
    #[cfg(test)]
    pub(super) fn late_writer(
        &self,
    ) -> impl Fn(Vec<GatewaySession>) -> Result<Stored, DiscordError> {
        let file = Arc::clone(&self.file);
        move |sessions| file.store(&sessions, false)
    }
}

impl fmt::Debug for SessionJournal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SessionJournal")
            .field("name", &self.file.name)
            .field("path", &self.file.path)
            .field("sessions_to_resume", &self.sessions.len())
            .field("following", &self.follower.is_some())
            .finish()
    }
}
