# discord.rs

> This page mirrors the crate README as source documentation. For the current docs-first surface, prefer the typed runtime pages for `Client`, `RestClient`, commands, cache, and collectors.

discord.rs is a standalone Discord bot framework for Rust with typed models, typed gateway events, Components V2, collectors, cache-aware managers, voice playback/receive helpers, and an HTTP client.

Brand name: discord.rs. The crates.io package name and Rust import path remain `discordrs`.

## Features

- Typed `Client` runtime: each gateway event is decoded once into an `Event` envelope (`EventKind`, `EventMetadata`, optional raw payload) and shared as `Arc<Event>` by the cache, collectors, and your `EventHandler`, whose typed hooks (`message_create(ctx, Arc<Message>)`, ...) or `handle_event` override (matching on `event.kind()`) receive it without copying; `BotClient` remains as a compatibility alias
- Typed `RestClient` with shared route/global rate-limit state and compatibility `DiscordHttpClient` alias
- Gateway WebSocket client with connect, heartbeat, identify, resume, reconnect, zlib compression, and optional zstd-stream compression
- HTTP REST client with automatic 429 rate-limit retry
- Components V2 builders (`Container`, `TextDisplay`, `Section`, `MediaGallery`, `Button`, `SelectMenu` with auto-populated defaults, and more)
- Modal builders with `RadioGroup`, `CheckboxGroup`, and `Checkbox`
- V2 modal submission parser that preserves all V2 component types that serenity drops
- Interaction routing helpers: `parse_interaction`, `parse_raw_interaction`, `parse_interaction_context`, and `try_interactions_endpoint`
- Cache-backed manager reads with in-memory storage enabled by default, optional `CacheConfig` size limits, and cheap `Arc` read APIs for hot member/message/presence paths
- Voice runtime helpers for UDP packet receive, Opus-frame RTP send, PCM-to-Opus encode, RTP-size decrypt, Opus PCM decode, and DAVE end-to-end encryption run by the runtime
- OAuth2 backend helpers for authorization URLs, code exchange, and refresh-token exchange
- Typed Discord coverage for all official REST route shapes audited on 2026-05-02, plus Webhook Events, lobbies, guild incident actions, audit logs, guild count fetches, guild modifications, guild channel creation and reordering, guild ban pagination, single-member ban bodies, guild member profile fields and search/list pagination, current-user guild pagination/counts, guild/member/current-member edits, guild role create/update/reordering bodies, guild widget/welcome/onboarding writes, guild prune count/result including the current JSON-body begin route, guild-member join, role member-count, public widget, Stage Instance writes, sticker pack fetches, typed guild sticker writes, voice-state REST reads/writes, current-application and OAuth2 metadata reads, Create Group DM and Group DM recipient routes, channel invite/target-user and permission routes, voice-channel status updates, guild message search, current and legacy channel-pin routes, forwarded message snapshots, shared client themes, Gateway rate-limit, reaction metadata, and presence metadata events, Activity instances, polls, subscriptions, entitlements, soundboard, threads, forum channel fields, invites, integrations, Auto Moderation, guild preview/vanity, voice regions, OAuth2 user connections, application command permissions, and bulk bans
- `AppFramework` routing for command, component, and modal interactions
- `2.1` additions: `RestClient::with_reason(...)` audit-log reasons, guild create/delete/template/MFA routes, `with_response=true` interaction callbacks returning `InteractionCallbackResult`, `MessageReference::reply(...)`/`forward(...)` plus `forward_message(...)`, `GUILD_MESSAGE_POLLS`/`DIRECT_MESSAGE_POLLS` intents, `ClientBuilder::presence(...)` and `event_dispatch(...)`, `Context::fetch_members(...)`, GUILD_CREATE cache population, IDENTIFY pacing, and a retry-hardened `Clone` REST transport
- `2.2.0` additions: the discord.js-style ergonomics layer — `interaction.reply(...)` and friends via `discordrs::response::InteractionResponder` with atomic already-acknowledged errors, entity convenience methods in `discordrs::model_ext` (`message.reply`, `member.timeout`, `guild.create_channel`, `channel.send`, `user.dm`, ...), multi-process sharding with `ProcessShardManager`/`ShardChildProcess` and `broadcast(...)`, the `AudioPlayer`/`AudioResource`/`AudioInput` playback pipeline, collector `stop`/`end_reason`/`idle`/`reset_timer`/uniform `filter`, builder `validate()`/`try_build()`, `RestClient::builder()` configuration, default allowed mentions on `RestClient` and `ClientBuilder`, `ClientBuilder::cache_backend(...)` with a configurable `CacheConfig::sweep_interval(...)`, and typed `Message.components`/`ResolvedData`/`MessageInteractionMetadata`
- Feature-gated runtime and storage layers: `gateway`, `interactions`, `cache`, `collectors`, `sharding`, `voice`, `voice-encode`, and `dave` (an alias of `voice`); `cache` is included in the default feature set

## Install

```toml
[dependencies]
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0" }
```

```toml
[dependencies]
# Gateway bot client
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway"] }

# HTTP Interactions Endpoint
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["interactions"] }

# Both runtime modes
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway", "interactions"] }

# Voice playback/receive, including DAVE end-to-end encryption
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["voice"] }
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["voice", "voice-encode"] }
```

## Quick Example

```rust
use std::sync::Arc;

use discordrs::{gateway_intents, Client, Context, Event, EventHandler, EventKind};

struct Handler;

impl EventHandler for Handler {
    async fn handle_event(&self, _ctx: Context, event: Arc<Event>) {
        match event.kind() {
            EventKind::Ready(ready) => {
                println!("Bot ready! User: {}", ready.user.username);
            }
            EventKind::MessageCreate(message) => {
                println!("Message: {}", message.content);
            }
            _ => {}
        }
    }
}

#[tokio::main]
async fn main() {
    let token = std::env::var("DISCORD_TOKEN").unwrap();
    Client::builder(&token, gateway_intents::GUILDS | gateway_intents::GUILD_MESSAGES)
        .event_handler(Handler)
        .start()
        .await
        .unwrap();
}
```

## Components V2 Example

```rust
use discordrs::{
    create_container, send_container_message, ButtonConfig, ButtonStyle, DiscordHttpClient,
};

async fn send_support_panel(
    http: &DiscordHttpClient,
    channel_id: discordrs::ChannelId,
) -> Result<(), discordrs::DiscordError> {
    let buttons = vec![
        ButtonConfig::new("ticket_open", "Open Ticket").style(ButtonStyle::PRIMARY),
        ButtonConfig::new("ticket_status", "Check Status").style(ButtonStyle::SECONDARY),
    ];

    let container = create_container(
        "Support Panel",
        "Use the buttons below to manage support requests.",
        buttons,
        None,
    );

    send_container_message(http, channel_id, container).await?;
    Ok(())
}
```

## Modal Example with RadioGroup

```rust
use discordrs::{
    CheckboxBuilder, CheckboxGroupBuilder, ModalBuilder, RadioGroupBuilder, SelectOption,
};

let modal = ModalBuilder::new("preferences_modal", "Preferences")
    .add_radio_group(
        "Theme",
        Some("Pick one"),
        RadioGroupBuilder::new("theme")
            .add_option(SelectOption::new("Light", "light"))
            .add_option(SelectOption::new("Dark", "dark"))
            .required(true),
    )
    .add_checkbox_group(
        "Notifications",
        Some("Choose any"),
        CheckboxGroupBuilder::new("notify_channels")
            .add_option(SelectOption::new("Email", "email"))
            .add_option(SelectOption::new("Push", "push"))
            .min_values(0)
            .max_values(2),
    )
    // A checkbox cannot be required; for a box the user must tick, use a
    // one-option CheckboxGroupBuilder with `.required(true)`.
    .add_checkbox(
        "Send me updates",
        None,
        CheckboxBuilder::new("updates").default_checked(true),
    );
```

## Feature Flags

| Feature | Description | Key deps |
|---------|-------------|----------|
| (default) | Builders, typed models, command builders, parsers, REST client, helpers, and in-memory cache storage | reqwest, serde_json, tokio |
| `gateway` | Gateway WebSocket, `Client`, typed `Event`, and `EventHandler::handle_event(...)` dispatch | tokio-tungstenite, flate2 |
| `zstd-stream` | Gateway zstd-stream transport compression | gateway, zstd |
| `interactions` | HTTP Interactions Endpoint with Ed25519 | axum 0.8, ed25519-dalek |
| `cache` | Enables the in-memory cache storage and `CacheBackend` extension trait used by gateway cache managers; included in default features | tokio |
| `collectors` | Async collectors for messages, interactions, components, and modals, with stop handles, idle timeouts, and end reasons | tokio |
| `sharding` | Sharding manager, reusable gateway config abstractions, and the multi-process `ProcessShardManager` | tokio |
| `voice` | Voice gateway/UDP runtime, the `AudioPlayer` playback pipeline, Opus-frame send, transport encryption, Opus PCM decode, and DAVE end-to-end encryption run by the runtime itself (required outside Stage channels) | tokio, aes-gcm, chacha20poly1305, opus-decoder, davey |
| `voice-encode` | PCM source/mixer and `opus-rs` encoder helpers for 48 kHz stereo 20 ms voice playback through the existing Opus frame path | voice, opus-rs |
| `dave` | Compatibility alias for `voice`, which now includes DAVE | voice |

## Notes

- `discord.rs` started as a helper around serenity workflows, and `1.0.0` is the first stabilized standalone framework release.
- `EventHandler::handle_event(...)` is the gateway entry point and receives the shared `Arc<Event>`; the per-event hooks (`ready`, `message_create`, `interaction_create`, ...) receive their payload without a copy.
- The parser keeps V2 modal component types, including `Label`, `RadioGroup`, and `CheckboxGroup`, so routing logic can keep full fidelity.
- Default `voice` provides Opus-frame RTP send, transport-decrypted received Opus frames, PCM decode, and DAVE end-to-end encryption (with `connect_voice_runtime_with_options`). `voice-encode` adds PCM-to-Opus playback.

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/Ingwannu/discord.rs/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/Ingwannu/discord.rs/blob/main/LICENSE-MIT))

at your option.

## Developer

- ingwannu
- Contact: ingwannu@teamwicked.me, ingwannu@gmail.com
