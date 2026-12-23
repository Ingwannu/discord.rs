# Changelog

## 4.0.0 - Unreleased

- Collapsible items, overflow menus and action items, thumbnail sizes and modal color pickers. Builders, inbound iteration, response validation and interaction parsing use typed data.
- Guild and channel permission lookups for members and roles. The route checker covers 238 documented method/path pairs and 79 gateway dispatches at discord-api-docs 5d4d536.
- Message actor, audio embeds, media scan flags, AVIF CDN formatting and channel/role reorder audit events.

- Crash failover: `GatewayHandoff::checkpoint()` returns, at any time, the sessions a client could be resumed from if its process stopped right now, and the new `failover` feature (`discordrs::failover`: `Failover`, `Leader`, `SessionJournal`) keeps them in a journal file and decides with an operating-system lock file which of several waiting processes runs the bot. A process that is killed is replaced within about a second by one that RESUMEs its sessions (no IDENTIFY, no READY, an empty cache; events since the last checkpoint arrive again). One host only; see [Gateway API](../api/gateway.md#crash-failover-33).

## 3.2.1 - 2026-11-11

- A presence update no longer ends the gateway session: `UpdatePresence` now always sends `since` (as `null` when the client is not idle). Without the key Discord closed the connection with 4002 and refused the resume, so `update_presence(status)`, and `update_presence_typed` with `since: None`, cost the session; a bot that set its presence in `ready` looped through logins. Nothing to change in bots; a `since: Some(0)` workaround can go back to `None`.

## 3.2.0 - 2026-10-24

- Gateway session handoff between processes: `GatewayHandoff` + `ClientBuilder::handoff` close every shard with code 4000 (the session stays resumable) after the running handlers finish and record a serde `GatewaySession` per shard; `ClientBuilder::resume_sessions` makes the next process RESUME them (no IDENTIFY, no session-start budget, no identify wave), and Discord replays every event after the last one the old handler was given. A resumed process gets RESUMED instead of READY and starts with an empty cache. Unresumable sessions (INVALID_SESSION, 4007/4009, mismatched shard count or intents) fall back to IDENTIFY with a warning, and the fresh READY's application id replaces the snapshot's. See the [Gateway API](../api/gateway.md#session-handoff-between-processes-32).
- Every gateway connection's setup (connect, upgrade, HELLO) is bounded, by default to 15 seconds (`GatewayConnectionConfig::setup_timeout`), and shutdown and handoff requests are served during it. A setup that is always slower than the bound now keeps failing and retrying with the 1–300 s backoff, where 3.1.x waited; raise the bound for such links.

## 3.1.1 - 2026-10-23

- A Reconnect (opcode 7) no longer leaves the bot offline: READY's host-only `resume_gateway_url` is given the root path before dialing (it produced `GET ?v=10…`, which Discord answers with 400), and a resume URL that cannot be dialed is dropped so the next connection uses the configured gateway.

## 3.1.0 - 2026-10-22

- `InteractionsEndpointBuilder::default_allowed_mentions` gives the HTTP interactions endpoint the default `allowed_mentions` the REST client already applies: inline message responses (types 4 and 7) that leave it unset get the default, an explicit value wins, and `InteractionResponse::Raw` is sent as written, so one response and one policy produce the same bytes on both transports.
- Docs: the "respond later" examples defer over REST and return `EndpointReply::Accepted` instead of spawning a task beside an inline defer (the task could call `edit_reply` before the deferral was recorded), and leftover 2.x wording in the README, `USAGE.md`, and the docs site is corrected.
- Voice works in DAVE (end-to-end encrypted) channels, which is every voice channel except Stage channels: a runtime from the new `connect_voice_runtime_with_options(config, VoiceConnectOptions::new(channel_id))` (used by the new `Context::connect_voice_runtime_with_dave`) runs the MLS session itself (key package, external sender, proposals, commit/welcome, transitions, downgrade/upgrade, invalid-commit recovery), encrypts what `AudioPlayer` and the plain send methods transmit, and decrypts each speaker on receive. 3.0.0 advertised DAVE without running it, so `AudioPlayer` played nothing in those channels.
- `connect_voice_runtime(config)` keeps 3.0.0's behaviour (DAVE left to the caller), so nothing breaks; a 4017 close now returns an error that explains it.
- Until the runtime holds the group's keys, sends return an error instead of leaking audio unencrypted, and `AudioPlayer` waits in `AutoPaused` (connections count only while playable). `AudioPlayer::connection_events()` reports failing connections once per stretch.
- The gateway context tracks only the bot's own voice state (user from READY): other members joining, moving, or leaving no longer replace or clear the session that `Context::connect_voice_runtime*` uses.
- Security: keep the `davey` crate's trace logging off (`RUST_LOG=info,davey=info`): at trace level davey writes DAVE media key secrets to the log (since 3.0.0's `dave` feature; davey 0.1.5 still does). As a mitigation, the runtime filters davey's trace events out of its own davey calls and warns when a DAVE session starts with any key-logging davey module at trace level; davey calls outside the runtime and tracing's `log` fallback are not covered.
- `voice` includes DAVE (`davey`); `dave` is an alias. New: `Context::connect_voice_runtime_with_dave`, `VoiceConnectOptions`, `VoiceManager::runtime_options`, `VoiceDaveStatus`, `dave_status`, `wait_until_playable`, `dave_verification_code`, `VoiceFrameSink::is_playable`.

## 3.0.0 - 2026-10-18

- REST 5xx/timeout retries are limited to requests that are safe to repeat (GET/HEAD/OPTIONS/PUT/DELETE, and nonce-enforced channel message creates within 60 seconds); `RestClientBuilder::retry_non_idempotent_requests(true)` opts POST/PATCH back in. The managed transport no longer follows redirects.
- Rate-limit buckets are scoped by major parameter, so one channel's 429 no longer blocks other channels sharing a bucket hash.
- Webhook and interaction tokens are kept out of REST route keys, rate-limit callbacks, transport/API errors, and logs.
- Malformed wait headers are clamped instead of panicking.
- Terminal gateway close codes (4004, 4010–4014), including closes before HELLO, stop the shard with an error; 4007/4009 start a fresh session.
- In-process shards (`spawn_shards`/`spawn_auto_shards`) share one IDENTIFY gate: one IDENTIFY per `shard_id % max_concurrency` bucket every 5 seconds, re-IDENTIFYs included, each counted against the session-start budget; an IDENTIFY the budget cannot cover waits for the reset. `spawn_shards` fails when `/gateway/bot` cannot be read, unless you set your own gate.
- DAVE receive passes the unencrypted Opus silence frame (`F8 FF FE`) through instead of failing with "DAVE frame is too short".
- Presence activities decode the shape Discord sends (button labels as strings), so a guild with Rich Presence buttons no longer fails GUILD_CREATE and stays out of the cache; a member, presence, activity, or voice state that does not decode is dropped and logged instead of the whole dispatch. Bots set their activity with `BotActivity` (breaking: `UpdatePresence::activities`, `ActivityButton` removed).

## 2.2.0 - 2026-07-27

High-level framework release: the discord.js-style ergonomics layer. Where 2.1.0 closed protocol gaps, 2.2.0 closes the developer-experience gap.

- Added the **interaction response API** — `interaction.reply(...)`, `reply_ephemeral`, `reply_with_result`, `defer`, `defer_ephemeral`, `defer_update`, `update_message`, `show_modal`, `respond_autocomplete`, `edit_reply`, `fetch_reply`, `delete_reply`, and `follow_up` on every responding-capable interaction variant via the `InteractionResponder` trait in `discordrs::response`. A shared atomic response state enforces the discord.js contract: double replies and follow-ups before acknowledgement fail locally, deferred interactions promote to replied on `edit_reply`, and the state slot is claimed atomically before the HTTP call with rollback on transport failure. `InteractionReplyData` converts from `&str`, `String`, `MessageBuilder`, and `CreateMessage`.
- Added **entity convenience methods** (`discordrs::model_ext`) — `message.reply/edit/delete/react/pin/crosspost/forward_to/start_thread/link`, `member.kick/ban/timeout/add_role/remove_role/edit/display_name`, `guild.edit/delete/leave/fetch_channels/create_channel/fetch_member/fetch_roles/create_role/ban/unban/kick/set_mfa_level/icon_url/banner_url`, `channel.send/send_message/edit/delete/create_invite/mention/is_text_based/is_voice_based/is_thread`, `role.edit/delete/mention`, `user.create_dm/dm/tag/mention/avatar_url/display_avatar_url` — plus CDN URL helpers with animated-hash and default-avatar handling.
- Added **multi-process sharding** (`discordrs::sharding::process`) — `ProcessShardManager` spawns one child process per shard group with staggered identify-safe boot, exponential-backoff auto-respawn, JSON-lines IPC over child stdio, `broadcast(...)` request/response across all children (the `broadcastEval`/`fetchClientValues` equivalent), graceful shutdown, and `ShardChildProcess::from_env()` so one binary serves as both parent and child. Ships a `process_sharding_bot` example.
- Added the **audio playback pipeline** (`discordrs::voice::player`) — `AudioInput` (FFmpeg, raw PCM readers, files), `AudioResource` with 20ms frame chunking and live volume control, `AudioPlayer` state machine (Idle/Buffering/Playing/Paused/AutoPaused) with broadcast events (`TrackStart`, `TrackEnd` with reasons), Opus encoding behind `voice-encode`, five-frame silence flush, and drop-safe subscriptions with `NoSubscriberBehavior::{Pause,Play,Stop}`. Ships a `music_bot` example.
- Added **collector parity** — `stop()`/`stop_with_reason`, cloneable `CollectorStopHandle`, `end_reason()` (`Limit`/`Time`/`Idle`/`User`/`ChannelDropped`), idle timeouts distinct from the overall timeout, `reset_timer()`, uniform `filter()` on component and modal collectors, and `received_count()`.
- Added **builder runtime validation** — `validate()` and `try_build()` on command, button, select-menu, action-row, embed, modal, container, and media builders, enforcing Discord's documented limits with errors that name the field, the limit, and the actual value.
- Added **configuration parity** — `RestClient::builder()` (API base/version, connect/request timeouts, user agent, proxy, custom reqwest client, rate-limit callback); default allowed mentions on both `RestClient` and `ClientBuilder`, injected only when a payload omits them; `ClientBuilder::cache_backend(...)` forwarding cache writes to a pluggable `CacheBackend` without stalling the gateway; and a configurable `CacheConfig::sweep_interval(...)`.
- Completed **typed models** — `Message.components` and related read-side payloads become tolerant typed `MessageComponent` trees with a depth-first `iter()`, interaction `resolved` data becomes the typed `ResolvedData` container, and message interaction metadata becomes `MessageInteractionMetadata`.

## 2.1.0 - 2026-07-27

Feature-parity and hardening release closing the remaining gaps against discord.js v14.27.

- Added `GUILD_MESSAGE_POLLS` (`1 << 24`) and `DIRECT_MESSAGE_POLLS` (`1 << 25`) gateway intents (both in `NON_PRIVILEGED`, enabling `MESSAGE_POLL_VOTE_*` events), plus a `GUILD_EXPRESSIONS` alias for bit 3.
- Added `RestClient::with_reason(...)`, a cheap scoped clone that sends `X-Audit-Log-Reason` (percent-encoded like discord.js's `encodeURIComponent`) with every mutating request; `RestClient` is now `Clone`.
- Added `create_guild(...)`, `delete_guild(...)`, `create_guild_from_template(...)`, and `modify_guild_mfa_level(...)` REST helpers with typed `CreateGuild`, `CreateGuildFromTemplate`, and `GuildMfaLevel` bodies.
- Added `create_interaction_response_with_result(...)` — interaction callback with `with_response=true`, returning the typed `InteractionCallbackResult` resource (mirrors discord.js `withResponse: true`).
- Added `MessageReferenceType` (`DEFAULT`/`FORWARD`), `MessageReference::reply(...)`/`forward(...)` constructors, and `RestClient::forward_message(...)` for one-call message forwarding.
- Added `OAuth2Client::revoke_token(...)` for `POST /oauth2/token/revoke`.
- Added scheduled-event query options: `get_guild_scheduled_events_with_query(...)` (`with_user_count`) and `get_guild_scheduled_event_users_with_query(...)` (`limit`, `with_member`, `before`, `after`).
- Added `ClientBuilder::presence(...)` for an initial presence delivered inside IDENTIFY, and `EventDispatchMode` (`Serial` default / `Concurrent`) via `ClientBuilder::event_dispatch(...)`.
- Added `Context::fetch_members(...)` / `fetch_members_with_timeout(...)`, which request guild members over the gateway and await the correlated `GUILD_MEMBERS_CHUNK` payloads (the discord.js `guild.members.fetch()` equivalent); fetched members and presences fill the cache.
- Added GUILD_CREATE collections on `Guild` (`channels`, `threads`, `members`, `voice_states`, `presences`, `emojis`, `stickers`, `stage_instances`, `soundboard_sounds`, `guild_scheduled_events`, `joined_at`, `large`) and typed event-field completion for `InviteEvent`, `ThreadEvent::newly_created`, `ThreadListSyncEvent`, `ThreadMemberUpdateEvent`, typed `ThreadMember`, and typed auto-moderation actions/trigger metadata.
- Changed GUILD_CREATE, GUILD_MEMBERS_CHUNK, and THREAD_* processing to populate the caches; cache hot paths rewritten with O(log n) LRU order tracking, incremental cap counters, throttled TTL sweeps, and read-lock-only list reads.
- Changed the REST transport into one retry loop: per-route gating for all requests, `Retry-After` and `x-ratelimit-scope`/`x-ratelimit-global` handling, and 5xx/transport retries with backoff; added `HttpError::is_timeout()`/`is_connect()`/`is_body()`/`is_retryable()` and `DiscordError::is_retryable_transport()`.
- Changed the gateway to pace IDENTIFY to 1-per-5s-per-shard with short-session reconnect backoff, and `spawn_shards(...)` now uses the account's real `max_concurrency` from `/gateway/bot`; gateway protocol failures surface as `DiscordError::Gateway`.

## 2.0.2 - 2026-05-02

- Included the post-2.0.1 DAVE runtime clippy cleanup in the published crate so Linux stable CI and local release artifacts match.
- Added coverage for short malformed DAVE commit/welcome binary payloads, preserving the ignored-state semantics while keeping line coverage above the 2.0.1 release checkpoint.
- Updated install snippets, Docsify pages, Korean quick-start docs, and API coverage notes for the 2.0.2 patch release.

## 2.0.1 - 2026-05-02

- Added bounded REST client connect/request timeouts so Discord HTTP calls do not wait indefinitely on stalled network paths.
- Made REST rate-limit mutex state recover from mutex poisoning instead of panicking on later requests.
- Reduced cache read-path write-lock contention by using read locks for member, message, and presence lookups unless TTL pruning is required.
- Added `Arc`-returning hot cache read APIs for members, messages, and presences, plus manager `cached_arc(...)` helpers, while keeping existing owned-return APIs compatible.
- Added a `CacheBackend` trait for external member/message/presence cache stores; the default `CacheHandle` implements it.
- Added route-level REST rate-limit gates so concurrent tasks for the same Discord bucket are serialized before request dispatch.
- Bounded Gateway shard command queues to avoid unbounded command accumulation during reconnects, outages, or stalled shards.
- Hardened tokenized webhook/interaction path validation with an allowlist, added Snowflake path-segment validation helpers, and capped generated Axum interaction endpoints at 64 KiB request bodies.
- Split cache managers, focused channel/thread model groups, and automoderation, emoji, monetization, scheduled event, thread, sticker, and soundboard REST routes into internal modules while preserving public re-exports.
- Deprecated raw JSON legacy helpers `get_public_archived_threads(...)` and `get_guild_audit_log(...)`; use `list_public_archived_threads(...)` and `get_guild_audit_log_typed(...)` instead.
- Documented that compatibility aliases `Error` and `BoxError` remain for the 2.x line and are candidates for removal in the next major release.

## 2.0.0 - 2026-05-02

- Added `AppFramework` for typed HTTP interaction routing across commands, components, and modals.
- Added typed Webhook Events parsing for Discord's HTTP event payloads, including app authorization, entitlement, lobby message, and game DM event families.
- Added typed application Activity Instance models and REST helper for Discord's Activity session lookup route.
- Added typed application command permission models and REST helpers, including OAuth2 Bearer-token writes for Discord's command-permission edit route.
- Added typed current-user OAuth2 connection and application role connection models and REST helpers.
- Added `CurrentUserGuildsQuery` and current-user guild pagination/count support, including `banner`, `approximate_member_count`, and `approximate_presence_count` fields.
- Added typed Lobby resource models and REST helpers for lobby CRUD, member updates, channel linking, and moderation metadata.
- Added typed guild incident-action models and a REST helper for Discord's `PUT /guilds/{guild.id}/incident-actions` safety route.
- Added typed Audit Log Resource models and `get_guild_audit_log_typed(...)`, including Discord's `after` cursor query.
- Added `GetGuildQuery` and `get_guild_with_query(...)` for Discord's optional `with_counts` guild fetch.
- Added `GuildBansQuery` and `get_guild_bans_with_query(...)` for Discord's `before`/`after` guild ban pagination.
- Added typed guild channel-position and OAuth2 guild-member join helpers for `PATCH /guilds/{guild.id}/channels` and `PUT /guilds/{guild.id}/members/{user.id}`.
- Added `ModifyGuildRolePosition` and `modify_guild_role_positions_typed(...)` for typed guild role reordering.
- Added typed Guild Resource request bodies for single-member bans, member/current-member edits, and guild role create/update routes.
- Added typed Guild Resource request bodies for modifying guilds, creating guild channels, widget settings, welcome screens, and onboarding.
- Added `BeginGuildPruneRequest` and `begin_guild_prune_with_request(...)` for Discord's current JSON-body prune route.
- Added `CreateStageInstance`, `ModifyStageInstance`, and typed Stage Instance request wrappers.
- Added `get_sticker_pack(...)`, `CreateGuildSticker`, `ModifyGuildSticker`, and typed guild sticker write wrappers.
- Added typed Voice Resource REST helpers for current-user and user voice-state reads/writes.
- Added `ApplicationInstallParams`, `ApplicationIntegrationTypeConfig`, `ModifyCurrentApplication`, and a typed current-application edit wrapper.
- Added typed Webhook Resource request bodies, query-aware webhook execution and message helpers, Slack/GitHub-compatible webhook execution helpers, and tokenized webhook path validation.
- Expanded `Sku` and `Entitlement` to preserve Discord's current monetization response metadata such as SKU feature/release fields and entitlement promotion/gift-code fields.
- Added Invite target-user CSV helpers and job-status models, plus multipart invite creation for Discord's `target_users_file` flow.
- Added `SelectDefaultValue` and select-menu builder support for Discord's current auto-populated select defaults, component IDs, and modal `required` flag.
- Added `GuildMembersQuery` and `get_guild_members_with_query(...)` for Discord's `after` cursor on guild member list pagination.
- Added `SearchGuildMembersQuery` and `search_guild_members_with_query(...)` with shared percent-encoded query building.
- Expanded `Member` for current Guild Member fields such as guild banner, avatar decoration data, and collectibles.
- Added typed guild role member-count reads for `GET /guilds/{guild.id}/roles/member-counts`.
- Added typed guild widget reads and unauthenticated PNG widget-image downloads for Discord's public widget routes.
- Added typed Create Group DM support through `CreateGroupDmChannel` and `create_group_dm_channel_typed(...)`.
- Added typed Group DM recipient add/remove helpers for Discord's `gdm.join` flow.
- Added typed guild message search and current channel-pin listing helpers for Discord's Message Resource.
- Updated `pin_message(...)` and `unpin_message(...)` to Discord's current Message Resource pin routes.
- Added legacy channel pin aliases, `GET /gateway`, OAuth2 authorization/application metadata helpers, guild-template code lookup, and corrected Lobby bulk/moderation routes to close the 2026-05-02 official REST route-shape audit at 223/223 mapped routes.
- Added typed `AllowedMentions` and `ReactionCountDetails` models for Message Resource object coverage.
- Added REST wrappers for the legacy batch application-command permissions route and single guild-command fetch route so every official route shape has a concrete client entry point.
- Expanded the `Message` model for current Message Resource fields such as forwarded snapshots, call metadata, shared client themes, mention role IDs, and referenced messages.
- Added typed Channel Resource helpers for channel invite listing/creation, voice-channel status updates, and channel permission overwrite edits.
- Added Gateway opcode 43 channel-info requests and typed `CHANNEL_INFO` event decoding.
- Added typed Gateway `RATE_LIMITED` event decoding and preserved current reaction dispatch fields such as `member`, `message_author_id`, `burst`, `burst_colors`, and reaction `type`.
- Expanded `PRESENCE_UPDATE` decoding with partial user, activity, and client-status metadata.
- Kept all-features line coverage above the 90% release gate with regression coverage for the new REST, Gateway, event, and framework surfaces.

## 1.2.2

- Fixed default Gateway startup so Identify no longer requests payload compression without a matching receive decoder, preventing compressed binary payloads from being read as UTF-8 JSON.
- Fixed explicit `zlib-stream` Gateway transport compression so compressed `HELLO` frames are decoded with the same stream decoder used for subsequent dispatch payloads.
- Added local websocket regression coverage for compressed Gateway `HELLO` and dispatch frames.
- Updated README, USAGE, Docsify docs, and the `discordrs-dev` Codex skill guidance for the `1.2.2` Gateway compression hotfix.

## 1.2.1

- Fixed invite-code path injection in `get_invite`, `get_invite_with_options`, and `delete_invite` by validating invite codes before building authenticated REST paths.
- Changed REST request body serialization to return `DiscordError::Json` instead of panicking when user-provided `Serialize` values cannot be represented as JSON.
- Percent-encoded generated REST query strings so timestamps, comma-separated lists, and future string parameters cannot corrupt query boundaries.
- Improved HTTP 429 handling by retrying repeated rate-limit responses up to a bounded limit while continuing to honor route and global rate-limit state.
- Enabled the `cache` feature by default and added `CacheHandle::is_enabled()` so cache-backed manager behavior is explicit in default installs.
- Changed `CacheConfig::default()` to use bounded retention for gateway cache data, added `ClientBuilder::cache_config(...)`, and kept `CacheConfig::unbounded()` as an explicit opt-in.
- Redacted OAuth2 credentials from `Debug` output for OAuth2 clients, code exchanges, refresh tokens, and token responses.
- Added `Snowflake::try_new` and `Snowflake::is_valid` for callers that want early validation while preserving the existing permissive constructor.
- Added fallible command-choice constructors while keeping existing command builder calls panic-free.
- Fixed the all-target Clippy warning in the gateway outbound limiter and added regression tests for invite validation, serialization errors, and repeated rate-limit retries.
- Updated README, USAGE, and Docsify docs for the `1.2.1` security and stability release.

## 1.2.0

- Added a `voice-encode` feature with optional `opus-rs` support, including `PcmFrame`, `AudioSource`, `AudioMixer`, and `VoiceOpusEncoder` for 48 kHz stereo 20 ms PCM-to-Opus playback through the existing voice runtime.
- Added outbound voice playback plumbing for encoded Opus frames, RTP sequence/timestamp/nonce management, and automatic speaking on/off behavior around playback.
- Added DAVE outbound media support with `VoiceDaveySession`, `VoiceDaveFrameEncryptor`, `send_opus_frame_with_dave(...)`, and typed DAVE MLS gateway commands for transition-ready, key-package, commit/welcome, and invalid commit/welcome flows.
- Added an ignored live DAVE MLS transition harness (`tests/live_voice_dave.rs`) so production interoperability can be verified against a real Discord voice session without running live network tests by default.
- Expanded Gateway typed coverage, EventHandler convenience hooks, request-guild-members helpers, interaction payload fields, application command fields, and richer Activity/Presence models.
- Added OAuth2 backend helpers, typed REST coverage for moderation/application/guild administration gaps, and continued the split of HTTP helper/path/body/rate-limit code away from the monolithic HTTP client.
- Added cache storage and eviction controls for guild metadata, emojis, stickers, scheduled events, stage instances, voice state, soundboard, and other long-running bot data.
- Hardened collector deadlines, shard IPC lifetime, voice heartbeat nonce generation, gateway outbound scheduling, reconnect jitter, and HTTP rate-limit bucket cleanup.
- Made coverage reporting stricter by removing broad coverage ignore shortcuts and keeping the release gate on real all-features line coverage.
- Updated README, USAGE, Docsify docs, and the `discordrs-dev` Codex skill guidance for the `1.2.0` public surface.

## 1.1.0

- Added Discord Gateway `zlib-stream` handling that keeps compressed payload state across binary frames and inflates only complete payload boundaries.
- Added multipart file upload support through `reqwest`'s multipart feature, including typed message, webhook, and interaction attachment helpers.
- Added typed webhook message CRUD helpers for token-authenticated webhook message fetch, edit, and delete flows.
- Added typed Poll models and REST/event coverage for poll payloads, vote events, and poll ending.
- Expanded Auto Moderation, Scheduled Event, Audit Log, Sticker, Stage Instance, Welcome Screen, Guild Onboarding, Guild Template, Invite, Integration, Forum, Soundboard, Subscription, SKU, and Entitlement models and REST/event coverage.
- Expanded cache coverage for emoji, stickers, voice states, presences, threads, webhooks, scheduled events, AutoMod rules, invites, integrations, soundboard sounds, and monetization entities with cache policy toggles.
- Added voice receive support for raw UDP packets, RTP parsing, AES-GCM and XChaCha RTP-size transport decrypt, and pure-Rust Opus PCM decoding.
- Added experimental `dave` feature support for DAVE/MLS frame parsing, state tracking, and a `davey`/OpenMLS-backed decryptor hook. Live Discord DAVE interoperability still requires real voice gateway transition testing.
- Changed the HTTP User-Agent version to use `env!("CARGO_PKG_VERSION")` so future package versions no longer need a hard-coded request-header update.
- Updated README, USAGE, Docsify docs, and the `discordrs-dev` Codex skill guidance for the `1.1.0` public surface.

## 1.0.0

- **BREAKING**: Removed the legacy raw `RestClient` convenience methods (`send_message`, `edit_message`, `create_dm_channel`, `create_interaction_response`, and `bulk_overwrite_global_commands`) from the public API. The typed `RestClient` surface is now the supported path, and internal JSON helpers remain crate-private.
- **BREAKING**: Builder implementation submodules are now private. Import builders from `discordrs::builders::{...}` or the crate root re-exports instead of deeper paths such as `discordrs::builders::modal::*`.
- **BREAKING**: `ApplicationCommand` no longer implements `DiscordModel`. Use `ApplicationCommand::id_opt()` and `ApplicationCommand::created_at()` for optional-ID command values.
- Changed gateway event processing to preserve ordering through a dedicated event processor instead of unbounded per-event task spawning.
- Changed unsupported gateway `compress=zlib-stream` configuration to be stripped from normalized URLs so the runtime no longer advertised a mode it could not process.
- Changed interaction request verification to reject stale or future timestamps outside a five-minute freshness window.
- Hardened token-authenticated callback/webhook HTTP paths by rejecting unsafe path segments and omitting bot `Authorization` headers from `/interactions/...` and `/webhooks/...` requests.
- Fixed gateway Identify/Resume payloads to use the raw Discord token instead of an HTTP-style `Bot ` prefix.
- Fixed REST error typing so Discord API failures surface as `DiscordError::Api` / `DiscordError::RateLimit` instead of collapsing into model errors.
- Fixed typed command and autocomplete interactions to preserve nested option `value` / `focused` input data through `CommandInteractionOption`.
- Changed voice state handling to clear stale runtime/session state on disconnect and endpoint loss.
- Added README / USAGE migration notes for the tightened public API surface and canonical replacement paths.

## 0.3.1

- Added safer builder serialization for buttons and select menus so invalid Discord payload combinations are normalized before send.
- Added modal `FILE_UPLOAD` parsing support and `V2ModalSubmission::get_file_values()`.
- Added explicit follow-up webhook methods that accept `application_id` and fail early when it is missing.
- Added `try_interactions_endpoint()` for startup-time Discord public-key validation.
- Changed gateway reconnect behavior to preserve required resume query parameters and stop retrying documented terminal close codes forever.

## 0.3.0

- **BREAKING**: Complete rewrite from a serenity helper library to a standalone Discord bot framework.
- **BREAKING**: Helper functions now take `&DiscordHttpClient` with raw `&str` and `u64` IDs instead of serenity model types.
- **Added**: Gateway WebSocket client behind the `gateway` feature.
- **Added**: `BotClient`, `BotClientBuilder`, `EventHandler`, `Context`, and `TypeMap` for gateway bot runtime.
- **Added**: `DiscordHttpClient`, a reqwest-based REST client with automatic HTTP 429 retry.
- **Added**: `parse_raw_interaction()` and `parse_interaction_context()` for interaction routing.
- **Added**: `V2ModalSubmission` parser that preserves `Label`, `RadioGroup`, `CheckboxGroup`, `Checkbox`, and other V2 modal components.
- **Added**: `InteractionContext` with `id`, `token`, `application_id`, `guild_id`, `channel_id`, and `user_id`.
- **Added**: HTTP Interactions Endpoint behind the `interactions` feature, including Ed25519 request verification.
- **Removed**: All serenity dependencies.
- **Changed**: Module structure reorganized into dedicated `gateway/`, `parsers/`, and `builders/` directories.

## 0.1.3

- Added modal interaction components:
  - `RadioGroupBuilder` for single-choice selection.
  - `CheckboxGroupBuilder` for multi-choice selection.
  - `CheckboxBuilder` for yes/no style toggles.
- Updated package version to `0.1.3` in `Cargo.toml`.
