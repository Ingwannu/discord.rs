use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;

use super::journal::Stored;
use super::lock::LOCK_FILE;
use super::*;
use crate::gateway::{GatewayHandoff, GatewaySession};

/// A directory of its own per test, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "discordrs-failover-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // Left over from an earlier run that was killed.
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    /// The failover directory: not created yet, so the tests also cover its
    /// creation.
    fn directory(&self) -> PathBuf {
        self.0.join("failover")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Short intervals, so the tests do not wait for the defaults.
fn failover(scratch: &Scratch) -> Failover {
    Failover::new(scratch.directory())
        .poll_interval(Duration::from_millis(10))
        .journal_interval(Duration::from_millis(10))
}

fn session(id: &str, sequence: u64) -> GatewaySession {
    GatewaySession::for_test(id, sequence, Some("wss://resume.example"), (0, 1), 1)
}

/// The journal file as it is on disk.
fn record(directory: &Path, name: &str) -> Option<Value> {
    let bytes = std::fs::read(directory.join(format!("{name}.sessions.json"))).ok()?;
    Some(serde_json::from_slice(&bytes).unwrap())
}

fn session_ids(record: &Value) -> Vec<String> {
    record["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["session_id"].as_str().unwrap().to_owned())
        .collect()
}

async fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn only_one_process_leads_and_the_next_one_follows_when_it_is_gone() {
    let scratch = Scratch::new("lead");
    let failover = failover(&scratch);
    let leader = failover
        .try_lead()
        .await
        .unwrap()
        .expect("nobody leads yet");
    assert!(
        failover.try_lead().await.unwrap().is_none(),
        "a second holder of the lock would be a second leader"
    );
    assert!(format!("{leader:?}").contains("failover"));

    // A standby waits for as long as the leader lives.
    let standby = tokio::spawn({
        let failover = failover.clone();
        async move { failover.lead().await }
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!standby.is_finished(), "the leader still holds the lock");

    drop(leader);
    let next = tokio::time::timeout(Duration::from_secs(10), standby)
        .await
        .expect("the standby takes over within the poll interval")
        .unwrap()
        .unwrap();
    assert!(failover.try_lead().await.unwrap().is_none());
    drop(next);
    assert!(failover.try_lead().await.unwrap().is_some());
}

#[tokio::test]
async fn a_standby_that_stops_waiting_takes_nothing() {
    let scratch = Scratch::new("cancel");
    let failover = failover(&scratch);
    let leader = failover.try_lead().await.unwrap().unwrap();
    let standby = tokio::spawn({
        let failover = failover.clone();
        async move { failover.lead().await.map(drop) }
    });
    tokio::time::sleep(Duration::from_millis(40)).await;
    standby.abort();
    assert!(standby.await.unwrap_err().is_cancelled());
    drop(leader);
    assert!(
        failover.try_lead().await.unwrap().is_some(),
        "the cancelled standby left no lock behind"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn the_directory_and_its_files_are_for_the_bots_user_only() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("modes");
    let failover = failover(&scratch);
    let leader = failover.lead().await.unwrap();
    let journal = leader.journal("main").await.unwrap();
    journal.hand_off(vec![session("a", 1)]).await.unwrap();

    let directory = scratch.directory();
    let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(directory.clone()), 0o700);
    assert_eq!(mode(directory.join(LOCK_FILE)), 0o600);
    assert_eq!(mode(directory.join("main.sessions.json")), 0o600);
    assert_eq!(
        std::fs::read_to_string(directory.join(LOCK_FILE)).unwrap(),
        format!("{}\n", std::process::id()),
        "who leads, for a person looking at the directory"
    );
    assert!(
        !directory.join("main.sessions.json.tmp").exists(),
        "the scratch file was renamed into place"
    );
}

#[tokio::test]
async fn a_handed_off_journal_is_what_the_next_leader_resumes() {
    let scratch = Scratch::new("handoff");
    let failover = failover(&scratch);

    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    assert_eq!(journal.name(), "main");
    assert!(journal.take_sessions().is_empty(), "a first start");
    assert!(format!("{journal:?}").contains("following: false"));
    let exact = vec![session("session-a", 12)];
    journal.hand_off(exact.clone()).await.unwrap();
    drop(leader);

    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    assert_eq!(journal.take_sessions(), exact);
    assert!(
        journal.take_sessions().is_empty(),
        "handed out once; the file keeps them for a leader that stops early"
    );
    drop((journal, leader));

    // That leader stopped before it had sessions of its own: the next one
    // still finds them.
    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    assert_eq!(journal.take_sessions(), exact);

    // A normal shutdown leaves nothing to resume.
    journal.clear().await.unwrap();
    drop(leader);
    let leader = failover.lead().await.unwrap();
    assert!(leader
        .journal("main")
        .await
        .unwrap()
        .take_sessions()
        .is_empty());
    let on_disk = record(&scratch.directory(), "main").unwrap();
    assert_eq!(on_disk["version"], 1);
    assert_eq!(on_disk["sessions"], serde_json::json!([]));
}

#[tokio::test]
async fn each_client_has_its_own_journal() {
    let scratch = Scratch::new("names");
    let failover = failover(&scratch);
    let leader = failover.lead().await.unwrap();
    let main = leader.journal("main").await.unwrap();
    let sub = leader.journal("sub-bot_1").await.unwrap();

    let again = leader.journal("main").await.unwrap_err();
    assert!(
        again.to_string().contains("already open"),
        "one file must not be written through two journals: {again}"
    );
    for name in ["", "../main", "a/b", "a.b", "이름", &"x".repeat(65)] {
        let error = leader.journal(name).await.unwrap_err();
        assert!(
            error.to_string().contains("cannot name a journal"),
            "{name:?}: {error}"
        );
    }
    assert!(leader.journal(&"x".repeat(64)).await.is_ok());

    main.hand_off(vec![session("main-session", 1)])
        .await
        .unwrap();
    sub.hand_off(vec![session("sub-session", 2)]).await.unwrap();
    // Finished journals give their names back.
    let mut main = leader.journal("main").await.unwrap();
    let mut sub = leader.journal("sub-bot_1").await.unwrap();
    assert_eq!(main.take_sessions()[0].session_id(), "main-session");
    assert_eq!(sub.take_sessions()[0].session_id(), "sub-session");
}

#[tokio::test]
async fn the_follower_writes_the_clients_checkpoints() {
    let scratch = Scratch::new("follow");
    let failover = failover(&scratch);
    let directory = scratch.directory();

    // What a previous leader left.
    let leader = failover.lead().await.unwrap();
    leader
        .journal("main")
        .await
        .unwrap()
        .hand_off(vec![session("old", 5)])
        .await
        .unwrap();
    drop(leader);

    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    let handoff = GatewayHandoff::new();
    journal.follow(&handoff);
    assert!(format!("{journal:?}").contains("following: true"));

    // The client has not started: its empty checkpoint means "unknown", and
    // must not replace what the previous leader left.
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        session_ids(&record(&directory, "main").unwrap()),
        vec!["old"]
    );

    // The client starts with the inherited session, then gets its own.
    handoff.begin([&session("old", 5)]);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let untouched = record(&directory, "main").unwrap();
    assert_eq!(session_ids(&untouched), vec!["old"]);

    let shard = handoff.shard_checkpoint(0);
    drop(shard);
    eventually(
        "the journal is empty once the shard lost its session",
        || session_ids(&record(&directory, "main").unwrap()).is_empty(),
    )
    .await;
    assert_ne!(
        record(&directory, "main").unwrap()["written_at_ms"],
        untouched["written_at_ms"]
    );

    // Unchanged sessions are not written again.
    let before = record(&directory, "main").unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(record(&directory, "main").unwrap(), before);

    // Following another handle replaces the first.
    let other = GatewayHandoff::new();
    other.begin([&session("other", 9)]);
    journal.follow(&other);
    eventually("the journal follows the new handle", || {
        session_ids(&record(&directory, "main").unwrap()) == ["other"]
    })
    .await;
}

/// A journal dropped without a last word (a panic unwinding through `main`,
/// an early return) must stop following: its follower holds the journal's
/// file, and with it the leader lock, so a follower that kept running would
/// keep the process the leader, and keep writing, with nothing left to stop
/// it.
#[tokio::test]
async fn a_dropped_journal_stops_following_and_gives_up_the_lead() {
    let scratch = Scratch::new("drop-follow");
    let failover = failover(&scratch);
    let directory = scratch.directory();
    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    let handoff = GatewayHandoff::new();
    handoff.begin([&session("a", 1)]);
    let shard = handoff.shard_checkpoint(0);
    journal.follow(&handoff);
    eventually("the follower wrote the session", || {
        record(&directory, "main").is_some_and(|record| session_ids(&record) == ["a"])
    })
    .await;

    drop(journal);
    drop(leader);
    let next = tokio::time::timeout(Duration::from_secs(5), failover.lead())
        .await
        .expect("the follower stopped with its journal and let go of the lock")
        .unwrap();

    // The client's sessions change; nobody follows them any more.
    drop(shard);
    assert!(handoff.checkpoint().is_empty());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        session_ids(&record(&directory, "main").unwrap()),
        vec!["a"],
        "the dropped journal's follower wrote again"
    );
    drop(next);
}

/// A write of the follower that is already running cannot be stopped. It
/// must not land after the journal's last word, and the process must stay
/// the leader until it has ended.
#[tokio::test]
async fn nothing_is_written_after_the_last_word() {
    let scratch = Scratch::new("seal");
    let failover = failover(&scratch);
    let directory = scratch.directory();
    let leader = failover.lead().await.unwrap();
    let journal = leader.journal("main").await.unwrap();

    let late_write = journal.late_writer();
    assert_eq!(
        late_write(vec![session("checkpoint", 3)]).unwrap(),
        Stored::Written
    );
    assert_eq!(
        late_write(vec![session("checkpoint", 3)]).unwrap(),
        Stored::Unchanged
    );
    assert_eq!(
        late_write(vec![session("checkpoint", 4)]).unwrap(),
        Stored::Written
    );

    journal.hand_off(vec![session("exact", 9)]).await.unwrap();
    assert_eq!(
        late_write(vec![session("checkpoint", 5)]).unwrap(),
        Stored::Sealed
    );
    let on_disk = record(&directory, "main").unwrap();
    assert_eq!(session_ids(&on_disk), vec!["exact"]);
    assert_eq!(on_disk["sessions"][0]["sequence"], 9);

    drop(leader);
    assert!(
        failover.try_lead().await.unwrap().is_none(),
        "a write may still be running: the lock is kept"
    );
    drop(late_write);
    assert!(failover.try_lead().await.unwrap().is_some());
}

#[tokio::test]
async fn a_journal_that_cannot_be_read_counts_as_empty() {
    let scratch = Scratch::new("damaged");
    let failover = failover(&scratch);
    let directory = scratch.directory();
    let leader = failover.lead().await.unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.join(format!("{name}.sessions.json")), content).unwrap();
    };

    write(
        "cut",
        r#"{"version":1,"written_at_ms":1,"sessions":[{"session_"#,
    );
    write("newer", r#"{"version":2,"written_at_ms":1,"sessions":[]}"#);
    std::fs::create_dir(directory.join("folder.sessions.json")).unwrap();
    for name in ["cut", "newer", "folder", "missing"] {
        let mut journal = leader.journal(name).await.unwrap();
        assert!(journal.take_sessions().is_empty(), "{name}");
    }

    // The next write replaces a damaged file.
    drop(leader);
    let leader = failover.lead().await.unwrap();
    leader
        .journal("cut")
        .await
        .unwrap()
        .hand_off(vec![session("repaired", 1)])
        .await
        .unwrap();
    assert_eq!(
        session_ids(&record(&directory, "cut").unwrap()),
        vec!["repaired"]
    );

    // A file that cannot be replaced is an error for the caller.
    let error = leader
        .journal("folder")
        .await
        .unwrap()
        .hand_off(vec![session("x", 1)])
        .await
        .unwrap_err();
    assert!(error.to_string().contains("failover: could not"), "{error}");
}

#[tokio::test]
async fn a_failing_journal_is_reported_and_recovers() {
    let scratch = Scratch::new("recover");
    let failover = failover(&scratch);
    let directory = scratch.directory();
    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    // A directory where the file belongs: every write fails.
    std::fs::create_dir(directory.join("main.sessions.json")).unwrap();
    let handoff = GatewayHandoff::new();
    handoff.begin([&session("a", 1)]);
    journal.follow(&handoff);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(directory.join("main.sessions.json").is_dir());

    std::fs::remove_dir(directory.join("main.sessions.json")).unwrap();
    eventually("the follower writes once the path is free", || {
        record(&directory, "main").is_some_and(|record| session_ids(&record) == ["a"])
    })
    .await;
}

#[tokio::test]
async fn a_directory_that_cannot_be_used_is_an_error() {
    let scratch = Scratch::new("unusable");
    std::fs::create_dir_all(&scratch.0).unwrap();
    // A file where the directory should be.
    std::fs::write(scratch.directory(), b"not a directory").unwrap();
    let error = failover(&scratch).lead().await.unwrap_err();
    assert!(error.to_string().contains("failover: could not"), "{error}");
}

#[test]
fn intervals_have_a_floor() {
    let failover = Failover::new("unused")
        .poll_interval(Duration::ZERO)
        .journal_interval(Duration::ZERO);
    assert_eq!(failover.poll_interval, Duration::from_millis(10));
    assert_eq!(failover.journal_interval, Duration::from_millis(10));
    let defaults = Failover::new("unused");
    assert_eq!(defaults.poll_interval, Duration::from_millis(100));
    assert_eq!(defaults.journal_interval, Duration::from_secs(1));
}

const CHILD_ENTRY_TEST: &str = "failover::tests::leader_child_entry_point";
const CHILD_DIRECTORY: &str = "DISCORDRS_FAILOVER_TEST_DIRECTORY";

/// Body of the child process for the test below: leads, journals a session,
/// and never stops by itself. In a normal test run the variable is not set
/// and this passes at once.
#[tokio::test]
async fn leader_child_entry_point() {
    let Ok(directory) = std::env::var(CHILD_DIRECTORY) else {
        return;
    };
    let failover = Failover::new(directory)
        .poll_interval(Duration::from_millis(10))
        .journal_interval(Duration::from_millis(10));
    let leader = failover.lead().await.unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    let handoff = GatewayHandoff::new();
    handoff.begin([&session("from-the-child", 7)]);
    journal.follow(&handoff);
    std::future::pending::<()>().await;
}

/// The whole point, with a real process: a leader that is killed (no code
/// of its own runs any more) is replaced, and the next leader finds its
/// sessions.
#[tokio::test]
async fn a_killed_leader_is_replaced_and_its_sessions_are_resumed() {
    let scratch = Scratch::new("kill");
    let failover = failover(&scratch);
    let directory = scratch.directory();
    let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([
            CHILD_ENTRY_TEST,
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_DIRECTORY, &directory)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    eventually("the child leads and has journaled its session", || {
        record(&directory, "main").is_some_and(|record| session_ids(&record) == ["from-the-child"])
    })
    .await;
    assert!(
        failover.try_lead().await.unwrap().is_none(),
        "the child leads"
    );

    let standby = tokio::spawn({
        let failover = failover.clone();
        async move { failover.lead().await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!standby.is_finished());

    // SIGKILL on Unix, TerminateProcess on Windows.
    child.kill().await.unwrap();
    let leader = tokio::time::timeout(Duration::from_secs(10), standby)
        .await
        .expect("the standby takes over once the leader's process is gone")
        .unwrap()
        .unwrap();
    let mut journal = leader.journal("main").await.unwrap();
    let sessions = journal.take_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_id(), "from-the-child");
    assert_eq!(sessions[0].sequence(), 7);
}
