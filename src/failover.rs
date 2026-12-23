//! Crash failover for a bot that runs as one process: a lock file decides
//! which process runs it, and a session journal lets the process that takes
//! over RESUME the gateway sessions instead of identifying.
//!
//! Start the same program two or more times with the same [`Failover`]
//! directory. One of them becomes the leader and runs the bot; the others
//! wait in [`Failover::lead`]. When the leader stops, however it stops
//! (exit, panic, `SIGKILL`, out of memory), the operating system releases
//! its lock, a waiting process becomes the leader within
//! [`Failover::poll_interval`], reads the sessions the old leader journaled,
//! and resumes them: the bot does not go offline, no IDENTIFY is spent, and
//! Discord replays the events that arrived in between.
//!
//! ```no_run
//! use discordrs::failover::Failover;
//! use discordrs::{gateway_intents, Client, EventHandler, GatewayHandoff};
//!
//! struct Bot;
//! impl EventHandler for Bot {}
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let token = std::env::var("DISCORD_TOKEN")?;
//!
//!     // Returns in the one process that runs the bot; the others wait here.
//!     let leader = Failover::new("/var/lib/my-bot/failover").lead().await?;
//!
//!     // One journal per client (a bot account); the name is its file name.
//!     let mut journal = leader.journal("main").await?;
//!     let handoff = GatewayHandoff::new();
//!     let run = Client::builder(&token, gateway_intents::GUILDS)
//!         .event_handler(Bot)
//!         // What the previous leader left: empty on a first start.
//!         .resume_sessions(journal.take_sessions())
//!         .handoff(handoff.clone())
//!         .start();
//!     // Writes the client's sessions to the journal about once a second.
//!     journal.follow(&handoff);
//!     run.await?;
//!
//!     // The client closed its sessions (a normal shutdown): nothing is left
//!     // to resume.
//!     journal.clear().await?;
//!     Ok(())
//! }
//! ```
//!
//! # What the process that takes over must know
//!
//! It resumes, so everything [`GatewayHandoff`] says about a resumed process
//! holds: it receives RESUMED and **no READY**, and its cache starts empty.
//! Initialisation that runs on READY must also run on RESUMED, or not depend
//! on either.
//!
//! The journal is a checkpoint, written every [`Failover::journal_interval`]
//! (see [`GatewayHandoff::checkpoint`] for the exact meaning):
//!
//! - Events the old leader handled after its last checkpoint are delivered
//!   again (at least once). Handlers must tolerate a repeated event; Discord
//!   rejects a second response to an interaction with error 40060.
//! - A handler call that was running when the old leader stopped is cut off.
//!   Its event is replayed unless it was handed out before the last
//!   checkpoint.
//! - A session that can no longer be resumed (Discord ended it, or the
//!   journal is too old) costs nothing but a warning: the shard identifies
//!   anew and READY follows.
//!
//! # Replacing the leader on purpose
//!
//! For an update, start the new program as a standby, then let the old
//! leader hand its sessions over exactly instead of leaving a checkpoint:
//! request the handoff, wait for the client to stop, and give the sessions
//! to [`SessionJournal::hand_off`]. The standby takes over when the old
//! process releases the lock (drops its [`Leader`] and journals, or exits).
//!
//! # Limits
//!
//! - **One host.** The lock is an operating-system file lock, so every
//!   process must see the same directory on a local file system. Network
//!   file systems often do not implement such locks reliably. For several
//!   hosts, keep your own lease (etcd, Redis, a database) and store
//!   [`GatewayHandoff::checkpoint`] where the other host can read it.
//! - **A leader that hangs keeps the lock.** Only the end of the process
//!   releases it. Detecting a process that is alive but stuck is the job of
//!   whatever supervises it (systemd's watchdog, a container health check);
//!   once that kills the process, a standby takes over.
//! - **Something has to keep a standby running.** This module does not start
//!   processes. Run two units, two containers that share the directory, or a
//!   parent that restarts whichever child exits.
//! - **To stop the bot, stop the standbys first** (or every process at
//!   once). A standby cannot tell a leader that was stopped on purpose from
//!   one that crashed: if the leader ends while a standby still waits, the
//!   standby runs the bot.
//! - **Never delete the lock file** (`leader.lock`) while a process may be
//!   running: a process that creates a new file locks a different file than
//!   the one the leader holds, and then there are two leaders.
//! - With multi-process sharding (`discordrs::sharding::process`) every
//!   child is its own client; this module is for a client whose shards all
//!   run in one process.
//!
//! The design record is `docs/design/gateway-failover.md` in the repository.

use std::fmt;
use std::fs::{DirBuilder, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tracing::info;

use crate::error::DiscordError;
#[cfg(doc)]
use crate::gateway::GatewayHandoff;

mod journal;
mod lock;
#[cfg(test)]
mod tests;

pub use journal::SessionJournal;
use lock::LeaderLock;

/// How often a waiting process looks at the lock unless
/// [`Failover::poll_interval`] says otherwise. A takeover also needs a
/// connection and a RESUME (about half a second against Discord), so a
/// shorter wait would not be noticed, and ten looks a second cost nothing.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// How often a journal is written unless [`Failover::journal_interval`]
/// says otherwise. Events handled within this time before a crash are
/// delivered again, so it is kept short; one small file a second is cheap.
const DEFAULT_JOURNAL_INTERVAL: Duration = Duration::from_secs(1);

/// The shortest interval either setting accepts. A zero interval would turn
/// the wait into a busy loop.
const SHORTEST_INTERVAL: Duration = Duration::from_millis(10);

/// Where the processes of one bot agree on which of them runs it: a
/// directory on a local file system that all of them can write to.
///
/// See the [module docs](self) for the whole picture.
#[derive(Clone, Debug)]
pub struct Failover {
    directory: PathBuf,
    poll_interval: Duration,
    journal_interval: Duration,
}

impl Failover {
    /// Uses `directory` for the lock file and the session journals. It is
    /// created when missing, readable by the bot's user only (the journals
    /// hold session ids, which continue a session together with the token).
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            poll_interval: DEFAULT_POLL_INTERVAL,
            journal_interval: DEFAULT_JOURNAL_INTERVAL,
        }
    }

    /// How often [`lead`](Self::lead) looks whether the leader is gone
    /// (default 100 ms, at least 10 ms). It is the longest a standby waits
    /// after the leader's process ended.
    pub fn poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval.max(SHORTEST_INTERVAL);
        self
    }

    /// How often [`SessionJournal::follow`] writes the sessions (default one
    /// second, at least 10 ms). Events handled within this time before a
    /// crash are delivered again to the process that takes over.
    pub fn journal_interval(mut self, interval: Duration) -> Self {
        self.journal_interval = interval.max(SHORTEST_INTERVAL);
        self
    }

    /// Waits until this process is the leader. Returns at once when no other
    /// process leads. Dropping the future stops waiting.
    ///
    /// Fails when the directory or the lock file cannot be used (missing
    /// permissions, a file system without locks); it does not retry those.
    pub async fn lead(&self) -> Result<Leader, DiscordError> {
        let mut standing_by = false;
        loop {
            if let Some(leader) = self.try_lead().await? {
                return Ok(leader);
            }
            if !standing_by {
                standing_by = true;
                info!(
                    "failover: another process leads; standing by ({})",
                    self.directory.display()
                );
            }
            tokio::time::sleep(self.poll_interval).await;
        }
    }

    /// Becomes the leader if no process is; `None` when another one leads.
    pub async fn try_lead(&self) -> Result<Option<Leader>, DiscordError> {
        let directory = self.directory.clone();
        let Some(lock) = blocking(move || LeaderLock::try_acquire(&directory)).await? else {
            return Ok(None);
        };
        info!(
            "failover: this process leads ({})",
            self.directory.display()
        );
        Ok(Some(Leader {
            lock: Arc::new(lock),
            directory: self.directory.clone(),
            journal_interval: self.journal_interval,
        }))
    }
}

/// Proof that this process is the one that runs the bot.
///
/// It holds the lock until it and every [`SessionJournal`] opened from it
/// are dropped, or the process ends. Keep it for as long as the bot runs:
/// once the lock is released a standby starts the bot as well.
pub struct Leader {
    lock: Arc<LeaderLock>,
    directory: PathBuf,
    journal_interval: Duration,
}

impl Leader {
    /// Opens the journal of the client called `name` and reads the sessions
    /// the previous leader left in it.
    ///
    /// A bot with several clients in one process (several bot accounts)
    /// opens one journal per client. `name` becomes part of the file name:
    /// 1 to 64 ASCII letters, digits, `-` or `_`. A leader opens each name
    /// once.
    ///
    /// A journal that cannot be read (damaged, written by another format
    /// version) is reported with a warning and counts as empty: the client
    /// identifies.
    pub async fn journal(&self, name: &str) -> Result<SessionJournal, DiscordError> {
        SessionJournal::open(
            Arc::clone(&self.lock),
            &self.directory,
            name,
            self.journal_interval,
        )
        .await
    }
}

impl fmt::Debug for Leader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Leader")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

/// Runs file work on the blocking pool: the lock and the journal are plain
/// files, and a slow disk must not stall the runtime's worker threads.
///
/// Dropping the returned future does not stop work that has started; each
/// caller is written so that its work may finish unobserved.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DiscordError> + Send + 'static,
) -> Result<T, DiscordError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => Err(DiscordError::Io(format!(
            "failover: a file task did not finish: {error}"
        ))),
    }
}

fn io_error(action: &str, path: &Path, error: &std::io::Error) -> DiscordError {
    DiscordError::Io(format!(
        "failover: could not {action} {}: {error}",
        path.display()
    ))
}

/// Creates the failover directory when it is missing, for the bot's user
/// only. An existing directory keeps its permissions: it may be one the
/// operator prepared (a shared volume, a group-writable path).
fn create_private_dir(directory: &Path) -> Result<(), DiscordError> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(directory)
        .map_err(|error| io_error("create", directory, &error))
}

/// Files in the failover directory are created for the bot's user only.
/// Elsewhere than on Unix a new file inherits the directory's access
/// control list, and nothing is set here.
fn private_mode(options: &mut OpenOptions) {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    // Keeps the parameter used on every platform, so no build needs a lint
    // exception that another platform's build would not fulfil.
    #[cfg(not(unix))]
    let _: &mut OpenOptions = options;
}
