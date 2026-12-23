# discord.rs Usage

`discord.rs` is a standalone Discord bot framework for Rust with a typed Gateway runtime, typed REST surface, Components V2 builders, cache managers, collectors, and an HTTP application framework.

Brand name: discord.rs. The crates.io package name and Rust import path remain `discordrs`.

## 1. Pick a runtime mode

```toml
[dependencies]
# Core default with cache storage
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0" }

# Typed gateway runtime
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway"] }

# Minimal core without cache storage
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", default-features = false }

# Typed gateway runtime with collectors
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway", "collectors"] }

# HTTP interactions endpoint
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["interactions"] }

# Voice receive and Opus decode, including DAVE end-to-end encryption
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["voice"] }

# PCM source/mixer plus Opus encoder playback
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["voice", "voice-encode"] }
```

## 2. Start a typed Gateway client

```rust
use std::sync::Arc;

use discordrs::{gateway_intents, Client, Context, Event, EventHandler, EventKind};

struct Handler;

impl EventHandler for Handler {
    async fn handle_event(&self, _ctx: Context, event: Arc<Event>) {
        match event.kind() {
            EventKind::Ready(ready) => println!("READY: {}", ready.user.username),
            EventKind::MessageCreate(message) => println!("MESSAGE_CREATE: {}", message.id),
            _ => {}
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), discordrs::DiscordError> {
    let token = std::env::var("DISCORD_TOKEN")?;
    Client::builder(&token, gateway_intents::GUILDS | gateway_intents::GUILD_MESSAGES)
        .event_handler(Handler)
        .start()
        .await?;
    Ok(())
}
```

## 2.5 Reply like discord.js (2.2.0)

Import `discordrs::response::InteractionResponder` and respond to interactions directly; the `discordrs::model_ext` entity methods need no import at all:

```rust
use discordrs::response::InteractionResponder;
use discordrs::{Context, Event, EventKind, Interaction};

async fn on_event(ctx: Context, event: &Event) -> Result<(), discordrs::DiscordError> {
    match event.kind() {
        EventKind::InteractionCreate(interaction) => {
            if let Interaction::ChatInputCommand(command) = &**interaction {
                command.reply(&ctx.http, "hi").await?;
                // also: reply_ephemeral, defer + edit_reply, follow_up,
                // show_modal(ModalBuilder), respond_autocomplete
            }
        }
        EventKind::MessageCreate(message) => {
            if message.content == "!ping" {
                message.reply(&ctx.http, "pong").await?;
            }
        }
        _ => {}
    }
    Ok(())
}
```

Double acknowledgements fail locally: the response state is shared atomically across clones of one interaction, so a second `reply(...)` fails with "interaction was already acknowledged" and an early `follow_up(...)` with "interaction has not been acknowledged", without hitting Discord. See the [HTTP and Helpers API](../api/http-and-helpers.md) for the full responder and entity-method surface.

## 3. Register typed commands

```rust
use discordrs::{CommandOptionBuilder, CommandOptionType, SlashCommandBuilder};

let command = SlashCommandBuilder::new("ticket", "Create a support ticket")
    .option(
        CommandOptionBuilder::new(CommandOptionType::STRING, "topic", "Ticket topic")
            .required(true)
            .autocomplete(true),
    )
    .build();
```

## 4. Use typed REST plus helpers

- Use `RestClient` for direct REST access and manager-backed lookups.
- Use the `InteractionResponder` methods (`reply`, `defer`, `update_message`, `follow_up`, ...) for interaction responses, and the helper functions for Components V2 channel messages.
- Keep payload building inside the fluent builders instead of hand-written JSON whenever possible.
- For your website's own Discord link preview (no bot involved), build a `discordrs::request::ComponentEmbed` and server-render `to_script_tag()` into the page; see [Builders: Component Embed](#/docs/api/builders) (3.0).
- Use `get_guild_application_command_permissions(...)`, `get_application_command_permissions(...)`, and `edit_application_command_permissions(...)` for command permission flows. Permission writes require an OAuth2 Bearer token with Discord's `applications.commands.permissions.update` scope.
- Use `get_current_user_connections(...)` and the current-user application role connection helpers for OAuth2 linked-role flows.
- Use `GetGuildQuery` with `get_guild_with_query(...)` for approximate guild counts, `ModifyGuildChannelPosition` with `modify_guild_channel_positions(...)` for guild channel reordering, `CreateStageInstance` and `ModifyStageInstance` for Stage Instance writes, `AddGuildMember` with `add_guild_member(...)` for OAuth2 `guilds.join` member adds, `AuditLogQuery` with `get_guild_audit_log(...)` for Audit Log reads, `get_guild_role_member_counts(...)` for role membership counts, `get_guild_widget_image(...)` for public PNG widgets, and `AddGroupDmRecipient` for `gdm.join` group DM recipient flows.
- Use `RestClient::with_reason("...")` when a mutating call should record an `X-Audit-Log-Reason` in the guild audit log, `forward_message(...)` for one-call message forwarding, `create_interaction_response_with_result(...)` for `with_response=true` interaction callbacks, and `create_guild(...)` / `delete_guild(...)` / `create_guild_from_template(...)` / `modify_guild_mfa_level(...)` for guild lifecycle routes.
- Use `Context::fetch_members(...)` on the gateway runtime to collect `GUILD_MEMBERS_CHUNK` payloads (the discord.js `guild.members.fetch()` equivalent), and `ClientBuilder::presence(...)` / `event_dispatch(EventDispatchMode::Concurrent)` for initial IDENTIFY presence and concurrent handler dispatch.
- Use `RestClient::builder(token, application_id)` when the client needs configuration (API base/version, timeouts, user agent, proxy, custom reqwest client, a 429 `rate_limit_callback`, default allowed mentions); `RestClient::new(...)` keeps the zero-configuration path.
- Use the `discordrs::model_ext` entity methods (`message.reply(...)`, `member.timeout(...)`, `guild.create_channel(...)`, `channel.send(...)`, `user.dm(...)`) for one-line discord.js-style calls on typed models, and builder `try_build()`/`validate()` to enforce Discord's documented limits before the HTTP round trip.
- 3.0 removed the raw-JSON legacy helpers: use `list_public_archived_threads(...)` (not `get_public_archived_threads(...)`) and `get_guild_audit_log(guild_id, &AuditLogQuery)`.
- 3.0 removed the `discordrs::Error` and `discordrs::BoxError` aliases (deprecated since 0.4): use `DiscordError`, and `Box<dyn std::error::Error + Send + Sync>` where you used `BoxError`.

## 4.5 Route HTTP interactions

```rust
use discordrs::request::{InteractionMessage, InteractionResponse};
use discordrs::AppFramework;

let app = AppFramework::builder()
    .command("hello", |_ctx| async move { InteractionResponse::reply("Hello from discord.rs") })
    .component("ticket:close", |_ctx| async move {
        InteractionResponse::reply(InteractionMessage::from("Ticket closed").ephemeral(true))
    })
    .build();
```

Routes return an `InteractionResponse` (answered inline) or `EndpointReply::Accepted` (the route responded over REST).

Pass the framework to `try_typed_interactions_endpoint(...)` when you want route-based slash command, component, and modal handling.

## 5. Turn on cache or collectors when the bot needs them

- `cache`: enables the in-memory cache storage, `CacheBackend` extension trait, and gateway manager reads; this feature is included by default
- `collectors`: enables async collectors for messages, interactions, components, and modals — since `2.2.0` with `stop()`/`stop_with_reason(...)`, cloneable stop handles, `end_reason()`, `idle(...)` timeouts, `reset_timer()`, and uniform `filter(...)` across all four collector types

Since `2.2.0`, `CacheConfig::sweep_interval(...)` tunes TTL sweep throttling, and `ClientBuilder::cache_backend(...)` forwards member/message/presence cache writes to an external `CacheBackend` (Redis, Valkey, ...) without stalling the gateway.

Hot member, message, and presence cache lookups have `Arc` variants such as `member_arc(...)`, `message_arc(...)`, `presence_arc(...)`, and manager `cached_arc(...)` helpers. Use them when repeated cache reads should avoid deep cloning larger cached payloads. The existing owned-return methods remain available for compatibility.

## 6. Use typed Discord coverage before raw JSON

- Polls: `CreatePoll`, `Poll`, `get_poll_answer_voters(...)`, `end_poll(...)`, `MESSAGE_POLL_VOTE_ADD`, `MESSAGE_POLL_VOTE_REMOVE`, and the `gateway_intents::GUILD_MESSAGE_POLLS` / `DIRECT_MESSAGE_POLLS` intents
- Monetization: `Sku`, `Entitlement`, `Subscription`, current SKU/entitlement response metadata, entitlement helpers, SKU subscription helpers, `ENTITLEMENT_*`, `SUBSCRIPTION_*`
- Soundboard: default/guild soundboard REST helpers plus `GUILD_SOUNDBOARD_*` and `SOUNDBOARD_SOUNDS`
- Stickers: `StickerPack`, `get_sticker_pack(...)`, `CreateGuildSticker`, `ModifyGuildSticker`, and typed guild sticker write wrappers
- Threads and forums: thread member/detail/archive helpers plus forum tags, applied tags, default reactions, and default thread slowmode fields
- Integrations and invites: integration list/delete, `INTEGRATION_*`, invite options, `INVITE_CREATE`, and `INVITE_DELETE`
- Webhook Events: `parse_webhook_event_payload(...)`, `WebhookEventPayload`, `WebhookPayloadType`, and `WebhookEvent`
- OAuth2 user data: `UserConnection`, `UserApplicationRoleConnection`, `CurrentUserGuildsQuery`, current-user guild pagination/count reads, and current-user application role connection REST helpers
- Application management: `Application`, `ModifyCurrentApplication`, `ApplicationInstallParams`, and typed current-application edit helpers
- Lobbies: `Lobby`, `LobbyMember`, lobby member upserts, channel linking, and moderation metadata helpers
- Guild safety: `GuildIncidentsData`, `ModifyGuildIncidentActions`, and `modify_guild_incident_actions(...)`
- Audit logs: `AuditLog`, `AuditLogQuery`, and `get_guild_audit_log(...)`
- Guild administration: `GetGuildQuery`, `ModifyGuild`, `CreateGuildChannel`, `GuildBansQuery`, `GuildMembersQuery`, `SearchGuildMembersQuery`, `Member`, `CreateGuildBan`, `BeginGuildPruneRequest`, `CreateStageInstance`, `ModifyStageInstance`, `ModifyGuildMember`, `ModifyCurrentMember`, `ModifyCurrentUserVoiceState`, `ModifyUserVoiceState`, `ModifyGuildChannelPosition`, `ModifyGuildRolePosition`, `CreateGuildRole`, `ModifyGuildRole`, `ModifyGuildWidgetSettings`, `ModifyGuildWelcomeScreen`, `ModifyGuildOnboarding`, `AddGuildMember`, guild count fetches, guild writes, channel creation/reordering, guild ban pagination, single-member ban bodies, typed guild prune begin bodies, Stage Instance writes, voice-state REST reads/writes, guild member profile fields and search/list pagination, typed member/current-member edits, typed role create/update/reordering bodies, typed widget/welcome/onboarding writes, OAuth2 guild-member joins, role member-count reads, typed guild widgets, and public widget images
- Group DMs: `CreateGroupDmChannel`, `create_group_dm_channel(...)`, `AddGroupDmRecipient`, `add_group_dm_recipient(...)`, and `remove_group_dm_recipient(...)`
- Channel administration: `CreateChannelInvite`, invite `role_ids`, target-user CSV helpers, `get_channel_invites(...)`, `create_channel_invite(...)`, `SetVoiceChannelStatus`, and `EditChannelPermission`
- Message resource: `SearchGuildMessagesQuery`, `search_guild_messages(...)`, `ChannelPinsQuery`, and `get_channel_pins(...)`
- Message model extras: `MessageSnapshot`, `MessageCall`, `SharedClientTheme`, referenced messages, and mention-role IDs
- Activity sessions: `ActivityInstance`, `ActivityLocation`, and `get_application_activity_instance(...)`
- Webhooks: `CreateWebhook`, `ModifyWebhook`, `ModifyWebhookWithToken`, `WebhookExecuteQuery`, `WebhookMessageQuery`, query-aware execution/message helpers, and Slack/GitHub-compatible execution helpers
- Gateway channel metadata: `RequestChannelInfo::voice_metadata(...)`, `Context::request_channel_info(...)`, and typed `CHANNEL_INFO` events
- REST route coverage: the 2026-05-02 audit maps all 223 official Discord REST `<Route>` entries from `discord-api-docs` to route wrappers or tokenized helper paths. This is a route-shape guarantee; object-field drift and live-only behavior still need focused tests when Discord updates upstream docs.

## 7. Voice receive boundaries

```rust
use discordrs::{
    connect_voice_runtime_with_options, VoiceConnectOptions, VoiceOpusDecoder, VoiceRuntimeConfig,
};

async fn receive_pcm() -> Result<(), discordrs::DiscordError> {
    let handle = connect_voice_runtime_with_options(
        VoiceRuntimeConfig::new(
            "guild_id".parse()?,
            "bot_user_id".parse()?,
            "voice_session_id",
            "voice_token",
            "wss://voice.discord.media/?v=8",
        ),
        // DAVE end-to-end encryption uses the channel as its MLS group.
        VoiceConnectOptions::new("voice_channel_id".parse()?),
    )
    .await?;

    // Decrypts transport encryption and, in a DAVE call, each speaker's
    // DAVE frames.
    let mut decoder = VoiceOpusDecoder::discord_default()?;
    let decoded = handle.recv_decoded_voice_packet(&mut decoder, 2048).await?;
    println!("{} PCM samples/channel", decoded.samples_per_channel);
    handle.close().await
}
```

Default `voice` covers raw UDP receive, RTP header parsing, RTP-size transport decrypt, Opus-frame send, and Opus PCM decode. Enable `voice-encode` for `PcmFrame`, `AudioSource`, `AudioMixer`, and `VoiceOpusEncoder`. Since `2.2.0`, `discordrs::voice::player` adds the discord.js-style playback pipeline — `AudioInput::ffmpeg(url)`, `AudioResource`, and `AudioPlayer` with `TrackStart`/`TrackEnd` events (see the [Voice API](../api/voice.md) and `examples/music_bot.rs`). In DAVE (end-to-end encrypted) calls, which is every voice channel except Stage channels, a runtime connected with `connect_voice_runtime_with_options` (or `Context::connect_voice_runtime_with_dave`) joins the MLS group on its own: the plain receive methods decrypt each speaker and the plain send methods and `AudioPlayer` encrypt; see [DAVE](../api/voice.md#dave-end-to-end-encryption). The ignored live harness `tests/live_voice_dave.rs` is the release gate for Discord interop evidence.

## 8. Keep old raw helpers only for migration

- `parse_raw_interaction(...)` still exists
- `BotClient` still exists as a compatibility alias
- `EventHandler::handle_event(...)` is the gateway entry point and receives the shared `Arc<Event>` (match on `event.kind()`); the per-event hooks such as `ready`, `message_create`, and `interaction_create` receive their payload without a copy (see [Events and Handlers](../api/gateway.md#events-and-handlers-30))
- New code should prefer `Client`, `Event`, `RestClient`, and `parse_interaction(...)`
