//! The leader lock: an exclusive operating-system lock on one file.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex as StdMutex, MutexGuard as StdMutexGuard};

use tracing::debug;

use super::{create_private_dir, io_error, private_mode};
use crate::error::DiscordError;

/// The lock's file name inside the failover directory.
pub(super) const LOCK_FILE: &str = "leader.lock";

/// The lock a leader holds for as long as it, or anything that may still
/// write a journal, is alive.
///
/// ```text
/// [Decision Log]
/// - 목적과 의도: 같은 봇을 돌리려는 여러 프로세스 가운데 정확히 하나만 리더가 되게 하고, 리더가 어떻게
///   끝나든(정상 종료, panic, SIGKILL, OOM) 다음 프로세스가 곧바로 이어받게 한다.
/// - 기존 구현 및 제약 조건: 리더가 둘이면 같은 게이트웨이 세션을 두 프로세스가 RESUME하고 저널을 서로
///   덮어쓴다. 죽은 리더는 스스로 잠금을 풀 수 없다. 크레이트는 `unsafe`를 금지하고 MSRV가 1.88이라
///   표준 라이브러리의 `File::try_lock`(1.89)을 쓸 수 없다.
/// - 검토한 주요 대안: (1) PID 파일(`create_new`): 죽은 프로세스의 파일이 남아 PID 생존 확인이 필요하고,
///   PID 재사용과 확인-삭제 사이의 경합으로 리더가 둘이 될 수 있다. (2) 만료 시간이 있는 임대(Redis,
///   etcd): 여러 호스트에서 되지만 외부 서비스가 필요하고, 멈췄다 깨어난 리더가 임대를 잃은 줄 모르고
///   계속 도는 문제를 fencing으로 따로 막아야 한다. (3) 포트·소켓 바인드: 다른 프로그램과 충돌하고,
///   유닉스 소켓은 죽은 뒤 파일이 남는다. (4) OS 파일 잠금(flock / LockFileEx).
/// - 선택한 방식: (4), `fs4` 크레이트로. 잠금은 열린 파일에 묶여 있어 프로세스가 끝나면 커널이 푼다.
///   기다리는 쪽은 막히는 잠금 호출 대신 `try_lock`을 주기적으로 부른다(`Failover::poll_interval`).
/// - 다른 대안 대신 이 방식을 선택한 이유: 리더가 죽었는지를 판단하지 않아도 된다(커널이 안다). 그래서
///   오판으로 리더가 둘이 되는 경로가 없다. 막히는 호출은 취소할 수 없어서, 기다리던 프로세스가 종료할 때
///   런타임이 그 스레드를 끝없이 기다리게 된다. 주기 호출은 future를 버리면 끝난다.
/// - 장점, 단점 및 영향: 한 호스트의 로컬 파일 시스템에서만 믿을 수 있다(NFS 등은 구현이 다르다). 멈춘
///   (살아 있지만 일하지 않는) 리더는 잠금을 계속 쥔다. 잠금 파일을 지우면 새 프로세스가 다른 파일을
///   잠그므로 지우지 않는다. 이어받는 데 최대 `poll_interval`이 더 걸린다. `fs4`(유닉스에서 `rustix`)가
///   `failover` 기능의 의존성으로 더해진다.
/// ```
pub(super) struct LeaderLock {
    // Never read: the open file is the lock. The operating system releases
    // it when this is dropped or the process ends.
    _file: File,
    // Names of the journals this leader has open, so one file is never
    // written through two journals. Locked for one insert or remove.
    journals: StdMutex<BTreeSet<String>>,
}

impl LeaderLock {
    /// Takes the lock when no process holds it. Does blocking file calls:
    /// run it on the blocking pool.
    pub(super) fn try_acquire(directory: &Path) -> Result<Option<Self>, DiscordError> {
        create_private_dir(directory)?;
        let path = directory.join(LOCK_FILE);
        let mut options = OpenOptions::new();
        // Created once and then kept: see the Decision Log on deleting it.
        options.read(true).write(true).create(true).truncate(false);
        private_mode(&mut options);
        let mut file = options
            .open(&path)
            .map_err(|error| io_error("open", &path, &error))?;
        // Named in full: from Rust 1.89 `File` has a method of the same name.
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => {}
            Err(fs4::TryLockError::WouldBlock) => return Ok(None),
            Err(fs4::TryLockError::Error(error)) => return Err(io_error("lock", &path, &error)),
        }
        // For a person looking at the directory; nothing reads it back, so a
        // failure to write it changes nothing.
        if let Err(error) = note_holder(&mut file) {
            debug!(
                "failover: could not write the leader's process id to {}: {error}",
                path.display()
            );
        }
        Ok(Some(Self {
            _file: file,
            journals: StdMutex::new(BTreeSet::new()),
        }))
    }

    /// Reserves a journal name; `false` when this leader already has it
    /// open.
    pub(super) fn claim_journal(&self, name: &str) -> bool {
        self.lock_journals().insert(name.to_owned())
    }

    pub(super) fn release_journal(&self, name: &str) {
        self.lock_journals().remove(name);
    }

    fn lock_journals(&self) -> StdMutexGuard<'_, BTreeSet<String>> {
        self.journals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Replaces the lock file's content with this process's id.
fn note_holder(file: &mut File) -> std::io::Result<()> {
    file.set_len(0)?;
    writeln!(file, "{}", std::process::id())
}
