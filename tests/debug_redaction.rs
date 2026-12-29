//! Regression tests: secrets must not appear in `Debug` output, matching
//! the redaction already applied to interaction and OAuth2 tokens.

#![allow(clippy::unwrap_used, reason = "a failed expectation fails the test")]

use discordrs::{ActivitySecrets, GuildId, ReadyPayload, VoiceServerUpdate, Webhook};
#[cfg(feature = "voice")]
use discordrs::{ChannelId, VoiceConnectionConfig, VoiceConnectionState};

const SECRET: &str = "super-secret-value-12345";

fn assert_redacted<T: std::fmt::Debug>(value: &T) {
    let debug = format!("{value:?}");
    assert!(!debug.contains(SECRET), "secret leaked in Debug: {debug}");
    assert!(debug.contains("[redacted]"), "no redaction marker: {debug}");
}

#[test]
fn voice_server_update_debug_redacts_token() {
    assert_redacted(&VoiceServerUpdate {
        guild_id: GuildId::try_new(1).unwrap(),
        token: SECRET.to_string(),
        endpoint: Some("wss://example.invalid".to_string()),
    });
}

#[test]
fn webhook_debug_redacts_token_and_url() {
    assert_redacted(&Webhook {
        token: Some(SECRET.to_string()),
        url: Some(format!("https://discord.com/api/webhooks/123/{SECRET}")),
        ..Webhook::default()
    });
}

#[cfg(feature = "voice")]
#[test]
fn voice_connection_debug_redacts_token() {
    let config =
        VoiceConnectionConfig::new(GuildId::try_new(1).unwrap(), ChannelId::try_new(2).unwrap())
            .session_id("session")
            .token(SECRET);
    assert_redacted(&config);
    assert_redacted(&VoiceConnectionState::from_config(config));
}

#[test]
fn activity_secrets_debug_redacts_secrets() {
    assert_redacted(&ActivitySecrets {
        join: Some(SECRET.to_string()),
        spectate: Some(SECRET.to_string()),
        match_secret: Some(SECRET.to_string()),
    });
}

#[test]
fn ready_payload_debug_redacts_session_id() {
    assert_redacted(&ReadyPayload {
        user: serde_json::from_value(serde_json::json!({"id":"1","username":"u"})).unwrap(),
        session_id: SECRET.to_string(),
        application: None,
        resume_gateway_url: None,
    });
}
