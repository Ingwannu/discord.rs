//! A bot that survives the end of its process: run this program twice (or
//! more) with the same `FAILOVER_DIR`. One copy runs the bot, the others
//! wait. Kill the running one (`kill -9`), and a waiting copy takes over its
//! gateway session within about a second: no IDENTIFY, and Discord replays
//! what happened in between.
//!
//! ```sh
//! export DISCORD_TOKEN=...            # a test bot, never a production one
//! export FAILOVER_DIR=/tmp/failover-bot
//! cargo run --example failover_bot --features failover &   # leads
//! cargo run --example failover_bot --features failover &   # stands by
//! ```
//!
//! Something has to keep a standby running after a takeover: a second
//! systemd unit, a second container that shares the directory, or a parent
//! process that restarts whichever copy exits.

use std::sync::Arc;

use discordrs::failover::Failover;
use discordrs::{gateway_intents, Client, Context, EventHandler, GatewayHandoff, ReadyPayload};

struct Bot;

impl EventHandler for Bot {
    /// A first start, or a session that could not be resumed.
    async fn ready(&self, _ctx: Context, ready: &ReadyPayload) {
        println!("[{}] READY as {}", std::process::id(), ready.user.username);
    }

    /// A takeover. No READY arrives and the cache starts empty, so whatever
    /// the bot prepares on READY belongs here as well (or at startup).
    async fn resumed(&self, _ctx: Context) {
        println!(
            "[{}] RESUMED: took over the previous process's session",
            std::process::id()
        );
    }

    async fn message_create(&self, _ctx: Context, message: Arc<discordrs::Message>) {
        // After a takeover the events since the old process's last
        // checkpoint arrive again: a handler must tolerate a repeat.
        println!(
            "[{}] message {} in {}",
            std::process::id(),
            message.id,
            message.channel_id
        );
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("DISCORD_TOKEN")?;
    let directory = std::env::var("FAILOVER_DIR")?;

    println!("[{}] waiting to lead", std::process::id());
    // Returns in exactly one of the processes that share the directory.
    let leader = Failover::new(directory).lead().await?;
    println!("[{}] leading", std::process::id());

    // One journal per client. A bot with several accounts in one process
    // opens one for each (`leader.journal("sub-1")`, ...).
    let mut journal = leader.journal("main").await?;
    let handoff = GatewayHandoff::new();
    let run = Client::builder(
        &token,
        gateway_intents::GUILDS | gateway_intents::GUILD_MESSAGES,
    )
    .event_handler(Bot)
    // What the previous leader left; empty on a first start.
    .resume_sessions(journal.take_sessions())
    .handoff(handoff.clone())
    .start();
    // Keeps the journal current while the client runs.
    journal.follow(&handoff);
    run.await?;

    // The client stopped by itself and closed its sessions: nothing is left
    // for the next leader to resume.
    journal.clear().await?;
    Ok(())
}
