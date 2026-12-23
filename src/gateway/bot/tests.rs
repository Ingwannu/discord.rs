use crate::model::{test_id, ChannelType, MessageType, PresenceStatus};
use std::sync::Arc;
#[cfg(feature = "sharding")]
use std::sync::Mutex as StdMutex;

use serde_json::{json, Value};
#[cfg(feature = "sharding")]
use tokio::sync::watch;
use tokio::sync::{mpsc, Mutex, RwLock};
#[cfg(feature = "sharding")]
use tokio::task::JoinHandle;
#[cfg(feature = "sharding")]
use tokio::time::sleep;
use tokio::time::Duration;

/// Maps a readable test label ("a", "old-member") to a stable ID. Decimal
/// labels keep their value so they line up with `test_id(n)`; other labels
/// hash (FNV-1a) into the top half of the range, away from small literals.
fn named_id<M: IdMarker>(label: &str) -> Id<M> {
    if let Ok(id) = label.parse() {
        return id;
    }
    let hash = label.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    test_id(hash | (1 << 63))
}

#[cfg(feature = "sharding")]
use super::{auto_shard_plan, ShardSupervisor};
use super::{EventHandler, ShardMessenger};
use crate::bitfield::Intents;
use crate::cache::CacheConfig;
use crate::event::{
    BulkMessageDeleteEvent, ChannelPinsUpdateEvent, Event, EventKind, GuildBanEvent,
    GuildDeletePayload, GuildEmojisUpdateEvent, GuildIntegrationsUpdateEvent, InviteEvent,
    MemberEvent, MemberRemovePayload, MessageDeletePayload, PresenceUpdateEvent, RateLimitedEvent,
    ReactionEvent, ReactionRemoveAllEvent, ReadyPayload, RoleDeletePayload, RoleEvent,
    TypingStartEvent, WebhooksUpdateEvent,
};
// Only the cache-update tests decode these events.
#[cfg(feature = "cache")]
use crate::event::{GuildStickersUpdateEvent, ScheduledEvent};
use crate::gateway::client::{GatewayCommand, GATEWAY_COMMAND_QUEUE_CAPACITY};
use crate::http::DiscordHttpClient;
use crate::model::{
    Attachment, ChannelId, Embed, GuildId, Id, IdMarker, Interaction, Member, Message, MessageId,
    Reaction, RequestChannelInfo, Role, RoleId, User, VoiceServerUpdate, VoiceState,
};
// Only the cache-update tests build these models.
#[cfg(feature = "cache")]
use crate::model::{
    Activity, ActivityType, ComponentInteraction, ComponentInteractionData, ComponentType,
    InteractionContextData, SoundboardSound, StageInstance, StageInstancePrivacyLevel, Sticker,
    StickerFormatType, StickerType, UserId,
};
#[cfg(feature = "sharding")]
use crate::model::{GatewayBot, SessionStartLimit};
#[cfg(feature = "sharding")]
use crate::sharding::{ShardConfig, ShardingManager};
#[cfg(any(feature = "cache", feature = "collectors"))]
use crate::types::Emoji;
#[cfg(feature = "voice")]
use crate::voice::{AudioTrack, VoiceConnectionConfig};

/// Decodes a dispatch from a `Value` payload, keeping the raw payload.
fn decode_event(name: &str, payload: Value) -> Result<Event, crate::DiscordError> {
    crate::event::decode_event(name, &payload.to_string())
}

/// A MESSAGE_UPDATE that only changes `content`.
fn content_update(
    message_id: MessageId,
    channel_id: ChannelId,
    content: &str,
) -> Arc<crate::model::MessageUpdate> {
    let mut update = crate::model::MessageUpdate::new(message_id, channel_id);
    update.content = crate::model::Patch::Value(content.to_string());
    Arc::new(update)
}

/// A PRESENCE_UPDATE as the decoder builds it: no partial user fields, the
/// shared presence carrying the user id.
fn presence_update_event(
    user_id: crate::model::UserId,
    guild_id: GuildId,
    status: crate::model::PresenceStatus,
    activities: Vec<crate::model::Activity>,
) -> Box<PresenceUpdateEvent> {
    Box::new(PresenceUpdateEvent {
        guild_id: Some(guild_id),
        user: None,
        presence: Arc::new(crate::model::Presence {
            user_id: Some(user_id),
            user: None,
            status: Some(status),
            activities: (!activities.is_empty()).then_some(activities),
            client_status: None,
        }),
    })
}

/// Shard pair for cache tests that model a single-shard bot.
#[cfg(feature = "cache")]
const SINGLE_SHARD: (u32, u32) = (0, 1);

#[test]
fn typed_event_decoder_maps_message_create() {
    let event = decode_event(
        "MESSAGE_CREATE",
        json!({
            "id": "2",
            "channel_id": "1",
            "content": "hello",
            "mentions": [],
            "attachments": []
        }),
    )
    .unwrap();

    assert_eq!(event.name(), "MESSAGE_CREATE");
    assert!(
        matches!(event.kind(), EventKind::MessageCreate(message) if message.content == "hello")
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_clears_cache_on_ready() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(1);
    let channel_id = test_id(10);
    let message_id = test_id(11);

    cache
        .upsert_guild(crate::model::Guild {
            id: guild_id,
            name: "discordrs".to_string(),
            ..crate::model::Guild::fixture()
        })
        .await;
    cache
        .upsert_message(Message {
            id: message_id,
            channel_id,
            content: "cached".to_string(),
            ..Message::fixture()
        })
        .await;

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "READY",
            EventKind::Ready(Box::new(ReadyPayload {
                user: User {
                    id: test_id(2),
                    username: "bot".to_string(),
                    ..User::fixture()
                },
                session_id: "session".to_string(),
                application: None,
                resume_gateway_url: None,
            })),
        ),
    )
    .await;

    assert!(cache.guild(guild_id).await.is_none());
    assert!(cache.message(channel_id, message_id).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_merges_partial_message_update_without_wiping_cached_fields() {
    let cache = crate::cache::CacheHandle::new();
    let channel_id = test_id(1);
    let message_id = test_id(2);

    cache
        .upsert_message(Message {
            id: message_id,
            channel_id,
            content: "before".to_string(),
            author: Some(Arc::new(User {
                id: test_id(3),
                username: "alice".to_string(),
                ..User::fixture()
            })),
            attachments: vec![crate::model::Attachment {
                id: test_id(4),
                filename: "file.txt".to_string(),
                ..crate::model::Attachment::fixture()
            }],
            mentions: vec![User {
                id: test_id(5),
                username: "bob".to_string(),
                ..User::fixture()
            }],
            ..Message::fixture()
        })
        .await;

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "MESSAGE_UPDATE",
            EventKind::MessageUpdate(content_update(message_id, channel_id, "after")),
        ),
    )
    .await;

    let cached = cache.message(channel_id, message_id).await.unwrap();
    assert_eq!(cached.content, "after");
    assert_eq!(cached.author.unwrap().username, "alice");
    assert_eq!(cached.attachments.len(), 1);
    assert_eq!(cached.mentions.len(), 1);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_ignores_partial_message_update_without_cached_message() {
    let cache = crate::cache::CacheHandle::new();
    let channel_id = test_id(1);
    let message_id = test_id(2);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "MESSAGE_UPDATE",
            EventKind::MessageUpdate(content_update(message_id, channel_id, "after")),
        ),
    )
    .await;

    assert!(cache.message(channel_id, message_id).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_evicts_bulk_deleted_messages() {
    let cache = crate::cache::CacheHandle::new();
    let channel_id = test_id(1);
    let first = test_id(2);
    let second = test_id(3);

    for message_id in [first, second] {
        cache
            .upsert_message(Message {
                id: message_id,
                channel_id,
                content: "hello".to_string(),
                ..Message::fixture()
            })
            .await;
    }

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "MESSAGE_DELETE_BULK",
            EventKind::MessageDeleteBulk(BulkMessageDeleteEvent {
                ids: vec![first, second],
                channel_id,
                guild_id: None,
            }),
        ),
    )
    .await;

    assert!(cache.message(channel_id, first).await.is_none());
    assert!(cache.message(channel_id, second).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_tracks_user_presence_and_voice_state_events() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(1);
    let channel_id = test_id(2);
    let user_id = test_id(3);
    let message_id = test_id(4);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "USER_UPDATE",
            EventKind::UserUpdate(Box::new(User {
                id: user_id,
                username: "updated".to_string(),
                ..User::fixture()
            })),
        ),
    )
    .await;
    assert_eq!(cache.user(user_id).await.unwrap().username, "updated");

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "MESSAGE_CREATE",
            EventKind::MessageCreate(Arc::new(Message {
                id: message_id,
                channel_id,
                guild_id: Some(guild_id),
                author: Some(Arc::new(User {
                    id: user_id,
                    username: "author".to_string(),
                    ..User::fixture()
                })),
                content: "hello".to_string(),
                ..Message::fixture()
            })),
        ),
    )
    .await;
    assert_eq!(cache.user(user_id).await.unwrap().username, "author");
    assert!(cache.message(channel_id, message_id).await.is_some());

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "PRESENCE_UPDATE",
            EventKind::PresenceUpdate(presence_update_event(
                user_id,
                guild_id,
                PresenceStatus::ONLINE,
                vec![Activity::new(ActivityType::PLAYING, "testing")],
            )),
        ),
    )
    .await;
    let presence = cache.presence(guild_id, user_id).await.unwrap();
    assert_eq!(presence.status.as_deref(), Some("online"));
    assert_eq!(presence.activities.unwrap().len(), 1);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                user_id: Some(user_id),
                member: Some(Member {
                    user: Some(Arc::new(User {
                        id: user_id,
                        username: "voice".to_string(),
                        ..User::fixture()
                    })),
                    ..Member::default()
                }),
                ..VoiceState::default()
            })),
        ),
    )
    .await;
    assert_eq!(cache.user(user_id).await.unwrap().username, "voice");
    assert!(cache.member(guild_id, user_id).await.is_some());
    assert!(cache.voice_state(guild_id, user_id).await.is_some());

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(guild_id),
                channel_id: None,
                user_id: Some(user_id),
                ..VoiceState::default()
            })),
        ),
    )
    .await;
    assert!(cache.voice_state(guild_id, user_id).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_tracks_soundboard_sound_events() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(1);
    let first_sound_id = test_id(10);
    let second_sound_id = test_id(11);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_SOUNDBOARD_SOUND_CREATE",
            EventKind::GuildSoundboardSoundCreate(Box::new(SoundboardSound {
                name: "one".to_string(),
                sound_id: first_sound_id,
                guild_id: Some(guild_id),
                volume: 1.0,
                available: true,
                ..SoundboardSound::fixture()
            })),
        ),
    )
    .await;
    assert!(cache
        .soundboard_sound(guild_id, first_sound_id)
        .await
        .is_some());

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "SOUNDBOARD_SOUNDS",
            EventKind::SoundboardSounds(crate::event::SoundboardSoundsEvent {
                guild_id,
                soundboard_sounds: vec![SoundboardSound {
                    name: "two".to_string(),
                    sound_id: second_sound_id,
                    guild_id: Some(guild_id),
                    volume: 1.0,
                    available: true,
                    ..SoundboardSound::fixture()
                }],
            }),
        ),
    )
    .await;
    assert!(cache
        .soundboard_sound(guild_id, first_sound_id)
        .await
        .is_none());
    assert_eq!(
        cache
            .soundboard_sound(guild_id, second_sound_id)
            .await
            .unwrap()
            .name,
        "two"
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_SOUNDBOARD_SOUND_DELETE",
            EventKind::GuildSoundboardSoundDelete(crate::event::SoundboardSoundDeleteEvent {
                sound_id: second_sound_id,
                guild_id,
            }),
        ),
    )
    .await;
    assert!(cache
        .soundboard_sound(guild_id, second_sound_id)
        .await
        .is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_tracks_guild_metadata_events() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(900);
    let emoji_id = test_id(901);
    let sticker_id = test_id(902);
    let scheduled_event_id = test_id(903);
    let stage_instance_id = test_id(904);
    let stage_channel_id = test_id(905);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_EMOJIS_UPDATE",
            EventKind::GuildEmojisUpdate(GuildEmojisUpdateEvent {
                guild_id,
                emojis: vec![Emoji {
                    id: Some(emoji_id),
                    name: Some("wave".to_string()),
                    ..Emoji::default()
                }],
            }),
        ),
    )
    .await;
    assert_eq!(
        cache
            .emoji(guild_id, emoji_id)
            .await
            .unwrap()
            .name
            .as_deref(),
        Some("wave")
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_STICKERS_UPDATE",
            EventKind::GuildStickersUpdate(GuildStickersUpdateEvent {
                guild_id: Some(guild_id),
                stickers: vec![Sticker {
                    id: sticker_id,
                    name: "ship".to_string(),
                    kind: StickerType::STANDARD,
                    format_type: StickerFormatType::PNG,
                    guild_id: Some(guild_id),
                    ..Sticker::fixture()
                }],
            }),
        ),
    )
    .await;
    assert_eq!(
        cache.sticker(guild_id, sticker_id).await.unwrap().name,
        "ship"
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_SCHEDULED_EVENT_CREATE",
            EventKind::GuildScheduledEventCreate(Box::new(ScheduledEvent {
                id: Some(scheduled_event_id),
                guild_id: Some(guild_id),
                name: Some("town hall".to_string()),
                ..ScheduledEvent::default()
            })),
        ),
    )
    .await;
    assert_eq!(
        cache
            .scheduled_event(guild_id, scheduled_event_id)
            .await
            .unwrap()
            .name
            .as_deref(),
        Some("town hall")
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "STAGE_INSTANCE_CREATE",
            EventKind::StageInstanceCreate(Box::new(StageInstance {
                id: stage_instance_id,
                guild_id,
                channel_id: stage_channel_id,
                topic: "live".to_string(),
                privacy_level: StageInstancePrivacyLevel::GUILD_ONLY,
                ..StageInstance::fixture()
            })),
        ),
    )
    .await;
    assert_eq!(
        cache
            .stage_instance(guild_id, stage_instance_id)
            .await
            .unwrap()
            .topic,
        "live"
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_SCHEDULED_EVENT_DELETE",
            EventKind::GuildScheduledEventDelete(Box::new(ScheduledEvent {
                id: Some(scheduled_event_id),
                guild_id: Some(guild_id),
                ..ScheduledEvent::default()
            })),
        ),
    )
    .await;
    assert!(cache
        .scheduled_event(guild_id, scheduled_event_id)
        .await
        .is_none());

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "STAGE_INSTANCE_DELETE",
            EventKind::StageInstanceDelete(Box::new(StageInstance {
                id: stage_instance_id,
                guild_id,
                ..StageInstance::fixture()
            })),
        ),
    )
    .await;
    assert!(cache
        .stage_instance(guild_id, stage_instance_id)
        .await
        .is_none());
}

#[tokio::test]
async fn event_handler_routes_typed_hooks_and_reserves_raw_for_unknowns() {
    struct RecordingHandler {
        hits: Arc<Mutex<Vec<String>>>,
    }

    impl super::EventHandler for RecordingHandler {
        async fn ready(&self, _ctx: super::Context, ready_data: &ReadyPayload) {
            self.hits
                .lock()
                .await
                .push(format!("ready:{}", ready_data.user.username));
        }

        async fn message_create(&self, _ctx: super::Context, message: Arc<Message>) {
            self.hits
                .lock()
                .await
                .push(format!("message:{}", message.content));
        }

        async fn interaction_create(&self, _ctx: super::Context, interaction: &Interaction) {
            let label = match interaction {
                Interaction::Ping(_) => "interaction:ping",
                _ => "interaction:other",
            };
            self.hits.lock().await.push(label.to_string());
        }

        async fn message_delete_bulk(&self, _ctx: super::Context, event: &BulkMessageDeleteEvent) {
            self.hits
                .lock()
                .await
                .push(format!("bulk:{}", event.ids.len()));
        }

        async fn raw_event(
            &self,
            _ctx: super::Context,
            event_name: &str,
            _data: &serde_json::value::RawValue,
        ) {
            self.hits.lock().await.push(format!("raw:{event_name}"));
        }
    }

    let hits = Arc::new(Mutex::new(Vec::new()));
    let handler = RecordingHandler {
        hits: Arc::clone(&hits),
    };
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );

    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "READY",
                EventKind::Ready(Box::new(ReadyPayload {
                    user: User {
                        id: test_id(1),
                        username: "bot".to_string(),
                        ..User::fixture()
                    },
                    session_id: "session".to_string(),
                    application: None,
                    resume_gateway_url: None,
                })),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "MESSAGE_CREATE",
                EventKind::MessageCreate(Arc::new(Message {
                    id: test_id(2),
                    channel_id: test_id(3),
                    content: "hello".to_string(),
                    ..Message::fixture()
                })),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(
                decode_event(
                    "INTERACTION_CREATE",
                    json!({
                        "id": "4",
                        "application_id": "5",
                        "token": "interaction-token",
                        "type": 1
                    }),
                )
                .unwrap(),
            ),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "MESSAGE_DELETE_BULK",
                EventKind::MessageDeleteBulk(BulkMessageDeleteEvent {
                    ids: vec![test_id(6), test_id(7)],
                    channel_id: test_id(3),
                    guild_id: None,
                }),
            )),
        )
        .await;
    handler
        .handle_event(
            context,
            Arc::new(decode_event("SOMETHING_NEW", json!({ "surprise": true })).unwrap()),
        )
        .await;

    assert_eq!(
        *hits.lock().await,
        vec![
            "ready:bot".to_string(),
            "message:hello".to_string(),
            "interaction:ping".to_string(),
            "bulk:2".to_string(),
            "raw:SOMETHING_NEW".to_string(),
        ]
    );
}

#[tokio::test]
async fn gateway_event_processor_preserves_order_and_sets_application_id() {
    struct OrderedHandler {
        hits: Arc<Mutex<Vec<String>>>,
    }

    impl super::EventHandler for OrderedHandler {
        async fn ready(&self, _ctx: super::Context, _ready_data: &ReadyPayload) {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            self.hits.lock().await.push("ready".to_string());
        }

        async fn message_create(&self, _ctx: super::Context, message: Arc<Message>) {
            self.hits
                .lock()
                .await
                .push(format!("message:{}", message.content));
        }
    }

    let hits = Arc::new(Mutex::new(Vec::new()));
    let handler: Arc<dyn super::ErasedEventHandler> = Arc::new(OrderedHandler {
        hits: Arc::clone(&hits),
    });
    let http = Arc::new(DiscordHttpClient::new("token", None));
    let context = super::Context::new(
        Arc::clone(&http),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let pipeline = super::spawn_event_pipeline(
        handler,
        context,
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();

    ingress.push(super::GatewayDispatch::new(
        "READY".to_string(),
        json!({
            "user": {
                "id": "1",
                "username": "bot"
            },
            "session_id": "session",
            "application": {
                "id": "42"
            },
            "resume_gateway_url": "wss://gateway.discord.gg"
        }),
    ));
    ingress.push(super::GatewayDispatch::new(
        "MESSAGE_CREATE".to_string(),
        json!({
            "id": "2",
            "channel_id": "3",
            "content": "hello",
            "mentions": [],
            "attachments": []
        }),
    ));
    drop(ingress);
    pipeline
        .shutdown(Duration::from_secs(5))
        .await
        .expect("pipeline drains cleanly");

    assert_eq!(http.application_id().map(u64::from), Some(42));
    assert_eq!(
        *hits.lock().await,
        vec!["ready".to_string(), "message:hello".to_string()]
    );
}

#[tokio::test]
async fn type_map_and_context_data_helpers_round_trip_values() {
    let mut map = super::TypeMap::default();
    map.insert::<String>("hello".to_string());
    map.insert::<u32>(7);
    assert_eq!(map.get::<String>().map(String::as_str), Some("hello"));
    assert_eq!(map.get::<u32>().copied(), Some(7));
    *map.get_mut::<u32>().unwrap() = 9;
    assert_eq!(map.get::<u32>().copied(), Some(9));
    assert!(map.get::<bool>().is_none());

    let http = Arc::new(DiscordHttpClient::new("token", Some(test_id(123))));
    let data = Arc::new(RwLock::new(map));
    let context = super::Context::new(Arc::clone(&http), Arc::clone(&data));
    let rest = context.rest();

    assert!(Arc::ptr_eq(&rest, &http));
    assert_eq!(
        context
            .with_data(|values| values.get::<String>().cloned())
            .await,
        Some("hello".to_string())
    );

    context.insert_data::<Vec<u8>>(vec![1, 2, 3]).await;

    assert_eq!(
        context.get_data_cloned::<Vec<u8>>().await,
        Some(vec![1, 2, 3])
    );
    assert_eq!(
        context
            .with_data(|values| values.get::<u32>().copied())
            .await,
        Some(9)
    );
}

#[tokio::test]
async fn context_forwards_shard_commands_and_reports_missing_messenger() {
    let mut context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    context.shard_id = 4;

    let error = context
        .update_presence("offline")
        .await
        .expect_err("missing shard messenger should fail");
    assert!(error.to_string().contains("missing shard messenger"));

    let (command_tx, mut command_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);
    super::write_gateway_commands(&context.gateway_commands).insert(
        4,
        ShardMessenger {
            shard_id: 4,
            command_tx,
        },
    );

    assert_eq!(context.shard_messenger().await.unwrap().shard_id(), 4);

    context.update_presence("online").await.unwrap();
    context.reconnect_shard().await.unwrap();
    context.shutdown_shard().await.unwrap();
    context
        .join_voice(test_id(1), test_id(2), true, false)
        .await
        .unwrap();
    context.leave_voice(test_id(1), false, true).await.unwrap();
    context
        .request_soundboard_sounds(vec![test_id(3)])
        .await
        .unwrap();
    context
        .request_channel_info(RequestChannelInfo::voice_metadata(test_id(3)))
        .await
        .unwrap();

    assert!(matches!(
        command_rx.try_recv().unwrap(),
        GatewayCommand::UpdatePresence(status) if status == "online"
    ));
    assert!(matches!(
        command_rx.try_recv().unwrap(),
        GatewayCommand::Reconnect
    ));
    assert!(matches!(
        command_rx.try_recv().unwrap(),
        GatewayCommand::Shutdown
    ));

    match command_rx.try_recv().unwrap() {
        GatewayCommand::SendPayload(payload) => {
            assert_eq!(payload["d"]["guild_id"], json!("1"));
            assert_eq!(payload["d"]["channel_id"], json!("2"));
            assert_eq!(payload["d"]["self_mute"], json!(true));
            assert_eq!(payload["d"]["self_deaf"], json!(false));
        }
        other => panic!("unexpected gateway command: {other:?}"),
    }

    match command_rx.try_recv().unwrap() {
        GatewayCommand::SendPayload(payload) => {
            assert_eq!(payload["d"]["guild_id"], json!("1"));
            assert_eq!(payload["d"]["channel_id"], Value::Null);
            assert_eq!(payload["d"]["self_mute"], json!(false));
            assert_eq!(payload["d"]["self_deaf"], json!(true));
        }
        other => panic!("unexpected gateway command: {other:?}"),
    }

    match command_rx.try_recv().unwrap() {
        GatewayCommand::SendPayload(payload) => {
            assert_eq!(payload["op"], json!(31));
            assert_eq!(payload["d"]["guild_ids"], json!(["3"]));
            assert_eq!(payload["d"]["channels"], Value::Null);
        }
        other => panic!("unexpected gateway command: {other:?}"),
    }

    match command_rx.try_recv().unwrap() {
        GatewayCommand::RequestChannelInfo(request) => {
            assert_eq!(request.guild_id.get(), 3);
            assert_eq!(
                request.fields,
                vec!["status".to_string(), "voice_start_time".to_string()]
            );
        }
        other => panic!("unexpected gateway command: {other:?}"),
    }
}

#[test]
fn shard_messenger_reports_channel_send_failures() {
    let (command_tx, command_rx) = mpsc::channel(1);
    drop(command_rx);
    let messenger = ShardMessenger {
        shard_id: 9,
        command_tx,
    };

    let error = messenger
        .shutdown()
        .expect_err("closed gateway command channel should fail");

    assert!(error.to_string().contains("failed to send gateway command"));
}

#[test]
fn client_builder_and_rest_helpers_preserve_configuration() {
    let gateway_config = crate::ws::GatewayConnectionConfig::new("wss://gateway.example.test");
    let builder = super::Client::builder("token", Intents::from_bits(7))
        .application_id(test_id(42))
        .type_map_insert::<String>("state".to_string())
        .gateway_config(gateway_config.clone())
        .cache_config(CacheConfig::unbounded().max_total_messages(5))
        .shard(9, 0);

    assert_eq!(builder.application_id, Some(test_id(42)));
    assert_eq!(builder.shard, Some((9, 1)));
    assert_eq!(
        builder.gateway_config.normalized_url(),
        gateway_config.normalized_url()
    );
    assert_eq!(builder.cache_config.max_total_messages, Some(5));
    assert_eq!(builder.cache_config.max_users, None);
    assert_eq!(
        builder.data.get::<String>().map(String::as_str),
        Some("state")
    );

    let rest_only = builder.rest_only();
    assert_eq!(rest_only.application_id().map(u64::from), Some(42));

    let rest = super::Client::rest("other", Some(test_id(7)));
    assert_eq!(rest.application_id().map(u64::from), Some(7));
}

#[tokio::test]
async fn client_builder_start_variants_require_event_handler() {
    let start_error = super::Client::builder("token", Intents::from_bits(0))
        .start()
        .await
        .expect_err("start should fail before network without a handler");
    assert!(start_error
        .to_string()
        .contains("event_handler is required"));

    #[cfg(feature = "sharding")]
    {
        let shard_error = super::Client::builder("token", Intents::from_bits(0))
            .start_shards(0)
            .await
            .expect_err("start_shards should fail before network without a handler");
        assert!(shard_error
            .to_string()
            .contains("event_handler is required"));

        let auto_error = super::Client::builder("token", Intents::from_bits(0))
            .start_auto_shards()
            .await
            .expect_err("start_auto_shards should fail before network without a handler");
        assert!(auto_error.to_string().contains("event_handler is required"));

        let spawn_error = super::Client::builder("token", Intents::from_bits(0))
            .spawn_shards(0)
            .await
            .err()
            .expect("spawn_shards should fail before network without a handler");
        assert!(spawn_error
            .to_string()
            .contains("event_handler is required"));

        let spawn_auto_error = super::Client::builder("token", Intents::from_bits(0))
            .spawn_auto_shards()
            .await
            .err()
            .expect("spawn_auto_shards should fail before network without a handler");
        assert!(spawn_auto_error
            .to_string()
            .contains("event_handler is required"));
    }
}

#[tokio::test]
async fn shared_runtime_context_reuses_shared_state() {
    let mut data = super::TypeMap::new();
    data.insert::<String>("runtime".to_string());
    let runtime = super::SharedRuntime::new(
        "token",
        Some(test_id(77)),
        data,
        CacheConfig::default(),
        None,
    );
    let (command_tx, _command_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);

    super::write_gateway_commands(&runtime.gateway_commands).insert(
        2,
        ShardMessenger {
            shard_id: 2,
            command_tx,
        },
    );

    let context = runtime.context((2, 5));

    assert_eq!(context.shard_pair(), (2, 5));
    assert_eq!(
        context.get_data_cloned::<String>().await,
        Some("runtime".to_string())
    );
    assert_eq!(context.rest().application_id().map(u64::from), Some(77));
    assert_eq!(context.shard_messenger().await.unwrap().shard_id(), 2);
    #[cfg(feature = "sharding")]
    assert_eq!(
        context.shard_info(),
        crate::sharding::ShardInfo { id: 2, total: 5 }
    );

    context.insert_data::<u32>(11).await;
    assert_eq!(runtime.data.read().await.get::<u32>().copied(), Some(11));
}

#[cfg(feature = "collectors")]
#[tokio::test]
async fn shared_runtime_context_reuses_collectors_hub() {
    let runtime = super::SharedRuntime::new(
        "token",
        None,
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let context = runtime.context((0, 1));
    let mut collector = context
        .collectors()
        .message_collector()
        .timeout(std::time::Duration::from_secs(1));

    runtime.collectors.publish(Arc::new(Event::from_kind(
        "MESSAGE_CREATE",
        EventKind::MessageCreate(Arc::new(Message {
            id: test_id(88),
            channel_id: test_id(89),
            content: "shared".to_string(),
            ..Message::fixture()
        })),
    )));

    assert_eq!(collector.next().await.unwrap().content, "shared");
}

#[tokio::test]
async fn process_gateway_dispatch_reports_decode_failures_and_keeps_existing_application_id() {
    struct DispatchHandler {
        hits: Arc<Mutex<Vec<String>>>,
    }

    impl super::EventHandler for DispatchHandler {
        async fn ready(&self, _ctx: super::Context, ready_data: &ReadyPayload) {
            self.hits
                .lock()
                .await
                .push(format!("ready:{}", ready_data.session_id));
        }

        async fn decode_failed(
            &self,
            _ctx: super::Context,
            event_name: &str,
            error: &crate::event::EventDecodeError,
            data: &serde_json::value::RawValue,
        ) {
            assert!(error.message().contains("guild_id"), "{error}");
            assert!(data.get().contains("alice"), "the payload is kept");
            self.hits
                .lock()
                .await
                .push(format!("decode_failed:{event_name}"));
        }
    }

    let hits = Arc::new(Mutex::new(Vec::new()));
    let handler = DispatchHandler {
        hits: Arc::clone(&hits),
    };
    let http = Arc::new(DiscordHttpClient::new("token", Some(test_id(7))));
    let context = super::Context::new(
        Arc::clone(&http),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    for dispatch in [
        super::GatewayDispatch::new(
            "READY".to_string(),
            json!({
                "user": {
                    "id": "1",
                    "username": "bot"
                },
                "session_id": "existing",
                "application": {
                    "id": "42"
                }
            }),
        ),
        super::GatewayDispatch::new(
            "GUILD_MEMBER_ADD".to_string(),
            json!({
                "member": {
                    "user": {
                        "id": "2",
                        "username": "alice"
                    }
                }
            }),
        ),
    ] {
        let event = super::process_gateway_dispatch(
            &context,
            #[cfg(feature = "cache")]
            None,
            dispatch,
            false,
        )
        .await;
        handler.handle_event(context.clone(), event.event).await;
    }

    assert_eq!(http.application_id().map(u64::from), Some(7));
    assert_eq!(
        *hits.lock().await,
        vec![
            "ready:existing".to_string(),
            "decode_failed:GUILD_MEMBER_ADD".to_string()
        ]
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_covers_guild_channel_member_role_and_interaction_paths() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(100);
    let channel_id = test_id(101);
    let user_id = test_id(102);
    let role_id = test_id(103);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_CREATE",
            EventKind::GuildCreate(crate::model::GuildCreatePayload::from(
                crate::model::GuildCreate::from(crate::model::Guild {
                    id: guild_id,
                    name: "guild".to_string(),
                    roles: vec![Role {
                        id: role_id,
                        name: "admin".to_string(),
                        ..Role::fixture()
                    }],
                    ..crate::model::Guild::fixture()
                }),
            )),
        ),
    )
    .await;
    assert_eq!(cache.guild(guild_id).await.unwrap().name, "guild");
    assert_eq!(cache.role(guild_id, role_id).await.unwrap().name, "admin");

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "CHANNEL_CREATE",
            EventKind::ChannelCreate(Arc::new(crate::model::Channel {
                id: channel_id,
                guild_id: Some(guild_id),
                kind: ChannelType::GUILD_TEXT,
                name: Some("general".to_string()),
                ..crate::model::Channel::fixture()
            })),
        ),
    )
    .await;
    assert_eq!(
        cache.channel(channel_id).await.unwrap().name.as_deref(),
        Some("general")
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_MEMBER_ADD",
            EventKind::MemberAdd(MemberEvent {
                guild_id,
                member: Arc::new(Member {
                    user: Some(Arc::new(User {
                        id: user_id,
                        username: "alice".to_string(),
                        ..User::fixture()
                    })),
                    nick: Some("ally".to_string()),
                    ..Member::default()
                }),
            }),
        ),
    )
    .await;
    assert_eq!(
        cache
            .member(guild_id, user_id)
            .await
            .unwrap()
            .nick
            .as_deref(),
        Some("ally")
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_MEMBER_UPDATE",
            // Sends no `nick`: the cached nick stays.
            EventKind::MemberUpdate(Arc::new(crate::model::MemberUpdate::new(
                guild_id,
                User {
                    id: user_id,
                    username: "alice".to_string(),
                    ..User::fixture()
                },
            ))),
        ),
    )
    .await;
    assert_eq!(
        cache
            .member(guild_id, user_id)
            .await
            .unwrap()
            .nick
            .as_deref(),
        Some("ally")
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_ROLE_DELETE",
            EventKind::RoleDelete(RoleDeletePayload { guild_id, role_id }),
        ),
    )
    .await;
    assert!(cache.role(guild_id, role_id).await.is_none());

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_MEMBER_REMOVE",
            EventKind::MemberRemove(Box::new(MemberRemovePayload {
                guild_id,
                user: User {
                    id: user_id,
                    username: "alice".to_string(),
                    ..User::fixture()
                },
            })),
        ),
    )
    .await;
    assert!(cache.member(guild_id, user_id).await.is_none());

    let interaction_channel_id = test_id(104);
    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "INTERACTION_CREATE",
            EventKind::InteractionCreate(Box::new(Interaction::Component(ComponentInteraction {
                context: InteractionContextData {
                    id: test_id(105),
                    application_id: test_id(106),
                    token: "token".to_string(),
                    guild_id: Some(guild_id),
                    channel_id: Some(interaction_channel_id),
                    ..InteractionContextData::fixture()
                },
                data: ComponentInteractionData {
                    custom_id: "button".to_string(),
                    component_type: ComponentType::BUTTON,
                    id: None,
                    values: vec![],
                    resolved: None,
                },
            }))),
        ),
    )
    .await;

    let interaction_channel = cache.channel(interaction_channel_id).await.unwrap();
    assert_eq!(interaction_channel.guild_id, Some(guild_id));

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "CHANNEL_DELETE",
            EventKind::ChannelDelete(Box::new(crate::model::Channel {
                id: channel_id,
                ..crate::model::Channel::fixture()
            })),
        ),
    )
    .await;
    assert!(cache.channel(channel_id).await.is_none());

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_DELETE",
            EventKind::GuildDelete(GuildDeletePayload {
                id: guild_id,
                unavailable: None,
            }),
        ),
    )
    .await;
    assert!(cache.guild(guild_id).await.is_none());
    assert!(cache.channel(interaction_channel_id).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_leaves_cache_unchanged_for_noop_event_variants() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(300);
    let channel_id = test_id(301);
    let message_id = test_id(302);

    cache
        .upsert_guild(crate::model::Guild {
            id: guild_id,
            name: "guild".to_string(),
            ..crate::model::Guild::fixture()
        })
        .await;
    cache
        .upsert_channel(crate::model::Channel {
            id: channel_id,
            guild_id: Some(guild_id),
            kind: ChannelType::GUILD_TEXT,
            name: Some("general".to_string()),
            ..crate::model::Channel::fixture()
        })
        .await;
    cache
        .upsert_message(Message {
            id: message_id,
            channel_id,
            guild_id: Some(guild_id),
            content: "cached".to_string(),
            ..Message::fixture()
        })
        .await;

    let events = vec![
        Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                user_id: Some(test_id(400)),
                ..VoiceState::default()
            })),
        ),
        Event::from_kind(
            "VOICE_SERVER_UPDATE",
            EventKind::VoiceServerUpdate(Box::new(VoiceServerUpdate {
                guild_id,
                token: "voice-token".to_string(),
                endpoint: Some("voice.example.test".to_string()),
            })),
        ),
        Event::from_kind(
            "CHANNEL_PINS_UPDATE",
            EventKind::ChannelPinsUpdate(ChannelPinsUpdateEvent {
                channel_id,
                guild_id: Some(guild_id),
                last_pin_timestamp: Some("2024-01-01T00:00:00Z".to_string()),
            }),
        ),
        Event::from_kind(
            "GUILD_BAN_ADD",
            EventKind::GuildBanAdd(Box::new(GuildBanEvent {
                guild_id,
                user: User {
                    id: test_id(401),
                    username: "banned".to_string(),
                    ..User::fixture()
                },
            })),
        ),
        Event::from_kind(
            "GUILD_BAN_REMOVE",
            EventKind::GuildBanRemove(Box::new(GuildBanEvent {
                guild_id,
                user: User {
                    id: test_id(402),
                    username: "unbanned".to_string(),
                    ..User::fixture()
                },
            })),
        ),
        Event::from_kind(
            "GUILD_EMOJIS_UPDATE",
            EventKind::GuildEmojisUpdate(GuildEmojisUpdateEvent {
                guild_id,
                emojis: vec![],
            }),
        ),
        Event::from_kind(
            "GUILD_INTEGRATIONS_UPDATE",
            EventKind::GuildIntegrationsUpdate(GuildIntegrationsUpdateEvent {
                guild_id: Some(guild_id),
            }),
        ),
        Event::from_kind(
            "WEBHOOKS_UPDATE",
            EventKind::WebhooksUpdate(WebhooksUpdateEvent {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
            }),
        ),
        Event::from_kind(
            "INVITE_CREATE",
            EventKind::InviteCreate(Box::new(InviteEvent {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                code: Some("invite".to_string()),
                inviter: None,
                uses: None,
                max_uses: None,
                max_age: None,
                temporary: None,
                created_at: None,
                expires_at: None,
                target_type: None,
                target_user: None,
            })),
        ),
        Event::from_kind(
            "INVITE_DELETE",
            EventKind::InviteDelete(Box::new(InviteEvent {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                code: Some("invite".to_string()),
                inviter: None,
                uses: None,
                max_uses: None,
                max_age: None,
                temporary: None,
                created_at: None,
                expires_at: None,
                target_type: None,
                target_user: None,
            })),
        ),
        Event::from_kind(
            "MESSAGE_REACTION_ADD",
            EventKind::MessageReactionAdd(Box::new(ReactionEvent {
                user_id: Some(test_id(403)),
                channel_id: Some(channel_id),
                message_id: Some(message_id),
                guild_id: Some(guild_id),
                emoji: None,
                ..ReactionEvent::default()
            })),
        ),
        Event::from_kind(
            "MESSAGE_REACTION_REMOVE",
            EventKind::MessageReactionRemove(Box::new(ReactionEvent {
                user_id: Some(test_id(404)),
                channel_id: Some(channel_id),
                message_id: Some(message_id),
                guild_id: Some(guild_id),
                emoji: None,
                ..ReactionEvent::default()
            })),
        ),
        Event::from_kind(
            "MESSAGE_REACTION_REMOVE_ALL",
            EventKind::MessageReactionRemoveAll(ReactionRemoveAllEvent {
                channel_id: Some(channel_id),
                message_id: Some(message_id),
                guild_id: Some(guild_id),
            }),
        ),
        Event::from_kind(
            "TYPING_START",
            EventKind::TypingStart(TypingStartEvent {
                channel_id: Some(channel_id),
                guild_id: Some(guild_id),
                user_id: Some(test_id(405)),
                timestamp: Some(123),
            }),
        ),
        Event::from_kind(
            "PRESENCE_UPDATE",
            EventKind::PresenceUpdate(presence_update_event(
                test_id(406),
                guild_id,
                PresenceStatus::ONLINE,
                Vec::new(),
            )),
        ),
        decode_event("UNKNOWN_EVENT", json!({})).unwrap(),
    ];

    let context = pipeline_test_context(SINGLE_SHARD);
    for event in events {
        super::apply_cache_updates(&cache, SINGLE_SHARD, &event).await;
        // The default EventHandler hooks accept every variant as no-ops.
        NoopEventHandler
            .handle_event(context.clone(), Arc::new(event))
            .await;
    }

    assert_eq!(cache.guild(guild_id).await.unwrap().name, "guild");
    assert_eq!(
        cache.channel(channel_id).await.unwrap().name.as_deref(),
        Some("general")
    );
    assert_eq!(
        cache.message(channel_id, message_id).await.unwrap().content,
        "cached"
    );
}

#[tokio::test]
async fn event_handler_routes_additional_typed_hooks() {
    struct ExtendedHandler {
        hits: Arc<Mutex<Vec<String>>>,
    }

    impl super::EventHandler for ExtendedHandler {
        async fn member_add(&self, _ctx: super::Context, guild_id: GuildId, member: Arc<Member>) {
            self.hits.lock().await.push(format!(
                "member_add:{}:{}",
                guild_id,
                member.user.as_ref().unwrap().id
            ));
        }

        async fn role_delete(&self, _ctx: super::Context, guild_id: GuildId, role_id: RoleId) {
            self.hits
                .lock()
                .await
                .push(format!("role_delete:{}:{}", guild_id, role_id));
        }

        async fn message_delete(
            &self,
            _ctx: super::Context,
            channel_id: ChannelId,
            message_id: MessageId,
        ) {
            self.hits
                .lock()
                .await
                .push(format!("message_delete:{}:{}", channel_id, message_id));
        }

        async fn channel_pins_update(&self, _ctx: super::Context, event: &ChannelPinsUpdateEvent) {
            self.hits.lock().await.push(format!(
                "pins:{}:{}",
                event.channel_id,
                event.last_pin_timestamp.as_deref().unwrap()
            ));
        }

        async fn guild_ban_add(&self, _ctx: super::Context, event: &GuildBanEvent) {
            self.hits
                .lock()
                .await
                .push(format!("ban_add:{}:{}", event.guild_id, event.user.id));
        }

        async fn voice_server_update(&self, _ctx: super::Context, data: &VoiceServerUpdate) {
            self.hits
                .lock()
                .await
                .push(format!("voice_server:{}:{}", data.guild_id, data.token));
        }

        async fn reaction_remove_all(&self, _ctx: super::Context, event: &ReactionRemoveAllEvent) {
            self.hits.lock().await.push(format!(
                "reaction_all:{}:{}",
                event.channel_id.unwrap(),
                event.message_id.unwrap()
            ));
        }

        async fn presence_update(&self, _ctx: super::Context, event: &PresenceUpdateEvent) {
            self.hits.lock().await.push(format!(
                "presence:{}:{}",
                event.user_id().unwrap(),
                event.status().unwrap()
            ));
        }

        async fn gateway_rate_limited(&self, _ctx: super::Context, event: &RateLimitedEvent) {
            self.hits
                .lock()
                .await
                .push(format!("rate_limited:{}", event.opcode.unwrap()));
        }
    }

    let hits = Arc::new(Mutex::new(Vec::new()));
    let handler = ExtendedHandler {
        hits: Arc::clone(&hits),
    };
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );

    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "GUILD_MEMBER_ADD",
                EventKind::MemberAdd(MemberEvent {
                    guild_id: test_id(1),
                    member: Arc::new(Member {
                        user: Some(Arc::new(User {
                            id: test_id(2),
                            username: "alice".to_string(),
                            ..User::fixture()
                        })),
                        ..Member::default()
                    }),
                }),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "GUILD_ROLE_DELETE",
                EventKind::RoleDelete(RoleDeletePayload {
                    guild_id: test_id(3),
                    role_id: test_id(4),
                }),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "MESSAGE_DELETE",
                EventKind::MessageDelete(MessageDeletePayload {
                    id: test_id(5),
                    channel_id: test_id(6),
                    guild_id: None,
                }),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "CHANNEL_PINS_UPDATE",
                EventKind::ChannelPinsUpdate(ChannelPinsUpdateEvent {
                    channel_id: test_id(7),
                    guild_id: None,
                    last_pin_timestamp: Some("2024-01-01T00:00:00Z".to_string()),
                }),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "GUILD_BAN_ADD",
                EventKind::GuildBanAdd(Box::new(GuildBanEvent {
                    guild_id: test_id(8),
                    user: User {
                        id: test_id(9),
                        username: "banned".to_string(),
                        ..User::fixture()
                    },
                })),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "VOICE_SERVER_UPDATE",
                EventKind::VoiceServerUpdate(Box::new(VoiceServerUpdate {
                    guild_id: test_id(10),
                    token: "voice-token".to_string(),
                    endpoint: Some("voice.discord.media".to_string()),
                })),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "MESSAGE_REACTION_REMOVE_ALL",
                EventKind::MessageReactionRemoveAll(ReactionRemoveAllEvent {
                    channel_id: Some(test_id(11)),
                    message_id: Some(test_id(12)),
                    guild_id: None,
                }),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "PRESENCE_UPDATE",
                EventKind::PresenceUpdate(presence_update_event(
                    test_id(13),
                    test_id(14),
                    PresenceStatus::ONLINE,
                    Vec::new(),
                )),
            )),
        )
        .await;
    handler
        .handle_event(
            context.clone(),
            Arc::new(Event::from_kind(
                "RATE_LIMITED",
                EventKind::RateLimited(Box::new(RateLimitedEvent {
                    opcode: Some(8),
                    retry_after: Some(1.5),
                    meta: Some(json!({ "guild_id": "14" })),
                })),
            )),
        )
        .await;

    assert_eq!(
        *hits.lock().await,
        vec![
            "member_add:1:2".to_string(),
            "role_delete:3:4".to_string(),
            "message_delete:6:5".to_string(),
            "pins:7:2024-01-01T00:00:00Z".to_string(),
            "ban_add:8:9".to_string(),
            "voice_server:10:voice-token".to_string(),
            "reaction_all:11:12".to_string(),
            "presence:13:online".to_string(),
            "rate_limited:8".to_string(),
        ]
    );
}

#[tokio::test]
async fn event_handler_default_impl_accepts_remaining_event_variants() {
    struct NoopHandler;

    impl super::EventHandler for NoopHandler {}

    let handler = NoopHandler;
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );

    let guild_id = test_id(500);
    let channel_id = test_id(501);
    let user_id = test_id(502);
    let role_id = test_id(503);
    let message_id = test_id(504);

    let events = vec![
        Event::from_kind(
            "GUILD_CREATE",
            EventKind::GuildCreate(crate::model::GuildCreatePayload::from(
                crate::model::GuildCreate::from(crate::model::Guild {
                    id: guild_id,
                    name: "guild".to_string(),
                    ..crate::model::Guild::fixture()
                }),
            )),
        ),
        Event::from_kind(
            "GUILD_UPDATE",
            EventKind::GuildUpdate(Box::new(crate::model::GuildUpdate::from(
                crate::model::Guild {
                    id: guild_id,
                    name: "guild-updated".to_string(),
                    ..crate::model::Guild::fixture()
                },
            ))),
        ),
        Event::from_kind(
            "GUILD_DELETE",
            EventKind::GuildDelete(GuildDeletePayload {
                id: guild_id,
                unavailable: Some(true),
            }),
        ),
        Event::from_kind(
            "CHANNEL_CREATE",
            EventKind::ChannelCreate(Arc::new(crate::model::Channel {
                id: channel_id,
                guild_id: Some(guild_id),
                kind: ChannelType::GUILD_TEXT,
                name: Some("general".to_string()),
                ..crate::model::Channel::fixture()
            })),
        ),
        Event::from_kind(
            "CHANNEL_UPDATE",
            EventKind::ChannelUpdate(Arc::new(crate::model::Channel {
                id: channel_id,
                guild_id: Some(guild_id),
                kind: ChannelType::GUILD_TEXT,
                name: Some("general-2".to_string()),
                ..crate::model::Channel::fixture()
            })),
        ),
        Event::from_kind(
            "CHANNEL_DELETE",
            EventKind::ChannelDelete(Box::new(crate::model::Channel {
                id: channel_id,
                guild_id: Some(guild_id),
                kind: ChannelType::GUILD_TEXT,
                ..crate::model::Channel::fixture()
            })),
        ),
        Event::from_kind(
            "GUILD_MEMBER_UPDATE",
            EventKind::MemberUpdate(Arc::new(crate::model::MemberUpdate::new(
                guild_id,
                User {
                    id: user_id,
                    username: "member".to_string(),
                    ..User::fixture()
                },
            ))),
        ),
        Event::from_kind(
            "GUILD_MEMBER_REMOVE",
            EventKind::MemberRemove(Box::new(MemberRemovePayload {
                guild_id,
                user: User {
                    id: user_id,
                    username: "member".to_string(),
                    ..User::fixture()
                },
            })),
        ),
        Event::from_kind(
            "GUILD_ROLE_CREATE",
            EventKind::RoleCreate(Box::new(RoleEvent {
                guild_id,
                role: std::sync::Arc::new(Role {
                    id: role_id,
                    name: "role".to_string(),
                    ..Role::fixture()
                }),
            })),
        ),
        Event::from_kind(
            "GUILD_ROLE_UPDATE",
            EventKind::RoleUpdate(Box::new(RoleEvent {
                guild_id,
                role: std::sync::Arc::new(Role {
                    id: role_id,
                    name: "role-updated".to_string(),
                    ..Role::fixture()
                }),
            })),
        ),
        Event::from_kind(
            "MESSAGE_UPDATE",
            EventKind::MessageUpdate(content_update(message_id, channel_id, "updated")),
        ),
        Event::from_kind(
            "GUILD_BAN_REMOVE",
            EventKind::GuildBanRemove(Box::new(GuildBanEvent {
                guild_id,
                user: User {
                    id: user_id,
                    username: "member".to_string(),
                    ..User::fixture()
                },
            })),
        ),
        Event::from_kind(
            "GUILD_EMOJIS_UPDATE",
            EventKind::GuildEmojisUpdate(GuildEmojisUpdateEvent {
                guild_id,
                emojis: vec![],
            }),
        ),
        Event::from_kind(
            "GUILD_INTEGRATIONS_UPDATE",
            EventKind::GuildIntegrationsUpdate(GuildIntegrationsUpdateEvent {
                guild_id: Some(guild_id),
            }),
        ),
        Event::from_kind(
            "WEBHOOKS_UPDATE",
            EventKind::WebhooksUpdate(WebhooksUpdateEvent {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
            }),
        ),
        Event::from_kind(
            "INVITE_CREATE",
            EventKind::InviteCreate(Box::new(InviteEvent {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                code: Some("invite-create".to_string()),
                inviter: None,
                uses: None,
                max_uses: None,
                max_age: None,
                temporary: None,
                created_at: None,
                expires_at: None,
                target_type: None,
                target_user: None,
            })),
        ),
        Event::from_kind(
            "INVITE_DELETE",
            EventKind::InviteDelete(Box::new(InviteEvent {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                code: Some("invite-delete".to_string()),
                inviter: None,
                uses: None,
                max_uses: None,
                max_age: None,
                temporary: None,
                created_at: None,
                expires_at: None,
                target_type: None,
                target_user: None,
            })),
        ),
        Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(guild_id),
                channel_id: Some(channel_id),
                user_id: Some(user_id),
                ..VoiceState::default()
            })),
        ),
        Event::from_kind(
            "MESSAGE_REACTION_ADD",
            EventKind::MessageReactionAdd(Box::new(ReactionEvent {
                user_id: Some(user_id),
                channel_id: Some(channel_id),
                message_id: Some(message_id),
                guild_id: Some(guild_id),
                emoji: None,
                ..ReactionEvent::default()
            })),
        ),
        Event::from_kind(
            "MESSAGE_REACTION_REMOVE",
            EventKind::MessageReactionRemove(Box::new(ReactionEvent {
                user_id: Some(user_id),
                channel_id: Some(channel_id),
                message_id: Some(message_id),
                guild_id: Some(guild_id),
                emoji: None,
                ..ReactionEvent::default()
            })),
        ),
        Event::from_kind(
            "TYPING_START",
            EventKind::TypingStart(TypingStartEvent {
                channel_id: Some(channel_id),
                guild_id: Some(test_id(500)),
                user_id: Some(test_id(502)),
                timestamp: Some(321),
            }),
        ),
    ];

    for event in events {
        handler.handle_event(context.clone(), Arc::new(event)).await;
    }
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_handles_message_create_delete_and_non_channel_component_cases() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(700);
    let channel_id = test_id(701);
    let message_id = test_id(702);
    let role_id = test_id(703);

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_ROLE_CREATE",
            EventKind::RoleCreate(Box::new(RoleEvent {
                guild_id,
                role: std::sync::Arc::new(Role {
                    id: role_id,
                    name: "reader".to_string(),
                    ..Role::fixture()
                }),
            })),
        ),
    )
    .await;
    assert_eq!(cache.role(guild_id, role_id).await.unwrap().name, "reader");

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_ROLE_UPDATE",
            EventKind::RoleUpdate(Box::new(RoleEvent {
                guild_id,
                role: std::sync::Arc::new(Role {
                    id: role_id,
                    name: "writer".to_string(),
                    ..Role::fixture()
                }),
            })),
        ),
    )
    .await;
    assert_eq!(cache.role(guild_id, role_id).await.unwrap().name, "writer");

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "MESSAGE_CREATE",
            EventKind::MessageCreate(Arc::new(Message {
                id: message_id,
                channel_id,
                guild_id: Some(guild_id),
                content: "created".to_string(),
                ..Message::fixture()
            })),
        ),
    )
    .await;
    assert_eq!(
        cache.message(channel_id, message_id).await.unwrap().content,
        "created"
    );

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "MESSAGE_DELETE",
            EventKind::MessageDelete(MessageDeletePayload {
                id: message_id,
                channel_id,
                guild_id: Some(guild_id),
            }),
        ),
    )
    .await;
    assert!(cache.message(channel_id, message_id).await.is_none());

    let missing_channel_id = test_id(704);
    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "INTERACTION_CREATE",
            EventKind::InteractionCreate(Box::new(Interaction::Component(ComponentInteraction {
                context: InteractionContextData {
                    id: test_id(705),
                    application_id: test_id(706),
                    token: "token".to_string(),
                    guild_id: Some(guild_id),
                    channel_id: None,
                    ..InteractionContextData::fixture()
                },
                data: ComponentInteractionData {
                    custom_id: "button".to_string(),
                    component_type: ComponentType::BUTTON,
                    id: None,
                    values: vec![],
                    resolved: None,
                },
            }))),
        ),
    )
    .await;
    assert!(cache.channel(missing_channel_id).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn context_manager_accessors_reuse_the_underlying_cache() {
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let guild_id = test_id(720);
    let channel_id = test_id(721);
    let user_id = test_id(722);
    let message_id = test_id(723);
    let role_id = test_id(724);

    context
        .cache
        .upsert_guild(crate::model::Guild {
            id: guild_id,
            name: "guild".to_string(),
            ..crate::model::Guild::fixture()
        })
        .await;
    context
        .cache
        .upsert_channel(crate::model::Channel {
            id: channel_id,
            guild_id: Some(guild_id),
            kind: ChannelType::GUILD_TEXT,
            name: Some("general".to_string()),
            ..crate::model::Channel::fixture()
        })
        .await;
    context
        .cache
        .upsert_member(
            guild_id,
            user_id,
            Member {
                user: Some(Arc::new(User {
                    id: user_id,
                    username: "alice".to_string(),
                    ..User::fixture()
                })),
                ..Member::default()
            },
        )
        .await;
    context
        .cache
        .upsert_message(Message {
            id: message_id,
            channel_id,
            guild_id: Some(guild_id),
            content: "cached".to_string(),
            ..Message::fixture()
        })
        .await;
    context
        .cache
        .upsert_role(
            guild_id,
            Role {
                id: role_id,
                name: "reader".to_string(),
                ..Role::fixture()
            },
        )
        .await;

    assert_eq!(
        context.guilds().cached(guild_id).await.unwrap().name,
        "guild"
    );
    assert_eq!(
        context
            .channels()
            .cached(channel_id)
            .await
            .unwrap()
            .name
            .as_deref(),
        Some("general")
    );
    assert_eq!(
        context
            .members()
            .cached(guild_id, user_id)
            .await
            .unwrap()
            .user
            .unwrap()
            .username,
        "alice"
    );
    assert_eq!(
        context
            .messages()
            .cached(channel_id, message_id)
            .await
            .unwrap()
            .content,
        "cached"
    );
    assert_eq!(
        context
            .roles()
            .cached(guild_id, role_id)
            .await
            .unwrap()
            .name,
        "reader"
    );
    assert!(context.guilds().contains(guild_id).await);
    assert!(context.channels().contains(channel_id).await);
    assert!(context.members().contains(guild_id, user_id).await);
    assert!(context.messages().contains(channel_id, message_id).await);
    assert!(context.roles().contains(guild_id, role_id).await);
    assert_eq!(context.guilds().list_cached().await.len(), 1);
    assert_eq!(context.channels().list_cached().await.len(), 1);
    assert_eq!(context.members().list_cached(guild_id).await.len(), 1);
    assert_eq!(context.messages().list_cached(channel_id).await.len(), 1);
    assert_eq!(context.roles().list_cached(guild_id).await.len(), 1);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_ignores_non_component_interactions() {
    let cache = crate::cache::CacheHandle::new();
    let event = decode_event(
        "INTERACTION_CREATE",
        json!({
            "id": "730",
            "application_id": "731",
            "token": "token",
            "type": 1
        }),
    )
    .expect("ping interaction should decode");

    super::apply_cache_updates(&cache, SINGLE_SHARD, &event).await;

    assert!(cache.channels().await.is_empty());
    assert!(cache.guilds().await.is_empty());
}

#[test]
fn merge_message_update_only_overwrites_fields_present_in_raw_payload() {
    let cached = Message {
        id: test_id(1),
        channel_id: test_id(10),
        guild_id: Some(test_id(20)),
        content: "before".to_string(),
        author: Some(Arc::new(User {
            id: test_id(2),
            username: "alice".to_string(),
            ..User::fixture()
        })),
        pinned: Some(true),
        tts: Some(true),
        flags: Some(64),
        webhook_id: Some(test_id(30)),
        ..Message::fixture()
    };

    let update: crate::model::MessageUpdate = serde_json::from_value(json!({
        "id": "1",
        "channel_id": "10",
        "content": "after",
        "pinned": false
    }))
    .unwrap();
    let mut merged = cached;
    assert!(update.apply_to(&mut merged));

    assert_eq!(merged.content, "after");
    assert_eq!(merged.pinned, Some(false));
    assert_eq!(merged.guild_id, Some(test_id(20)));
    assert_eq!(merged.author.unwrap().username, "alice");
    assert_eq!(merged.tts, Some(true));
    assert_eq!(merged.flags, Some(64));
    assert_eq!(merged.webhook_id, Some(test_id(30)));
}

#[test]
fn merge_message_update_replaces_only_selected_complex_fields() {
    let cached = Message {
        id: test_id(1),
        channel_id: test_id(10),
        guild_id: Some(test_id(20)),
        author: Some(Arc::new(User {
            id: test_id(2),
            username: "alice".to_string(),
            ..User::fixture()
        })),
        member: Some(Member {
            nick: Some("ally".to_string()),
            ..Member::default()
        }),
        timestamp: Some("before-ts".to_string()),
        edited_timestamp: Some("before-edit".to_string()),
        mentions: vec![User {
            id: test_id(3),
            username: "bob".to_string(),
            ..User::fixture()
        }],
        attachments: vec![Attachment {
            id: test_id(4),
            filename: "old.txt".to_string(),
            ..Attachment::fixture()
        }],
        kind: Some(MessageType::RECIPIENT_ADD),
        pinned: Some(true),
        tts: Some(true),
        flags: Some(64),
        webhook_id: Some(test_id(5)),
        embeds: vec![Embed {
            title: Some("old".to_string()),
            ..Embed::default()
        }],
        reactions: vec![Reaction {
            count: 1,
            me: true,
            ..Reaction::default()
        }],
        ..Message::fixture()
    };

    let update: crate::model::MessageUpdate = serde_json::from_value(json!({
        "id": "1",
        "channel_id": "10",
        "guild_id": "21",
        "author": { "id": "6", "username": "eve" },
        "member": { "nick": "eve-nick" },
        "timestamp": "after-ts",
        "mentions": [{ "id": "7", "username": "mallory" }],
        "attachments": [{ "id": "8", "filename": "new.txt" }],
        "type": 19,
        "tts": false,
        "flags": 0,
        "embeds": [{ "title": "new" }],
        "reactions": [{ "count": 9, "me": false }]
    }))
    .unwrap();
    let mut merged = cached;
    assert!(update.apply_to(&mut merged));

    assert_eq!(merged.guild_id, Some(test_id(21)));
    assert_eq!(merged.author.unwrap().username, "eve");
    assert_eq!(merged.member.unwrap().nick.as_deref(), Some("eve-nick"));
    assert_eq!(merged.timestamp.as_deref(), Some("after-ts"));
    assert_eq!(merged.edited_timestamp.as_deref(), Some("before-edit"));
    assert_eq!(merged.mentions[0].username, "mallory");
    assert_eq!(merged.attachments[0].filename, "new.txt");
    assert_eq!(merged.kind, Some(MessageType::REPLY));
    assert_eq!(merged.pinned, Some(true));
    assert_eq!(merged.tts, Some(false));
    assert_eq!(merged.flags, Some(0));
    assert_eq!(merged.webhook_id, Some(test_id(5)));
    assert_eq!(merged.embeds[0].title.as_deref(), Some("new"));
    assert_eq!(merged.reactions[0].count, 9);
}

#[test]
fn shard_messenger_builds_voice_state_update_gateway_payload() {
    let (command_tx, mut command_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);
    let messenger = ShardMessenger {
        shard_id: 0,
        command_tx,
    };

    messenger
        .join_voice(test_id(1), test_id(2), false, true)
        .unwrap();

    match command_rx.try_recv().unwrap() {
        GatewayCommand::SendPayload(payload) => {
            assert_eq!(payload["op"], serde_json::json!(4));
            assert_eq!(payload["d"]["guild_id"], serde_json::json!("1"));
            assert_eq!(payload["d"]["channel_id"], serde_json::json!("2"));
            assert_eq!(payload["d"]["self_mute"], serde_json::json!(false));
            assert_eq!(payload["d"]["self_deaf"], serde_json::json!(true));
        }
        other => panic!("unexpected gateway command: {other:?}"),
    }
}

#[tokio::test]
async fn context_new_keeps_legacy_http_and_data_entry_points() {
    let http = Arc::new(crate::http::DiscordHttpClient::new("token", None));
    let data = Arc::new(RwLock::new(super::TypeMap::new()));
    let context = super::Context::new(Arc::clone(&http), Arc::clone(&data));

    assert!(Arc::ptr_eq(&context.http, &http));
    assert!(Arc::ptr_eq(&context.data, &data));
    assert_eq!(context.shard_pair(), (0, 1));
}

#[cfg(feature = "collectors")]
#[tokio::test]
async fn process_gateway_dispatch_publishes_events_to_collectors() {
    struct NoopHandler;

    impl super::EventHandler for NoopHandler {}

    let handler = NoopHandler;
    let http = Arc::new(DiscordHttpClient::new("token", None));
    let context = super::Context::new(
        Arc::clone(&http),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let collectors = context.collectors().clone();
    let mut message_collector = collectors
        .message_collector()
        .timeout(std::time::Duration::from_secs(1));
    let mut component_collector = collectors
        .component_collector()
        .timeout(std::time::Duration::from_secs(1));

    for dispatch in [
        super::GatewayDispatch::new(
            "MESSAGE_CREATE".to_string(),
            json!({
                "id": "201",
                "channel_id": "202",
                "content": "collector-message",
                "mentions": [],
                "attachments": []
            }),
        ),
        super::GatewayDispatch::new(
            "INTERACTION_CREATE".to_string(),
            json!({
                "id": "203",
                "application_id": "204",
                "token": "token",
                "channel_id": "205",
                "guild_id": "206",
                "type": 3,
                "data": {
                    "custom_id": "button",
                    "component_type": 2,
                    "values": ["one"]
                }
            }),
        ),
    ] {
        let event = super::process_gateway_dispatch(
            &context,
            #[cfg(feature = "cache")]
            None,
            dispatch,
            false,
        )
        .await;
        handler.handle_event(context.clone(), event.event).await;
    }

    assert_eq!(
        message_collector.next().await.unwrap().content,
        "collector-message"
    );
    let component = component_collector.next().await.unwrap();
    assert_eq!(component.context.channel_id, Some(test_id(205)));
    assert_eq!(component.data.custom_id, "button");
}

#[cfg(feature = "voice")]
#[tokio::test]
async fn context_voice_wrappers_and_apply_voice_updates_share_state() {
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let guild_id = test_id(301);
    let channel_id = test_id(302);
    let user_id = test_id(303);

    let state = context
        .connect_voice(VoiceConnectionConfig::new(guild_id, channel_id))
        .await;
    assert_eq!(state.guild_id, guild_id);
    assert!(matches!(
        context.voice().read().await.connection(test_id(301)),
        Some(existing) if existing.channel_id == channel_id
    ));

    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(test_id(301)),
                channel_id: Some(test_id(302)),
                user_id: Some(user_id),
                session_id: Some("session".to_string()),
                self_mute: false,
                self_deaf: false,
                ..VoiceState::default()
            })),
        ),
    )
    .await;
    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "VOICE_SERVER_UPDATE",
            EventKind::VoiceServerUpdate(Box::new(VoiceServerUpdate {
                guild_id: test_id(301),
                token: "voice-token".to_string(),
                endpoint: Some("voice.discord.media".to_string()),
            })),
        ),
    )
    .await;

    let runtime = context
        .voice_runtime_config(test_id(301), user_id)
        .await
        .expect("voice runtime config should be ready after updates");
    assert_eq!(runtime.server_id, test_id(301));

    let queue_position = context
        .enqueue_voice_track(test_id(301), AudioTrack::new("track-1", "memory://track"))
        .await;
    assert_eq!(queue_position, Some(1));

    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "READY",
            EventKind::Ready(Box::new(ReadyPayload {
                user: User {
                    id: test_id(1),
                    username: "bot".to_string(),
                    ..User::fixture()
                },
                session_id: "session".to_string(),
                application: None,
                resume_gateway_url: None,
            })),
        ),
    )
    .await;
    assert!(context
        .voice_runtime_config(test_id(301), user_id)
        .await
        .is_some());

    let disconnected = context
        .disconnect_voice(test_id(301))
        .await
        .expect("tracked voice connection should disconnect");
    assert_eq!(disconnected.guild_id, test_id(301));
}

#[cfg(feature = "voice")]
#[tokio::test]
async fn apply_voice_updates_ignores_non_voice_events_and_runtime_connect_requires_full_state() {
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );

    context
        .connect_voice(VoiceConnectionConfig::new(test_id(401), test_id(402)))
        .await;
    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "MESSAGE_CREATE",
            EventKind::MessageCreate(Arc::new(Message {
                id: test_id(403),
                channel_id: test_id(402),
                content: "noop".to_string(),
                ..Message::fixture()
            })),
        ),
    )
    .await;

    assert!(context
        .voice()
        .read()
        .await
        .connection(test_id(401))
        .is_some());
    assert!(context
        .voice_runtime_config(test_id(401), test_id(404))
        .await
        .is_none());

    let error = context
        .connect_voice_runtime(test_id(401), test_id(404))
        .await
        .err()
        .expect("runtime connect should fail without endpoint/session/token");
    assert!(error
        .to_string()
        .contains("voice runtime requires endpoint, session_id, and token"));
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_wait_for_shutdown_times_out() {
    let supervisor = ShardSupervisor {
        manager: Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(1)))),
        tasks: vec![(
            0,
            tokio::spawn(async move {
                sleep(Duration::from_millis(50)).await;
                Ok(())
            }) as JoinHandle<Result<(), crate::error::DiscordError>>,
        )],
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    let error = supervisor
        .wait_for_shutdown(Duration::from_millis(1))
        .await
        .expect_err("shutdown wait should time out for a hanging shard");

    assert!(error
        .to_string()
        .contains("timed out waiting for shard 0 shutdown"));
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_wait_propagates_task_and_join_errors() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(1))));
    let task_error_supervisor = ShardSupervisor {
        manager: Arc::clone(&manager),
        tasks: vec![(
            0,
            tokio::spawn(async {
                Err::<(), crate::error::DiscordError>(crate::error::DiscordError::model(
                    "worker failed",
                ))
            }),
        )],
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    let task_error = task_error_supervisor
        .wait()
        .await
        .expect_err("task error should propagate");
    assert!(task_error.to_string().contains("worker failed"));

    let join_error_supervisor = ShardSupervisor {
        manager,
        tasks: vec![(0, tokio::spawn(async move { panic!("boom") }))],
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    let join_error = join_error_supervisor
        .wait()
        .await
        .expect_err("join error should propagate");
    assert!(join_error.to_string().contains("shard task failed"));
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_shutdown_and_wait_broadcasts_shutdown() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(1))));
    let runtime = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(0)
        .unwrap();
    let supervisor = ShardSupervisor {
        manager,
        tasks: Vec::new(),
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    supervisor.shutdown_and_wait().await.unwrap();

    assert_eq!(
        runtime
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::Shutdown
    );
}

#[cfg(feature = "sharding")]
#[test]
fn auto_shard_plan_uses_gateway_bot_recommendations() {
    let plan = auto_shard_plan(&GatewayBot {
        url: "wss://gateway.discord.gg".to_string(),
        shards: 8,
        session_start_limit: SessionStartLimit {
            total: 1000,
            remaining: 5,
            reset_after: 15_000,
            max_concurrency: 4,
        },
    });

    assert_eq!(plan.total_shards, 8);
    assert_eq!(plan.boot_window_size, 4);
}

#[cfg(feature = "sharding")]
#[test]
fn auto_shard_plan_never_uses_zero_shards_or_buckets() {
    let plan = auto_shard_plan(&GatewayBot {
        url: "wss://gateway.discord.gg".to_string(),
        shards: 0,
        session_start_limit: SessionStartLimit {
            total: 1000,
            remaining: 0,
            reset_after: 1_500,
            max_concurrency: 0,
        },
    });

    assert_eq!(plan.total_shards, 1);
    assert_eq!(plan.boot_window_size, 1);
}

#[cfg(feature = "sharding")]
#[test]
fn shard_supervisor_callback_publishes_runtime_events() {
    let mut manager = ShardingManager::new(ShardConfig::new(1));
    let runtime = manager.prepare_runtime(0).unwrap();
    let callback = super::shard_supervisor_callback(runtime.publisher());

    callback(crate::sharding::ShardSupervisorEvent::StateChanged {
        shard_id: 0,
        state: crate::sharding::ShardRuntimeState::Running,
    });

    assert_eq!(runtime.state(), crate::sharding::ShardRuntimeState::Running);
    assert_eq!(
        manager.statuses()[0].state,
        crate::sharding::ShardRuntimeState::Running
    );
    assert_eq!(
        manager.drain_events().unwrap(),
        vec![crate::sharding::ShardSupervisorEvent::StateChanged {
            shard_id: 0,
            state: crate::sharding::ShardRuntimeState::Running,
        }]
    );
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn forward_shard_commands_translates_ipc_messages() {
    let (command_tx, command_rx) = std::sync::mpsc::channel();
    let (gateway_tx, mut gateway_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);

    super::forward_shard_commands(command_rx, gateway_tx);

    command_tx
        .send(crate::sharding::ShardIpcMessage::UpdatePresence(
            "idle".to_string(),
        ))
        .unwrap();
    command_tx
        .send(crate::sharding::ShardIpcMessage::SendPayload(
            json!({ "op": 4 }),
        ))
        .unwrap();
    command_tx
        .send(crate::sharding::ShardIpcMessage::Reconnect)
        .unwrap();
    command_tx
        .send(crate::sharding::ShardIpcMessage::Shutdown)
        .unwrap();
    drop(command_tx);

    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::UpdatePresence(status)) if status == "idle"
    ));
    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::SendPayload(payload)) if payload == json!({ "op": 4 })
    ));
    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::Reconnect)
    ));
    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::Shutdown)
    ));
    assert!(gateway_rx.recv().await.is_none());
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn forward_shard_commands_exits_when_gateway_channel_is_closed() {
    let (command_tx, command_rx) = std::sync::mpsc::channel();
    let (gateway_tx, gateway_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);
    drop(gateway_rx);

    super::forward_shard_commands(command_rx, gateway_tx);
    command_tx
        .send(crate::sharding::ShardIpcMessage::Reconnect)
        .unwrap();
    drop(command_tx);

    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn start_gateway_shard_exits_cleanly_when_boot_gate_closes_early() {
    struct NoopHandler;

    impl super::EventHandler for NoopHandler {}

    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(1))));
    let supervisor_channels = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(0)
        .unwrap();
    let runtime = super::SharedRuntime::new(
        "token",
        None,
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let (boot_tx, boot_rx) = watch::channel(false);
    drop(boot_tx);

    super::start_gateway_shard(
        super::ShardLaunch {
            token: "token".to_string(),
            intents: 0,
            handler: Arc::new(NoopHandler),
            runtime,
            gateway_config: crate::ws::GatewayConnectionConfig::default(),
            shard: (0, 1),
            presence: None,
            dispatch: super::DispatchConfig::default(),
            session: None,
        },
        super::ShardStartControl {
            supervisor_channels: Some(supervisor_channels),
            boot_gate: Some(boot_rx),
            failure: None,
        },
    )
    .await
    .unwrap();

    let guard = manager.lock().expect("manager mutex poisoned");
    assert_eq!(
        guard.statuses()[0].state,
        crate::sharding::ShardRuntimeState::Stopped
    );
    // The ended shard's last events are still delivered...
    assert_eq!(
        guard.drain_events().unwrap(),
        vec![
            crate::sharding::ShardSupervisorEvent::StateChanged {
                shard_id: 0,
                state: crate::sharding::ShardRuntimeState::Queued,
            },
            crate::sharding::ShardSupervisorEvent::StateChanged {
                shard_id: 0,
                state: crate::sharding::ShardRuntimeState::Stopped,
            },
        ]
    );
    // ...and once nothing is left and every shard has ended, draining says so.
    assert!(guard
        .drain_events()
        .expect_err("the only shard has ended and nothing is left")
        .to_string()
        .contains("every shard's event channel disconnected"));
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_manager_send_drain_and_wait_success_paths_work() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(1))));
    let runtime = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(0)
        .unwrap();
    let supervisor = ShardSupervisor {
        manager: Arc::clone(&manager),
        tasks: vec![(
            0,
            tokio::spawn(async { Ok::<(), crate::error::DiscordError>(()) }),
        )],
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    assert!(Arc::ptr_eq(&supervisor.manager(), &manager));
    assert!(supervisor.drain_events().unwrap().is_empty());
    supervisor
        .send(0, crate::sharding::ShardIpcMessage::Reconnect)
        .unwrap();
    assert_eq!(
        runtime
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::Reconnect
    );
    supervisor.wait().await.unwrap();
}

#[cfg(feature = "sharding")]
#[test]
fn shard_supervisor_helper_methods_forward_commands_to_runtime_handles() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(2))));
    let shard_zero = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(0)
        .unwrap();
    let shard_one = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(1)
        .unwrap();
    let supervisor = ShardSupervisor {
        manager: Arc::clone(&manager),
        tasks: Vec::new(),
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    supervisor.update_presence(1, "dnd").unwrap();
    supervisor.reconnect(1).unwrap();
    supervisor
        .join_voice(0, test_id(10), test_id(20), false, true)
        .unwrap();
    supervisor.leave_voice(0, test_id(10), true, false).unwrap();
    supervisor
        .broadcast(crate::sharding::ShardIpcMessage::Shutdown)
        .unwrap();

    assert_eq!(supervisor.statuses().len(), 2);

    assert_eq!(
        shard_one
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::UpdatePresence("dnd".to_string())
    );
    assert_eq!(
        shard_one
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::Reconnect
    );
    assert_eq!(
        shard_zero
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::SendPayload(json!({
            "op": 4,
            "d": {
                "guild_id": "10",
                "channel_id": "20",
                "self_mute": false,
                "self_deaf": true
            }
        }))
    );
    assert_eq!(
        shard_zero
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::SendPayload(json!({
            "op": 4,
            "d": {
                "guild_id": "10",
                "channel_id": Value::Null,
                "self_mute": true,
                "self_deaf": false
            }
        }))
    );
    assert_eq!(
        shard_zero
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::Shutdown
    );
    assert_eq!(
        shard_one
            .command_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap(),
        crate::sharding::ShardIpcMessage::Shutdown
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_populates_entities_from_guild_create() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(9000);

    let guild: crate::model::Guild = serde_json::from_value(json!({
        "id": "9000",
        "name": "populated",
        "roles": [{ "id": "9001", "name": "role" }],
        "channels": [{ "id": "9002", "type": 0, "name": "general" }],
        "threads": [{ "id": "9003", "type": 11, "name": "thread" }],
        "members": [{
            "user": { "id": "9004", "username": "member" },
            "roles": []
        }],
        "voice_states": [{ "user_id": "9004", "channel_id": "9002" }],
        "presences": [{ "user": { "id": "9004", "username": "member" }, "status": "online" }]
    }))
    .expect("guild create payload should deserialize");

    super::apply_cache_updates(
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_CREATE",
            EventKind::GuildCreate(crate::model::GuildCreatePayload::from(
                crate::model::GuildCreate::from(guild),
            )),
        ),
    )
    .await;

    let cached_guild = cache.guild(guild_id).await.expect("guild cached");
    assert!(
        cached_guild.channels.is_empty(),
        "cached guild should be stripped of bulk collections"
    );
    let channel = cache
        .channel(test_id(9002))
        .await
        .expect("channel cached from GUILD_CREATE");
    assert_eq!(channel.guild_id, Some(guild_id));
    assert!(cache.channel(test_id(9003)).await.is_some());
    assert!(cache.member(guild_id, test_id(9004)).await.is_some());
    assert!(cache.user(test_id(9004)).await.is_some());
    assert!(cache.voice_state(guild_id, test_id(9004)).await.is_some());
    assert!(cache.presence(guild_id, test_id(9004)).await.is_some());
    assert!(cache.role(guild_id, test_id(9001)).await.is_some());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn apply_cache_updates_caches_guild_members_chunk_and_threads() {
    let cache = crate::cache::CacheHandle::new();
    let guild_id = test_id(9100);

    let chunk = decode_event(
        "GUILD_MEMBERS_CHUNK",
        json!({
            "guild_id": "9100",
            "chunk_index": 0,
            "chunk_count": 1,
            "members": [{
                "user": { "id": "9101", "username": "chunked" },
                "roles": []
            }],
            "presences": [{ "user": { "id": "9101" }, "status": "idle" }]
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &chunk).await;

    assert!(cache.member(guild_id, test_id(9101)).await.is_some());
    assert!(cache.presence(guild_id, test_id(9101)).await.is_some());

    let thread_create = decode_event(
        "THREAD_CREATE",
        json!({ "id": "9102", "type": 11, "guild_id": "9100", "newly_created": true }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &thread_create).await;
    assert!(cache.channel(test_id(9102)).await.is_some());

    let thread_delete = decode_event(
        "THREAD_DELETE",
        json!({ "id": "9102", "type": 11, "guild_id": "9100" }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &thread_delete).await;
    assert!(cache.channel(test_id(9102)).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn component_interaction_stub_does_not_overwrite_cached_channel() {
    let cache = crate::cache::CacheHandle::new();
    let channel_id = test_id(9200);

    cache
        .upsert_channel(crate::model::Channel {
            id: channel_id,
            kind: ChannelType::GUILD_ANNOUNCEMENT,
            name: Some("announcements".to_string()),
            ..crate::model::Channel::fixture()
        })
        .await;

    let interaction = decode_event(
        "INTERACTION_CREATE",
        json!({
            "id": "9201",
            "application_id": "9202",
            "type": 3,
            "token": "tok",
            "channel_id": "9200",
            "data": { "custom_id": "btn", "component_type": 2 }
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &interaction).await;

    let channel = cache.channel(channel_id).await.expect("channel kept");
    assert_eq!(
        channel.kind,
        ChannelType::GUILD_ANNOUNCEMENT,
        "stub must not overwrite the cached type"
    );
    assert_eq!(channel.name.as_deref(), Some("announcements"));
}

#[cfg(feature = "cache")]
#[derive(Default)]
struct RecordingBackend {
    calls: std::sync::Mutex<Vec<String>>,
    /// Messages stored by `put_message`, served by `get_message`.
    messages: std::sync::Mutex<std::collections::HashMap<(ChannelId, MessageId), Message>>,
    /// When set, every `put_message` waits for a permit before recording,
    /// modelling a slow remote store.
    put_message_gate: Option<Arc<tokio::sync::Semaphore>>,
    /// When set, `get_message` fails like an unreachable store.
    fail_get_message: bool,
    /// When set, `put_message` fails.
    fail_put_message: bool,
    /// While set, `clear_shard_cache` fails.
    fail_clear_shard_cache: std::sync::atomic::AtomicBool,
    /// While set, `clear_shard_cache` panics.
    panic_on_clear: std::sync::atomic::AtomicBool,
    /// While set, `put_member` panics.
    panic_on_put_member: std::sync::atomic::AtomicBool,
    /// Epochs handed out by `clear_shard_cache`.
    epoch: std::sync::atomic::AtomicU64,
    /// Fence epoch of every applied write, in order.
    fences: std::sync::Mutex<Vec<u64>>,
    /// Id and produced epoch of the last applied clear.
    last_clear: std::sync::Mutex<Option<(crate::cache::CacheClearId, u64)>>,
}

#[cfg(feature = "cache")]
impl RecordingBackend {
    fn record(&self, call: String) {
        self.calls.lock().expect("recorder mutex").push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("recorder mutex").clone()
    }

    /// The epoch contract's compare-and-set clear, with test failure hooks.
    fn conditional_clear(
        &self,
        expected_epoch: u64,
        clear_id: crate::cache::CacheClearId,
    ) -> Result<crate::cache::CacheClear, crate::error::DiscordError> {
        if self
            .fail_clear_shard_cache
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(crate::error::DiscordError::model("clear refused"));
        }
        if self
            .panic_on_clear
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            panic!("backend clear failure under test");
        }
        let current = self.epoch.load(std::sync::atomic::Ordering::SeqCst);
        let mut last_clear = self.last_clear.lock().unwrap();
        if current != expected_epoch {
            return Ok(match *last_clear {
                Some((last_id, produced)) if last_id == clear_id => {
                    crate::cache::CacheClear::Applied(produced)
                }
                _ => crate::cache::CacheClear::Rejected(current),
            });
        }
        self.epoch
            .store(current + 1, std::sync::atomic::Ordering::SeqCst);
        *last_clear = Some((clear_id, current + 1));
        Ok(crate::cache::CacheClear::Applied(current + 1))
    }

    fn stored_message(&self, channel_id: &str, message_id: &str) -> Option<Message> {
        self.messages
            .lock()
            .expect("recorder mutex")
            .get(&(named_id(channel_id), named_id(message_id)))
            .cloned()
    }
}

#[cfg(feature = "cache")]
impl crate::cache::CacheBackend for RecordingBackend {
    async fn clear_cache(
        &self,
        expected_epoch: u64,
        clear_id: crate::cache::CacheClearId,
    ) -> Result<crate::cache::CacheClear, crate::error::DiscordError> {
        self.record("clear_cache".to_string());
        self.conditional_clear(expected_epoch, clear_id)
    }

    async fn clear_shard_cache(
        &self,
        expected_epoch: u64,
        clear_id: crate::cache::CacheClearId,
        shard_id: u32,
        shard_count: u32,
    ) -> Result<crate::cache::CacheClear, crate::error::DiscordError> {
        self.record(format!("clear_shard_cache:{shard_id}:{shard_count}"));
        self.conditional_clear(expected_epoch, clear_id)
    }

    async fn purge_expired_entries(&self) -> Result<(), crate::error::DiscordError> {
        self.record("purge_expired_entries".to_string());
        Ok(())
    }

    async fn put_member(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
        _member: Arc<Member>,
    ) -> Result<(), crate::error::DiscordError> {
        if self
            .panic_on_put_member
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            panic!("backend put failure under test");
        }
        self.fences.lock().unwrap().push(epoch);
        self.record(format!("put_member:{guild_id}:{user_id}"));
        Ok(())
    }

    async fn get_member(
        &self,
        _guild_id: GuildId,
        _user_id: UserId,
    ) -> Result<Option<Arc<Member>>, crate::error::DiscordError> {
        Ok(None)
    }

    async fn list_members(
        &self,
        _guild_id: GuildId,
    ) -> Result<Vec<Arc<Member>>, crate::error::DiscordError> {
        Ok(Vec::new())
    }

    async fn delete_member(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<(), crate::error::DiscordError> {
        self.fences.lock().unwrap().push(epoch);
        self.record(format!("delete_member:{guild_id}:{user_id}"));
        Ok(())
    }

    async fn put_message(
        &self,
        epoch: u64,
        message: Arc<Message>,
    ) -> Result<(), crate::error::DiscordError> {
        self.fences.lock().unwrap().push(epoch);
        if let Some(gate) = &self.put_message_gate {
            gate.acquire().await.expect("gate open").forget();
        }
        self.record(format!("put_message:{}:{}", message.channel_id, message.id));
        if self.fail_put_message {
            return Err(crate::error::DiscordError::model("put refused"));
        }
        self.messages
            .lock()
            .expect("recorder mutex")
            .insert((message.channel_id, message.id), message.as_ref().clone());
        Ok(())
    }

    async fn get_message(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<Option<Arc<Message>>, crate::error::DiscordError> {
        if self.fail_get_message {
            return Err(crate::error::DiscordError::model("backend unreachable"));
        }
        Ok(self
            .messages
            .lock()
            .expect("recorder mutex")
            .get(&(channel_id, message_id))
            .cloned()
            .map(Arc::new))
    }

    async fn list_messages(
        &self,
        _channel_id: ChannelId,
    ) -> Result<Vec<Arc<Message>>, crate::error::DiscordError> {
        Ok(Vec::new())
    }

    async fn delete_message(
        &self,
        epoch: u64,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<(), crate::error::DiscordError> {
        self.fences.lock().unwrap().push(epoch);
        self.record(format!("delete_message:{channel_id}:{message_id}"));
        self.messages
            .lock()
            .expect("recorder mutex")
            .remove(&(channel_id, message_id));
        Ok(())
    }

    async fn put_presence(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
        presence: Arc<crate::model::Presence>,
    ) -> Result<(), crate::error::DiscordError> {
        self.fences.lock().unwrap().push(epoch);
        self.record(format!(
            "put_presence:{guild_id}:{user_id}:{}",
            presence.status.as_deref().unwrap_or("none")
        ));
        Ok(())
    }

    async fn get_presence(
        &self,
        _guild_id: GuildId,
        _user_id: UserId,
    ) -> Result<Option<Arc<crate::model::Presence>>, crate::error::DiscordError> {
        Ok(None)
    }

    async fn list_presences(
        &self,
        _guild_id: GuildId,
    ) -> Result<Vec<Arc<crate::model::Presence>>, crate::error::DiscordError> {
        Ok(Vec::new())
    }

    async fn delete_presence(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<(), crate::error::DiscordError> {
        self.fences.lock().unwrap().push(epoch);
        self.record(format!("delete_presence:{guild_id}:{user_id}"));
        Ok(())
    }
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn cache_backend_receives_member_message_and_presence_writes() {
    let recorder = Arc::new(RecordingBackend::default());
    let backend: Arc<dyn super::ErasedCacheBackend> = recorder.clone();
    let cache = crate::cache::CacheHandle::new();

    let member_event = Event::from_kind(
        "GUILD_MEMBER_ADD",
        EventKind::MemberAdd(MemberEvent {
            guild_id: test_id(1),
            member: Arc::new(Member {
                user: Some(Arc::new(User {
                    id: test_id(2),
                    username: "wumpus".to_string(),
                    ..User::fixture()
                })),
                ..Member::default()
            }),
        }),
    );
    let message_event = Event::from_kind(
        "MESSAGE_CREATE",
        EventKind::MessageCreate(Arc::new(Message {
            id: test_id(11),
            channel_id: test_id(10),
            content: "hello".to_string(),
            ..Message::fixture()
        })),
    );
    let presence_event = Event::from_kind(
        "PRESENCE_UPDATE",
        EventKind::PresenceUpdate(presence_update_event(
            test_id(2),
            test_id(1),
            PresenceStatus::ONLINE,
            Vec::new(),
        )),
    );
    let message_delete_event = Event::from_kind(
        "MESSAGE_DELETE",
        EventKind::MessageDelete(MessageDeletePayload {
            id: test_id(11),
            channel_id: test_id(10),
            guild_id: None,
        }),
    );
    let member_remove_event = Event::from_kind(
        "GUILD_MEMBER_REMOVE",
        EventKind::MemberRemove(Box::new(MemberRemovePayload {
            guild_id: test_id(1),
            user: User {
                id: test_id(2),
                username: "wumpus".to_string(),
                ..User::fixture()
            },
        })),
    );

    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(backend, 16, Duration::from_secs(5));
    for event in [
        &member_event,
        &message_event,
        &presence_event,
        &message_delete_event,
        &member_remove_event,
    ] {
        super::apply_cache_updates(&cache, SINGLE_SHARD, event).await;
        super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, event).await;
    }

    // Events without member/message/presence writes are not forwarded.
    super::forward_cache_backend_updates(
        &forwarder,
        &cache,
        SINGLE_SHARD,
        &Event::from_kind(
            "GUILD_ROLE_CREATE",
            EventKind::RoleCreate(Box::new(RoleEvent {
                guild_id: test_id(1),
                role: std::sync::Arc::new(Role::fixture()),
            })),
        ),
    )
    .await;
    forwarder.flush().await;

    assert_eq!(
        recorder.calls(),
        vec![
            // No READY was forwarded, so the first write claims the store
            // with a full clear and takes its epoch.
            "clear_cache".to_string(),
            "put_member:1:2".to_string(),
            "put_message:10:11".to_string(),
            "put_presence:1:2:online".to_string(),
            "delete_message:10:11".to_string(),
            "delete_member:1:2".to_string(),
        ]
    );
    // Every write carried the epoch of that clear.
    assert_eq!(*recorder.fences.lock().unwrap(), vec![1, 1, 1, 1, 1]);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn cache_backend_receives_ready_clear_and_member_chunk_writes() {
    let recorder = Arc::new(RecordingBackend::default());
    let backend: Arc<dyn super::ErasedCacheBackend> = recorder.clone();

    let ready_event = Event::from_kind(
        "READY",
        EventKind::Ready(Box::new(ReadyPayload {
            user: User {
                id: test_id(2),
                username: "bot".to_string(),
                ..User::fixture()
            },
            session_id: "session".to_string(),
            application: None,
            resume_gateway_url: None,
        })),
    );
    let chunk_event = Event::from_kind(
        "GUILD_MEMBERS_CHUNK",
        EventKind::GuildMembersChunk(Box::new(crate::event::GuildMembersChunkPayload {
            guild_id: test_id(1),
            members: vec![
                std::sync::Arc::new(Member {
                    user: Some(Arc::new(User {
                        id: test_id(2),
                        username: "first".to_string(),
                        ..User::fixture()
                    })),
                    ..Member::default()
                }),
                std::sync::Arc::new(Member {
                    user: Some(Arc::new(User {
                        id: test_id(3),
                        username: "second".to_string(),
                        ..User::fixture()
                    })),
                    ..Member::default()
                }),
            ],
            chunk_index: 0,
            chunk_count: 1,
            not_found: Vec::new(),
            presences: Some(vec![std::sync::Arc::new(crate::model::Presence {
                user_id: Some(test_id(2)),
                user: None,
                status: Some(PresenceStatus::IDLE),
                activities: None,
                client_status: None,
            })]),
            nonce: None,
            dropped_members: 0,
        })),
    );

    let cache = crate::cache::CacheHandle::new();
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(backend, 16, Duration::from_secs(5));
    for event in [&ready_event, &chunk_event] {
        super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, event).await;
    }
    // READY invalidates only the shard that received it.
    super::forward_cache_backend_updates(&forwarder, &cache, (1, 2), &ready_event).await;
    forwarder.flush().await;

    assert_eq!(
        recorder.calls(),
        vec![
            // The client's first clear claims the whole store.
            "clear_cache".to_string(),
            "put_member:1:2".to_string(),
            "put_member:1:3".to_string(),
            "put_presence:1:2:idle".to_string(),
            "clear_shard_cache:1:2".to_string(),
        ]
    );
}

#[cfg(feature = "cache")]
#[test]
fn client_builder_stores_cache_backend() {
    let backend = Arc::new(RecordingBackend::default());
    let builder =
        super::Client::builder("token", Intents::from_bits(0)).cache_backend(Arc::clone(&backend));
    assert!(builder.cache_backend.is_some());
}

#[test]
fn client_builder_stores_default_allowed_mentions() {
    let mentions = crate::model::AllowedMentions {
        replied_user: Some(false),
        ..crate::model::AllowedMentions::default()
    };
    let builder = super::Client::builder("token", Intents::from_bits(0))
        .default_allowed_mentions(mentions.clone());
    assert_eq!(builder.default_allowed_mentions, Some(mentions));
}

#[tokio::test]
async fn shared_runtime_propagates_default_allowed_mentions_to_context_and_rest() {
    let mentions = crate::model::AllowedMentions {
        users: vec![test_id(7)],
        replied_user: Some(false),
        ..crate::model::AllowedMentions::default()
    };
    let runtime = super::SharedRuntime::new(
        "token",
        Some(test_id(1)),
        super::TypeMap::new(),
        CacheConfig::default(),
        Some(mentions.clone()),
    );
    let context = runtime.context((0, 1));
    assert_eq!(context.default_allowed_mentions(), Some(&mentions));
    assert_eq!(context.http.default_allowed_mentions(), Some(&mentions));

    let bare_runtime = super::SharedRuntime::new(
        "token",
        Some(test_id(1)),
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let bare_context = bare_runtime.context((0, 1));
    assert!(bare_context.default_allowed_mentions().is_none());
    assert!(bare_context.http.default_allowed_mentions().is_none());
}

#[test]
fn client_builder_gateway_capabilities_reach_the_connection_config() {
    let builder = super::Client::builder("token", Intents::from_bits(0))
        .gateway_capabilities(crate::bitfield::gateway_capabilities::CHANNEL_OBFUSCATION);
    assert_eq!(builder.gateway_config.capability_bits(), 1 << 15);
}

// ---------------------------------------------------------------------------
// Phase 2: event pipeline liveness, bounds, and cache correctness.
// ---------------------------------------------------------------------------

/// A context for shard `shard` with no messengers registered yet.
fn pipeline_test_context(shard: (u32, u32)) -> super::Context {
    let mut context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", Some(test_id(1)))),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    context.shard_id = shard.0;
    context.shard_count = shard.1;
    context
}

/// Registers a messenger for `shard_id` and returns the receiving end of its
/// gateway command queue.
fn attach_test_messenger(
    context: &super::Context,
    shard_id: u32,
) -> mpsc::Receiver<GatewayCommand> {
    let (command_tx, command_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);
    super::write_gateway_commands(&context.gateway_commands).insert(
        shard_id,
        ShardMessenger {
            shard_id,
            command_tx,
        },
    );
    command_rx
}

fn message_create_dispatch(id: &str, content: &str) -> super::GatewayDispatch {
    super::GatewayDispatch::new(
        "MESSAGE_CREATE".to_string(),
        json!({
            "id": id,
            "channel_id": "500",
            "content": content,
            "mentions": [],
            "attachments": []
        }),
    )
}

fn members_chunk_dispatch(
    guild_id: &str,
    nonce: &str,
    chunk_index: u64,
    chunk_count: u64,
    user_id: &str,
) -> super::GatewayDispatch {
    super::GatewayDispatch::new(
        "GUILD_MEMBERS_CHUNK".to_string(),
        json!({
            "guild_id": guild_id,
            "members": [{ "user": { "id": user_id, "username": format!("user-{user_id}") } }],
            "chunk_index": chunk_index,
            "chunk_count": chunk_count,
            "nonce": nonce
        }),
    )
}

/// Waits (bounded) until the internal processor cached message `id` from
/// [`message_create_dispatch`].
#[cfg(feature = "cache")]
async fn wait_for_cached_message(cache: &crate::cache::CacheHandle, id: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if cache.message(test_id(500), named_id(id)).await.is_some() {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("message {id} never reached the cache"));
}

#[cfg(feature = "cache")]
fn ready_dispatch_event() -> Event {
    Event::from_kind(
        "READY",
        EventKind::Ready(Box::new(ReadyPayload {
            user: User {
                id: test_id(2),
                username: "bot".to_string(),
                ..User::fixture()
            },
            session_id: "session".to_string(),
            application: None,
            resume_gateway_url: None,
        })),
    )
}

// Observes that internal processing ran ahead by reading the cache; without
// the cache every read is empty and the test cannot tell.
#[cfg(feature = "cache")]
#[tokio::test]
async fn serial_handler_can_await_fetch_members_without_stalling_its_shard() {
    struct FetchingHandler {
        results: mpsc::UnboundedSender<Result<Vec<String>, String>>,
    }

    impl super::EventHandler for FetchingHandler {
        async fn message_create(&self, ctx: super::Context, _message: Arc<Message>) {
            let result = ctx
                .fetch_members_with_timeout(test_id(42), None, None, Duration::from_secs(5))
                .await
                .map(|members| {
                    members
                        .into_iter()
                        .filter_map(|member| member.user.as_ref().map(|user| user.id.to_string()))
                        .collect()
                })
                .map_err(|error| error.to_string());
            let _ = self.results.send(result);
        }
    }

    let context = pipeline_test_context((0, 1));
    let mut commands = attach_test_messenger(&context, 0);
    let (results_tx, mut results_rx) = mpsc::unbounded_channel();
    let dispatch = super::DispatchConfig::default();
    assert_eq!(dispatch.mode, super::EventDispatchMode::Serial);
    let pipeline = super::spawn_event_pipeline(
        Arc::new(FetchingHandler {
            results: results_tx,
        }),
        context.clone(),
        #[cfg(feature = "cache")]
        None,
        dispatch,
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "fetch"));

    let nonce = match tokio::time::timeout(Duration::from_secs(5), commands.recv()).await {
        Ok(Some(GatewayCommand::RequestGuildMembers(request))) => {
            request.nonce.expect("fetch_members sets a nonce")
        }
        other => panic!("expected a member request, got {other:?}"),
    };
    // The handler is still awaiting fetch_members. Before the fix these
    // chunks queued behind it, so the fetch could only time out.
    ingress.push(members_chunk_dispatch("42", &nonce, 0, 2, "7"));
    ingress.push(members_chunk_dispatch("42", &nonce, 1, 2, "8"));

    let result = tokio::time::timeout(Duration::from_secs(10), results_rx.recv())
        .await
        .expect("handler finished")
        .expect("handler reported a result");
    assert_eq!(result, Ok(vec!["7".to_string(), "8".to_string()]));
    assert!(context
        .cache
        .member(test_id(42), test_id(8))
        .await
        .is_some());
    assert!(super::lock_member_chunk_waiters(&context.member_chunk_waiters).is_empty());

    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[cfg(feature = "collectors")]
#[tokio::test]
async fn serial_handler_can_await_a_collector_for_later_events() {
    struct CollectingHandler {
        subscribed: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
        collected: mpsc::UnboundedSender<Option<String>>,
    }

    impl super::EventHandler for CollectingHandler {
        async fn message_create(&self, ctx: super::Context, message: Arc<Message>) {
            if message.content != "first" {
                return;
            }
            let mut collector = ctx
                .collectors()
                .message_collector()
                .timeout(std::time::Duration::from_secs(5));
            if let Some(subscribed) = self.subscribed.lock().unwrap().take() {
                let _ = subscribed.send(());
            }
            let next = collector.next().await.map(|message| message.content);
            let _ = self.collected.send(next);
        }
    }

    let context = pipeline_test_context((0, 1));
    let (subscribed_tx, subscribed_rx) = tokio::sync::oneshot::channel();
    let (collected_tx, mut collected_rx) = mpsc::unbounded_channel();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(CollectingHandler {
            subscribed: std::sync::Mutex::new(Some(subscribed_tx)),
            collected: collected_tx,
        }),
        context,
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "first"));
    tokio::time::timeout(Duration::from_secs(5), subscribed_rx)
        .await
        .expect("handler subscribed")
        .unwrap();
    ingress.push(message_create_dispatch("2", "second"));

    let collected = tokio::time::timeout(Duration::from_secs(10), collected_rx.recv())
        .await
        .expect("handler finished")
        .expect("handler reported");
    assert_eq!(collected.as_deref(), Some("second"));

    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

/// Shared observations of the gated handlers below.
#[derive(Default)]
struct HandlerProbe {
    in_flight: std::sync::atomic::AtomicUsize,
    max_in_flight: std::sync::atomic::AtomicUsize,
    finished: std::sync::Mutex<Vec<String>>,
}

impl HandlerProbe {
    fn enter(&self) {
        let now = self
            .in_flight
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        self.max_in_flight
            .fetch_max(now, std::sync::atomic::Ordering::SeqCst);
    }

    fn exit(&self, content: String) {
        self.finished.lock().unwrap().push(content);
        self.in_flight
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn max_in_flight(&self) -> usize {
        self.max_in_flight.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn finished(&self) -> Vec<String> {
        self.finished.lock().unwrap().clone()
    }
}

/// Reports each started call, then blocks every call whose content is in
/// `gated` (or every call when `gated` is empty) on `gate`.
struct GatedHandler {
    probe: Arc<HandlerProbe>,
    started: mpsc::UnboundedSender<String>,
    gate: Arc<tokio::sync::Semaphore>,
    gated: Vec<&'static str>,
}

impl super::EventHandler for GatedHandler {
    async fn message_create(&self, _ctx: super::Context, message: Arc<Message>) {
        self.probe.enter();
        let _ = self.started.send(message.content.clone());
        if self.gated.is_empty() || self.gated.contains(&message.content.as_str()) {
            self.gate.acquire().await.expect("gate open").forget();
        }
        tokio::task::yield_now().await;
        self.probe.exit(message.content.clone());
    }
}

async fn next_started(started: &mut mpsc::UnboundedReceiver<String>) -> String {
    tokio::time::timeout(Duration::from_secs(5), started.recv())
        .await
        .expect("a handler call started")
        .expect("handler alive")
}

// Observes that internal processing ran ahead by reading the cache; without
// the cache every read is empty and the test cannot tell.
#[cfg(feature = "cache")]
#[tokio::test]
async fn serial_mode_runs_one_handler_at_a_time_while_internal_processing_runs_ahead() {
    let probe = Arc::new(HandlerProbe::default());
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let context = pipeline_test_context((0, 1));
    let pipeline = super::spawn_event_pipeline(
        Arc::new(GatedHandler {
            probe: Arc::clone(&probe),
            started: started_tx,
            gate: Arc::clone(&gate),
            gated: vec!["first"],
        }),
        context.clone(),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    for (id, content) in [("1", "first"), ("2", "second"), ("3", "third")] {
        ingress.push(message_create_dispatch(id, content));
    }

    assert_eq!(next_started(&mut started_rx).await, "first");
    // The first handler is blocked, yet later events reach the cache.
    wait_for_cached_message(&context.cache, "3").await;
    assert!(
        started_rx.try_recv().is_err(),
        "Serial mode must not start the next handler while one is running"
    );

    gate.add_permits(1);
    assert_eq!(next_started(&mut started_rx).await, "second");
    assert_eq!(next_started(&mut started_rx).await, "third");
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();

    assert_eq!(probe.finished(), vec!["first", "second", "third"]);
    assert_eq!(probe.max_in_flight(), 1);
}

#[tokio::test]
async fn concurrent_mode_caps_in_flight_handlers_per_shard() {
    let probe = Arc::new(HandlerProbe::default());
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(GatedHandler {
            probe: Arc::clone(&probe),
            started: started_tx,
            gate: Arc::clone(&gate),
            gated: Vec::new(),
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            mode: super::EventDispatchMode::Concurrent,
            max_concurrent_handlers: 2,
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    for id in 1..=5 {
        ingress.push(message_create_dispatch(&id.to_string(), &format!("m{id}")));
    }

    next_started(&mut started_rx).await;
    next_started(&mut started_rx).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(
        started_rx.try_recv().is_err(),
        "a third handler started while two were running"
    );

    gate.add_permits(5);
    for _ in 0..3 {
        next_started(&mut started_rx).await;
    }
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();

    assert_eq!(probe.finished().len(), 5);
    assert_eq!(probe.max_in_flight(), 2);
}

// Observes that internal processing ran ahead by reading the cache; without
// the cache every read is empty and the test cannot tell.
#[cfg(feature = "cache")]
#[tokio::test]
async fn full_handler_queue_drops_deliveries_but_keeps_internal_state_current() {
    let probe = Arc::new(HandlerProbe::default());
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let context = pipeline_test_context((0, 1));
    let pipeline = super::spawn_event_pipeline(
        Arc::new(GatedHandler {
            probe: Arc::clone(&probe),
            started: started_tx,
            gate: Arc::clone(&gate),
            gated: vec!["m1"],
        }),
        context.clone(),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            queue_capacity: 2,
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "m1"));
    assert_eq!(next_started(&mut started_rx).await, "m1");

    // m1 is running; m2 and m3 fill the handler queue; m4..m6 overflow it.
    // Each event is processed before the next is pushed, so only the
    // handler queue (not the equally small ingress queue) overflows.
    for id in 2..=6 {
        let id = id.to_string();
        ingress.push(message_create_dispatch(&id, &format!("m{id}")));
        wait_for_cached_message(&context.cache, &id).await;
    }
    assert_eq!(pipeline.handler_drops.dropped(), 3);

    gate.add_permits(1);
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
    assert_eq!(probe.finished(), vec!["m1", "m2", "m3"]);
}

#[tokio::test]
async fn ingress_overflow_raises_a_shard_fault_without_waiting() {
    let probe = Arc::new(HandlerProbe::default());
    let (started_tx, _started_rx) = mpsc::unbounded_channel();
    let context = pipeline_test_context((0, 1));
    let pipeline = super::spawn_event_pipeline(
        Arc::new(GatedHandler {
            probe: Arc::clone(&probe),
            started: started_tx,
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            gated: vec!["never"],
        }),
        context.clone(),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            queue_capacity: 4,
            ..super::DispatchConfig::default()
        },
    );
    let fault = pipeline.fault();
    let ingress = pipeline.ingress();
    // This current-thread test never yields here, so the processor cannot
    // drain: pushes past the capacity must return immediately (the gateway
    // read loop also handles heartbeats). The first lost dispatch is a gap
    // the gateway can no longer replay, so it faults the shard; everything
    // after it is dropped too, leaving a consistent prefix.
    for id in 1..=10 {
        ingress.push(message_create_dispatch(&id.to_string(), &format!("m{id}")));
    }
    assert!(fault.is_raised());
    assert!(
        fault.reason().is_some_and(
            |reason| reason.contains("overflowed") && reason.contains("MESSAGE_CREATE")
        ),
        "{:?}",
        fault.reason()
    );
    assert_eq!(
        ingress.dropped.load(std::sync::atomic::Ordering::Relaxed),
        6
    );

    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
    // The prefix before the gap was still processed and delivered.
    assert_eq!(probe.finished(), vec!["m1", "m2", "m3", "m4"]);
    assert!(context
        .cache
        .message(test_id(500), test_id(5))
        .await
        .is_none());
}

#[tokio::test]
async fn handler_panics_are_contained_and_later_events_still_run() {
    struct PanickingHandler {
        probe: Arc<HandlerProbe>,
    }

    impl super::EventHandler for PanickingHandler {
        async fn message_create(&self, _ctx: super::Context, message: Arc<Message>) {
            if message.content == "boom" {
                panic!("handler failure under test");
            }
            self.probe.enter();
            self.probe.exit(message.content.clone());
        }
    }

    let probe = Arc::new(HandlerProbe::default());
    let pipeline = super::spawn_event_pipeline(
        Arc::new(PanickingHandler {
            probe: Arc::clone(&probe),
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "boom"));
    ingress.push(message_create_dispatch("2", "after"));
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
    assert_eq!(probe.finished(), vec!["after"]);
}

#[tokio::test]
async fn pipeline_shutdown_aborts_handlers_that_outlive_the_timeout() {
    struct DropFlag(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    struct StuckHandler {
        started: mpsc::UnboundedSender<()>,
        dropped: Arc<std::sync::atomic::AtomicBool>,
    }

    impl super::EventHandler for StuckHandler {
        async fn message_create(&self, _ctx: super::Context, _message: Arc<Message>) {
            let _flag = DropFlag(Arc::clone(&self.dropped));
            let _ = self.started.send(());
            std::future::pending::<()>().await;
        }
    }

    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(StuckHandler {
            started: started_tx,
            dropped: Arc::clone(&dropped),
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "stuck"));
    tokio::time::timeout(Duration::from_secs(5), started_rx.recv())
        .await
        .expect("handler started");
    drop(ingress);

    tokio::time::timeout(
        Duration::from_secs(5),
        pipeline.shutdown(Duration::from_millis(20)),
    )
    .await
    .expect("shutdown returns once the timeout expires")
    .unwrap();
    // Shutdown aborts and joins handler tasks before returning.
    assert!(
        dropped.load(std::sync::atomic::Ordering::SeqCst),
        "the stuck handler was aborted and joined, not detached"
    );
}

#[tokio::test]
async fn fetch_members_unregisters_its_waiter_on_timeout_cancellation_and_send_failure() {
    let context = pipeline_test_context((0, 1));
    let mut commands = attach_test_messenger(&context, 0);
    let waiter_count = || super::lock_member_chunk_waiters(&context.member_chunk_waiters).len();

    let error = context
        .fetch_members_with_timeout(test_id(42), None, None, Duration::from_millis(10))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("timed out"), "{error}");
    assert_eq!(waiter_count(), 0);
    assert!(matches!(
        commands.recv().await,
        Some(GatewayCommand::RequestGuildMembers(_))
    ));

    let pending = tokio::spawn({
        let context = context.clone();
        async move { context.fetch_members(test_id(42), None, None).await }
    });
    assert!(matches!(
        commands.recv().await,
        Some(GatewayCommand::RequestGuildMembers(_))
    ));
    assert_eq!(waiter_count(), 1);
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    assert_eq!(
        waiter_count(),
        0,
        "a cancelled fetch must not leak its waiter"
    );

    drop(commands);
    let error = context
        .fetch_members(test_id(42), None, None)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("failed to send gateway command"),
        "{error}"
    );
    assert_eq!(waiter_count(), 0);
}

#[tokio::test]
async fn stopping_a_shard_fails_its_pending_fetch_members_immediately() {
    let runtime = super::SharedRuntime::new(
        "token",
        Some(test_id(1)),
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let context = runtime.context((0, 1));
    let mut commands = attach_test_messenger(&context, 0);
    let registration = super::ShardRegistration {
        shard_id: 0,
        gateway_commands: Arc::clone(&runtime.gateway_commands),
        member_chunk_waiters: Arc::clone(&runtime.member_chunk_waiters),
    };
    let pending = tokio::spawn(async move { context.fetch_members(test_id(42), None, None).await });
    assert!(matches!(
        commands.recv().await,
        Some(GatewayCommand::RequestGuildMembers(_))
    ));

    drop(registration);
    let error = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .expect("fetch fails promptly instead of waiting out 60 seconds")
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("shard stopped"), "{error}");
    assert!(super::read_gateway_commands(&runtime.gateway_commands).is_empty());
}

#[tokio::test]
async fn guild_scoped_commands_go_to_the_shard_that_owns_the_guild() {
    let context = pipeline_test_context((0, 2));
    let mut shard0 = attach_test_messenger(&context, 0);
    let mut shard1 = attach_test_messenger(&context, 1);
    let shard1_guild = test_id(1_u64 << 22);

    context
        .request_guild_members(crate::model::RequestGuildMembers {
            guild_id: shard1_guild,
            query: Some(String::new()),
            limit: Some(0),
            presences: None,
            user_ids: None,
            nonce: None,
        })
        .await
        .unwrap();
    context
        .join_voice(shard1_guild, test_id(9), false, false)
        .await
        .unwrap();
    assert!(matches!(
        shard1.try_recv(),
        Ok(GatewayCommand::RequestGuildMembers(request)) if request.guild_id == shard1_guild
    ));
    assert!(matches!(
        shard1.try_recv(),
        Ok(GatewayCommand::SendPayload(payload)) if payload["op"] == json!(4)
    ));
    assert!(shard0.try_recv().is_err());

    let pending = tokio::spawn({
        let context = context.clone();
        let guild_id = shard1_guild;
        async move {
            context
                .fetch_members_with_timeout(guild_id, None, None, Duration::from_millis(50))
                .await
        }
    });
    match shard1.recv().await {
        Some(GatewayCommand::RequestGuildMembers(request)) => {
            assert!(request.nonce.unwrap().starts_with("drs1-"));
        }
        other => panic!("expected a member request on shard 1, got {other:?}"),
    }
    assert!(pending.await.unwrap().is_err());

    // When the owning shard runs elsewhere, the context's own shard is used.
    super::write_gateway_commands(&context.gateway_commands).remove(&1);
    context
        .update_voice_state(shard1_guild, None, false, false)
        .await
        .unwrap();
    assert!(matches!(
        shard0.try_recv(),
        Ok(GatewayCommand::SendPayload(_))
    ));
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn ready_on_one_shard_keeps_the_guilds_of_other_shards() {
    let cache = crate::cache::CacheHandle::new();
    // (guild_id >> 22) % 2 selects the shard.
    let shard0_guild = (2_u64 << 22).to_string();
    let shard1_guild = (1_u64 << 22).to_string();
    for (guild_id, channel_id, user_id, shard) in [
        (&shard0_guild, "10", "11", (0, 2)),
        (&shard1_guild, "20", "21", (1, 2)),
    ] {
        let guild: crate::model::Guild = serde_json::from_value(json!({
            "id": guild_id,
            "name": "guild",
            "channels": [{ "id": channel_id, "type": 0 }],
            "members": [{ "user": { "id": user_id, "username": "member" }, "roles": [] }]
        }))
        .unwrap();
        super::apply_cache_updates(
            &cache,
            shard,
            &Event::from_kind(
                "GUILD_CREATE",
                EventKind::GuildCreate(crate::model::GuildCreatePayload::from(
                    crate::model::GuildCreate::from(guild),
                )),
            ),
        )
        .await;
    }

    // Shard 1 starts a new session; shard 0's guild must survive.
    super::apply_cache_updates(&cache, (1, 2), &ready_dispatch_event()).await;
    assert!(cache.guild(named_id(&shard0_guild)).await.is_some());
    assert!(cache.channel(test_id(10)).await.is_some());
    assert!(cache
        .member(named_id(&shard0_guild), test_id(11))
        .await
        .is_some());
    assert!(cache.guild(named_id(&shard1_guild)).await.is_none());
    assert!(cache.channel(test_id(20)).await.is_none());
    assert!(cache
        .member(named_id(&shard1_guild), test_id(21))
        .await
        .is_none());
    assert!(
        cache.user(test_id(21)).await.is_some(),
        "users are shared by every shard"
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn cache_backend_writes_keep_gateway_order_when_a_put_is_slow() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let recorder = Arc::new(RecordingBackend {
        put_message_gate: Some(Arc::clone(&gate)),
        ..RecordingBackend::default()
    });
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    let cache = crate::cache::CacheHandle::new();
    let create = decode_event(
        "MESSAGE_CREATE",
        json!({ "id": "11", "channel_id": "10", "content": "hello" }),
    )
    .unwrap();
    let delete = decode_event("MESSAGE_DELETE", json!({ "id": "11", "channel_id": "10" })).unwrap();

    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &create).await;
    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &delete).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    // With a task per write, the delete ran here and the stalled put later
    // resurrected the message.
    assert_eq!(
        recorder.calls(),
        vec!["clear_cache".to_string()],
        "the delete overtook the stalled put"
    );

    gate.add_permits(1);
    forwarder.flush().await;
    assert_eq!(
        recorder.calls(),
        vec![
            "clear_cache".to_string(),
            "put_message:10:11".to_string(),
            "delete_message:10:11".to_string()
        ]
    );
    assert!(recorder.stored_message("10", "11").is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn full_cache_backend_queue_schedules_an_ordered_shard_resync() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let recorder = Arc::new(RecordingBackend {
        put_message_gate: Some(Arc::clone(&gate)),
        ..RecordingBackend::default()
    });
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 1, Duration::from_secs(5));
    let health = forwarder.health_handle();
    let message = |id: &str| {
        super::BackendWrite::PutMessage(Arc::new(Message {
            id: named_id(id),
            channel_id: test_id(10),
            ..Message::fixture()
        }))
    };
    // Current-thread test without yields: the worker cannot drain between
    // these calls, so only the first write fits. The dropped delete must not
    // be lost: it turns into a resync of shard 1/2 queued behind the put.
    forwarder.forward((1, 2), message("1"));
    forwarder.forward(
        (1, 2),
        super::BackendWrite::DeleteMessages {
            channel_id: test_id(10),
            message_ids: vec![test_id(1)],
        },
    );
    forwarder.forward((0, 2), message("3"));
    // Shard 1/2 is waiting for its resync: its new writes are quarantined
    // instead of moving the recovery barrier.
    forwarder.forward((1, 2), message("4"));
    let unhealthy = health.health();
    assert!(!unhealthy.healthy);
    assert_eq!(unhealthy.dropped_writes, 2);
    assert_eq!(unhealthy.quarantined_writes, 1);
    assert_eq!(unhealthy.pending_resync_shards, vec![(0, 2), (1, 2)]);

    gate.add_permits(1);
    forwarder.flush().await;
    // Put 1 was admitted before shard 1/2's recovery started: it is
    // discarded instead of being applied (the clear supersedes it, and its
    // delete was lost). Both shards are then cleared; the first clear claims
    // the store.
    assert_eq!(
        recorder.calls(),
        vec![
            "clear_cache".to_string(),
            "clear_shard_cache:1:2".to_string(),
        ]
    );
    let healed = health.health();
    assert!(healed.healthy);
    assert_eq!(healed.resyncs, 2);
    assert_eq!(healed.quarantined_writes, 2);
    assert!(healed.pending_resync_shards.is_empty());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn cache_backend_message_update_merges_instead_of_overwriting_with_a_partial() {
    let recorder = Arc::new(RecordingBackend::default());
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    // The in-memory cache never saw these messages: the backend's stored
    // copy is the merge base.
    let cache = crate::cache::CacheHandle::new();
    let full_message = json!({
        "id": "11",
        "channel_id": "10",
        "content": "before",
        "author": { "id": "5", "username": "author" },
        "embeds": [{ "title": "kept" }],
        "components": [{ "type": 1, "components": [{ "type": 2, "custom_id": "go", "style": 1 }] }]
    });
    let create = decode_event("MESSAGE_CREATE", full_message).unwrap();
    let partial_update = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "content": "after" }),
    )
    .unwrap();
    let unknown_update = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "99", "channel_id": "10", "content": "orphan" }),
    )
    .unwrap();
    for event in [&create, &partial_update, &unknown_update] {
        super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, event).await;
    }
    forwarder.flush().await;

    let stored = recorder.stored_message("10", "11").expect("message stored");
    assert_eq!(stored.content, "after");
    assert_eq!(stored.author.expect("author kept").username, "author");
    assert_eq!(stored.embeds[0].title.as_deref(), Some("kept"));
    assert_eq!(stored.components.expect("components kept").len(), 1);
    assert!(
        recorder.stored_message("10", "99").is_none(),
        "a partial update for an unknown message must not be stored as complete"
    );
    assert_eq!(
        recorder.calls(),
        vec![
            "clear_cache".to_string(),
            "put_message:10:11".to_string(),
            "put_message:10:11".to_string()
        ]
    );

    // Backend lacks the message but the in-memory cache has it: forward the
    // in-memory merged copy.
    let in_memory = decode_event(
        "MESSAGE_CREATE",
        json!({
            "id": "12",
            "channel_id": "10",
            "content": "memory",
            "author": { "id": "6", "username": "cached" }
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &in_memory).await;
    let memory_update = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "12", "channel_id": "10", "content": "memory-edited" }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &memory_update).await;
    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &memory_update).await;
    forwarder.flush().await;
    let stored = recorder
        .stored_message("10", "12")
        .expect("in-memory copy used");
    assert_eq!(stored.content, "memory-edited");
    assert_eq!(stored.author.expect("author kept").username, "cached");
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn the_event_cache_and_backend_share_one_message_and_member_allocation() {
    let store = crate::cache::CacheHandle::new();
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(Arc::new(store.clone()), 16, Duration::from_secs(5));
    let cache = crate::cache::CacheHandle::new();
    let create = decode_event(
        "MESSAGE_CREATE",
        json!({ "id": "11", "channel_id": "10", "guild_id": "9", "content": "shared" }),
    )
    .unwrap();
    let member_add = decode_event(
        "GUILD_MEMBER_ADD",
        json!({ "guild_id": "9", "user": { "id": "5", "username": "a" }, "roles": [] }),
    )
    .unwrap();
    for event in [&create, &member_add] {
        super::apply_cache_updates(&cache, SINGLE_SHARD, event).await;
        super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, event).await;
    }
    forwarder.flush().await;

    let EventKind::MessageCreate(message) = create.kind() else {
        panic!("unexpected {create:?}");
    };
    let cached = cache.message_arc(test_id(10), test_id(11)).await.unwrap();
    let mirrored = store.message_arc(test_id(10), test_id(11)).await.unwrap();
    assert!(Arc::ptr_eq(message, &cached));
    assert!(Arc::ptr_eq(message, &mirrored));

    let EventKind::MemberAdd(member) = member_add.kind() else {
        panic!("unexpected {member_add:?}");
    };
    let cached = cache.member_arc(test_id(9), test_id(5)).await.unwrap();
    let mirrored = store.member_arc(test_id(9), test_id(5)).await.unwrap();
    assert!(Arc::ptr_eq(&member.member, &cached));
    assert!(Arc::ptr_eq(&member.member, &mirrored));
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn message_updates_copy_shared_snapshots_and_merge_unique_ones_in_place() {
    let cache = crate::cache::CacheHandle::new();
    let create = decode_event(
        "MESSAGE_CREATE",
        json!({ "id": "11", "channel_id": "10", "content": "v1", "pinned": true }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &create).await;
    let old = cache.message_arc(test_id(10), test_id(11)).await.unwrap();

    // The event (and `old`) still hold the cached allocation: the update
    // goes into a new snapshot and the old one stays as it was.
    let edit = Event::from_kind(
        "MESSAGE_UPDATE",
        EventKind::MessageUpdate(content_update(test_id(11), test_id(10), "v2")),
    );
    super::apply_cache_updates(&cache, SINGLE_SHARD, &edit).await;
    let new = cache.message_arc(test_id(10), test_id(11)).await.unwrap();
    assert_eq!(old.content, "v1");
    assert_eq!(new.content, "v2");
    assert_eq!(new.pinned, Some(true), "omitted fields are kept");
    assert!(!Arc::ptr_eq(&old, &new));
    let EventKind::MessageCreate(message) = create.kind() else {
        panic!("unexpected {create:?}");
    };
    assert_eq!(message.content, "v1", "the earlier event is unchanged");

    // Once nobody else holds it, the next update merges in place.
    drop((old, create));
    let address = Arc::as_ptr(&new);
    drop(new);
    let again = Event::from_kind(
        "MESSAGE_UPDATE",
        EventKind::MessageUpdate(content_update(test_id(11), test_id(10), "v3")),
    );
    super::apply_cache_updates(&cache, SINGLE_SHARD, &again).await;
    let merged = cache.message_arc(test_id(10), test_id(11)).await.unwrap();
    assert_eq!(merged.content, "v3");
    assert_eq!(Arc::as_ptr(&merged), address);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn unavailable_guilds_drop_the_cached_guild_instead_of_replacing_it() {
    let cache = crate::cache::CacheHandle::new();
    let guild = json!({ "id": "10", "name": "guild", "roles": [{ "id": "11", "name": "r" }] });
    for (name, unavailable) in [
        ("GUILD_CREATE", json!({ "id": "10", "unavailable": true })),
        ("GUILD_DELETE", json!({ "id": "10", "unavailable": true })),
    ] {
        let create = decode_event("GUILD_CREATE", guild.clone()).unwrap();
        super::apply_cache_updates(&cache, SINGLE_SHARD, &create).await;
        assert_eq!(cache.guild(test_id(10)).await.unwrap().name, "guild");

        let event = decode_event(name, unavailable).unwrap();
        match event.kind() {
            EventKind::GuildCreate(crate::model::GuildCreatePayload::Unavailable(guild)) => {
                assert_eq!(guild.id, test_id(10));
            }
            EventKind::GuildDelete(data) => assert_eq!(data.unavailable, Some(true)),
            other => panic!("{name}: {other:?}"),
        }
        super::apply_cache_updates(&cache, SINGLE_SHARD, &event).await;
        assert!(cache.guild(test_id(10)).await.is_none(), "{name}");
        assert!(
            cache.role(test_id(10), test_id(11)).await.is_none(),
            "{name}"
        );
    }
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn upsert_guild_moves_roles_into_the_store_and_stickers_follow_guild_updates() {
    let cache = crate::cache::CacheHandle::new();
    let guild: crate::model::Guild = serde_json::from_value(json!({
        "id": "9", "name": "g",
        "roles": [{ "id": "11", "name": "a", "position": 1 }],
        "stickers": [{ "id": "50", "name": "s1", "type": 2, "format_type": 1 }]
    }))
    .unwrap();
    cache.upsert_guild(guild).await;
    assert_eq!(cache.role(test_id(9), test_id(11)).await.unwrap().name, "a");
    assert_eq!(cache.guild(test_id(9)).await.unwrap().roles.len(), 1);

    let mut update = crate::model::GuildUpdate::new(test_id(9));
    update.stickers = crate::model::Patch::Value(vec![serde_json::from_value(
        json!({ "id": "51", "name": "s2", "type": 2, "format_type": 1 }),
    )
    .unwrap()]);
    let merged = cache
        .apply_guild_update(&update)
        .await
        .expect("cached guild");
    assert_eq!(merged.name, "g", "omitted fields are kept");
    assert!(cache.sticker(test_id(9), test_id(51)).await.is_some());
    assert!(cache.sticker(test_id(9), test_id(50)).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn guild_updates_keep_create_only_fields_and_replace_lists() {
    let cache = crate::cache::CacheHandle::new();
    let create = decode_event(
        "GUILD_CREATE",
        json!({
            "id": "9", "name": "g", "description": "d", "member_count": 1000,
            "joined_at": "2026-01-01T00:00:00+00:00",
            "roles": [{ "id": "11", "name": "a" }, { "id": "12", "name": "b" }],
            "emojis": [{ "id": "40", "name": "e1" }]
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &create).await;
    let before = cache.guild(test_id(9)).await.unwrap();

    let update = decode_event(
        "GUILD_UPDATE",
        json!({
            "id": "9", "name": "renamed", "description": null,
            "roles": [{ "id": "12", "name": "b2" }],
            "emojis": [{ "id": "41", "name": "e2" }]
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &update).await;
    let guild = cache.guild(test_id(9)).await.unwrap();
    assert_eq!(guild.name, "renamed");
    assert_eq!(guild.description, None);
    assert_eq!(
        guild.member_count,
        Some(1000),
        "GUILD_CREATE-only fields stay"
    );
    assert!(guild.joined_at.is_some());
    assert_eq!(
        guild
            .roles
            .iter()
            .map(|role| role.name.as_str())
            .collect::<Vec<_>>(),
        ["b2"]
    );
    assert!(
        cache.role(test_id(9), test_id(11)).await.is_none(),
        "replaced"
    );
    assert!(cache.emoji(test_id(9), test_id(40)).await.is_none());
    assert!(cache.emoji(test_id(9), test_id(41)).await.is_some());
    assert_eq!(before.name, "g");

    // A guild the cache does not hold stays uncached, roles included.
    let stranger = decode_event(
        "GUILD_UPDATE",
        json!({ "id": "8", "name": "x", "roles": [{ "id": "13", "name": "r" }] }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &stranger).await;
    assert!(cache.guild(test_id(8)).await.is_none());
    assert!(cache.role(test_id(8), test_id(13)).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn member_updates_merge_copy_on_write_and_never_create_members() {
    let store = crate::cache::CacheHandle::new();
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(Arc::new(store.clone()), 16, Duration::from_secs(5));
    let cache = crate::cache::CacheHandle::new();
    let add = decode_event(
        "GUILD_MEMBER_ADD",
        json!({ "guild_id": "9", "user": { "id": "5", "username": "a" },
                "roles": ["1"], "nick": "nick", "deaf": true }),
    )
    .unwrap();
    for event in [&add] {
        super::apply_cache_updates(&cache, SINGLE_SHARD, event).await;
        super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, event).await;
    }
    let before = cache.member_arc(test_id(9), test_id(5)).await.unwrap();

    let update = decode_event(
        "GUILD_MEMBER_UPDATE",
        json!({ "guild_id": "9", "user": { "id": "5", "username": "b" }, "roles": ["2"] }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &update).await;
    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &update).await;
    forwarder.flush().await;
    for merged in [
        cache.member_arc(test_id(9), test_id(5)).await.unwrap(),
        store.member_arc(test_id(9), test_id(5)).await.unwrap(),
    ] {
        assert_eq!(merged.roles, [test_id(2)]);
        assert_eq!(
            merged.nick.as_deref(),
            Some("nick"),
            "omitted fields are kept"
        );
        assert_eq!(merged.deaf, Some(true));
        assert_eq!(merged.user.as_ref().unwrap().username, "b");
    }
    assert_eq!(
        before.roles,
        [test_id(1)],
        "the earlier snapshot is unchanged"
    );
    let EventKind::MemberUpdate(patch) = update.kind() else {
        panic!("unexpected {update:?}");
    };
    assert!(Arc::ptr_eq(
        &patch.user,
        &cache.user_arc(test_id(5)).await.unwrap()
    ));

    // An uncached member stays uncached in both stores; its user is complete
    // and is stored.
    let stranger = decode_event(
        "GUILD_MEMBER_UPDATE",
        json!({ "guild_id": "9", "user": { "id": "6", "username": "c" }, "roles": [] }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &stranger).await;
    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &stranger).await;
    forwarder.flush().await;
    assert!(cache.member(test_id(9), test_id(6)).await.is_none());
    assert!(store.member(test_id(9), test_id(6)).await.is_none());
    assert_eq!(cache.user(test_id(6)).await.unwrap().username, "c");
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn presence_updates_share_one_presence_and_patch_the_cached_user() {
    let store = crate::cache::CacheHandle::new();
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(Arc::new(store.clone()), 16, Duration::from_secs(5));
    let cache = crate::cache::CacheHandle::new();
    let member = decode_event(
        "GUILD_MEMBER_ADD",
        json!({ "guild_id": "9", "user": { "id": "5", "username": "a", "avatar": "x" }, "roles": [] }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &member).await;
    let before = cache.user_arc(test_id(5)).await.unwrap();

    // `{"id"}` alone patches nothing: the shared user is not copied.
    let quiet = decode_event(
        "PRESENCE_UPDATE",
        json!({ "user": { "id": "5" }, "guild_id": "9", "status": "online",
                "activities": [{ "name": "x", "type": 0 }] }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &quiet).await;
    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &quiet).await;
    forwarder.flush().await;
    assert!(Arc::ptr_eq(
        &before,
        &cache.user_arc(test_id(5)).await.unwrap()
    ));
    let EventKind::PresenceUpdate(event) = quiet.kind() else {
        panic!("unexpected {quiet:?}");
    };
    let cached = cache.presence_arc(test_id(9), test_id(5)).await.unwrap();
    let mirrored = store.presence_arc(test_id(9), test_id(5)).await.unwrap();
    assert!(Arc::ptr_eq(&event.presence, &cached));
    assert!(Arc::ptr_eq(&event.presence, &mirrored));
    assert_eq!(cached.activities.as_ref().map(Vec::capacity), Some(1));

    // A presence that carries user fields patches the cached user.
    let renamed = decode_event(
        "PRESENCE_UPDATE",
        json!({ "user": { "id": "5", "username": "b" }, "guild_id": "9", "status": "idle" }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &renamed).await;
    let after = cache.user_arc(test_id(5)).await.unwrap();
    assert_eq!(after.username, "b");
    assert_eq!(after.avatar.as_deref(), Some("x"));
    assert_eq!(before.username, "a", "the member keeps its snapshot");
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn member_chunks_share_members_users_and_presences_with_the_cache() {
    let cache = crate::cache::CacheHandle::new();
    let chunk = decode_event(
        "GUILD_MEMBERS_CHUNK",
        json!({
            "guild_id": "9", "chunk_index": 0, "chunk_count": 1,
            "members": [{ "user": { "id": "5", "username": "a" }, "roles": [] }],
            "presences": [{ "user": { "id": "5" }, "status": "online" }]
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &chunk).await;
    let EventKind::GuildMembersChunk(payload) = chunk.kind() else {
        panic!("unexpected {chunk:?}");
    };
    let presence = &payload.presences.as_ref().unwrap()[0];
    assert_eq!(
        presence.user_id,
        Some(test_id(5)),
        "normalized when decoded"
    );
    assert!(Arc::ptr_eq(
        &payload.members[0],
        &cache.member_arc(test_id(9), test_id(5)).await.unwrap()
    ));
    assert!(Arc::ptr_eq(
        payload.members[0].user.as_ref().unwrap(),
        &cache.user_arc(test_id(5)).await.unwrap()
    ));
    assert!(Arc::ptr_eq(
        presence,
        &cache.presence_arc(test_id(9), test_id(5)).await.unwrap()
    ));
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn channels_and_roles_are_shared_and_guild_roles_follow_role_events() {
    let cache = crate::cache::CacheHandle::new();
    let guild = decode_event(
        "GUILD_CREATE",
        json!({
            "id": "9", "name": "g",
            "roles": [
                { "id": "12", "name": "second", "position": 2 },
                { "id": "11", "name": "first", "position": 1 }
            ],
            "channels": [{ "id": "20", "type": 0, "name": "general" }]
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &guild).await;
    let EventKind::GuildCreate(crate::model::GuildCreatePayload::Available(created)) = guild.kind()
    else {
        panic!("unexpected {guild:?}");
    };
    let cached_channel = cache.channel_arc(test_id(20)).await.unwrap();
    assert!(Arc::ptr_eq(&created.channels[0], &cached_channel));
    assert_eq!(cached_channel.guild_id, Some(test_id(9)));

    // The cached guild's roles come from the role store, in position order,
    // and follow GUILD_ROLE_UPDATE (the guild itself keeps no copy).
    let names = |guild: crate::model::Guild| {
        guild
            .roles
            .into_iter()
            .map(|role| role.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(cache.guild(test_id(9)).await.unwrap()),
        ["first", "second"]
    );
    let renamed = decode_event(
        "GUILD_ROLE_UPDATE",
        json!({ "guild_id": "9", "role": { "id": "11", "name": "renamed", "position": 3 } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &renamed).await;
    assert_eq!(
        names(cache.guild(test_id(9)).await.unwrap()),
        ["second", "renamed"]
    );
    let guilds = cache.guilds().await;
    assert_eq!(
        names(guilds.into_iter().next().unwrap()),
        ["second", "renamed"]
    );

    let channel = decode_event(
        "CHANNEL_CREATE",
        json!({ "id": "21", "type": 0, "guild_id": "9", "name": "new" }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &channel).await;
    let EventKind::ChannelCreate(event_channel) = channel.kind() else {
        panic!("unexpected {channel:?}");
    };
    assert!(Arc::ptr_eq(
        event_channel,
        &cache.channel_arc(test_id(21)).await.unwrap()
    ));
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn author_patches_merge_into_the_message_author_after_user_eviction() {
    let store = crate::cache::CacheHandle::new();
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(Arc::new(store.clone()), 16, Duration::from_secs(5));
    // One cached user at a time: the second author evicts the first.
    let cache = crate::cache::CacheHandle::with_config(crate::cache::CacheConfig {
        max_users: Some(1),
        ..crate::cache::CacheConfig::default()
    });
    let apply = |event: Event| {
        let cache = cache.clone();
        let forwarder = &forwarder;
        async move {
            super::apply_cache_updates(&cache, SINGLE_SHARD, &event).await;
            super::forward_cache_backend_updates(forwarder, &cache, SINGLE_SHARD, &event).await;
            event
        }
    };
    let message = |id: &str, author: Value| {
        decode_event(
            "MESSAGE_CREATE",
            json!({ "id": id, "channel_id": "10", "guild_id": "9", "content": "c", "author": author }),
        )
        .unwrap()
    };
    let update = |author: Value| {
        decode_event(
            "MESSAGE_UPDATE",
            json!({ "id": "11", "channel_id": "10", "author": author }),
        )
        .unwrap()
    };
    let evict_5 = || message("12", json!({ "id": "6", "username": "other" }));

    apply(message(
        "11",
        json!({ "id": "5", "username": "a", "avatar": "x" }),
    ))
    .await;
    apply(evict_5()).await;
    assert!(cache.user(test_id(5)).await.is_none(), "evicted");
    let before = cache.message_arc(test_id(10), test_id(11)).await.unwrap();

    // A username-only edit keeps the avatar the message's author has, and
    // the complete partial stores the merged author again.
    apply(update(json!({ "id": "5", "username": "renamed" }))).await;
    forwarder.flush().await;
    for merged in [
        cache.message(test_id(10), test_id(11)).await.unwrap(),
        store.message(test_id(10), test_id(11)).await.unwrap(),
    ] {
        let author = merged.author.unwrap();
        assert_eq!(author.username, "renamed");
        assert_eq!(
            author.avatar.as_deref(),
            Some("x"),
            "memory and backend agree"
        );
    }
    let merged = cache.message_arc(test_id(10), test_id(11)).await.unwrap();
    assert!(Arc::ptr_eq(
        merged.author.as_ref().unwrap(),
        &cache.user_arc(test_id(5)).await.unwrap()
    ));
    assert_eq!(
        before.author.as_ref().unwrap().username,
        "a",
        "old snapshot unchanged"
    );

    // After another eviction an explicit `null` clears; a partial without a
    // username is not stored on its own.
    apply(evict_5()).await;
    apply(update(json!({ "id": "5", "avatar": null }))).await;
    forwarder.flush().await;
    for merged in [
        cache.message(test_id(10), test_id(11)).await.unwrap(),
        store.message(test_id(10), test_id(11)).await.unwrap(),
    ] {
        let author = merged.author.unwrap();
        assert_eq!(author.avatar, None);
        assert_eq!(author.username, "renamed");
    }
    assert!(cache.user(test_id(5)).await.is_none());
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn members_and_messages_share_their_user_with_the_user_store() {
    let cache = crate::cache::CacheHandle::new();
    let guild = decode_event(
        "GUILD_CREATE",
        json!({
            "id": "9", "name": "g",
            "members": [{ "user": { "id": "5", "username": "member" }, "roles": [] }]
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &guild).await;
    let EventKind::GuildCreate(crate::model::GuildCreatePayload::Available(created)) = guild.kind()
    else {
        panic!("unexpected {guild:?}");
    };
    let member_user = created.members[0].user.as_ref().unwrap();
    assert!(Arc::ptr_eq(
        member_user,
        &cache.user_arc(test_id(5)).await.unwrap()
    ));

    let message = decode_event(
        "MESSAGE_CREATE",
        json!({ "id": "11", "channel_id": "10", "guild_id": "9", "content": "hi",
                "author": { "id": "6", "username": "author", "avatar": "a1" } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &message).await;
    let EventKind::MessageCreate(created) = message.kind() else {
        panic!("unexpected {message:?}");
    };
    let author = created.author.as_ref().unwrap();
    assert!(Arc::ptr_eq(
        author,
        &cache.user_arc(test_id(6)).await.unwrap()
    ));

    // An author patch makes one new snapshot that the store and the merged
    // message share; the earlier event keeps the user as it was.
    let edit = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "author": { "id": "6", "username": "renamed" } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &edit).await;
    let stored = cache.user_arc(test_id(6)).await.unwrap();
    let merged = cache.message_arc(test_id(10), test_id(11)).await.unwrap();
    assert_eq!(stored.username, "renamed");
    assert_eq!(stored.avatar.as_deref(), Some("a1"));
    assert!(Arc::ptr_eq(merged.author.as_ref().unwrap(), &stored));
    assert_eq!(author.username, "author");
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn message_update_authors_patch_the_cached_user_instead_of_replacing_it() {
    let cache = crate::cache::CacheHandle::new();
    let create = decode_event(
        "MESSAGE_CREATE",
        json!({
            "id": "11",
            "channel_id": "10",
            "content": "v1",
            "author": { "id": "5", "username": "before", "avatar": "a1", "global_name": "Five" }
        }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &create).await;

    // Username only: the cached avatar and global name stay.
    let rename = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "author": { "id": "5", "username": "after" } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &rename).await;
    let user = cache.user(test_id(5)).await.expect("user cached");
    assert_eq!(user.username, "after");
    assert_eq!(user.avatar.as_deref(), Some("a1"));
    assert_eq!(user.global_name.as_deref(), Some("Five"));

    // `null` clears, and it does so for a message the cache never saw.
    let cleared = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "99", "channel_id": "10", "author": { "id": "5", "avatar": null } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &cleared).await;
    assert!(cache.message(test_id(10), test_id(99)).await.is_none());
    let user = cache.user(test_id(5)).await.expect("user cached");
    assert_eq!(user.avatar, None);
    assert_eq!(user.username, "after");
    assert_eq!(user.global_name.as_deref(), Some("Five"));

    // An uncached user is stored only from a complete author.
    let id_only = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "author": { "id": "6", "avatar": "a6" } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &id_only).await;
    assert!(cache.user(test_id(6)).await.is_none());
    let complete = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "author": { "id": "7", "username": "new" } }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, SINGLE_SHARD, &complete).await;
    let user = cache
        .user(test_id(7))
        .await
        .expect("complete author stored");
    assert_eq!(user.username, "new");
    assert_eq!(user.avatar, None);
}

/// A MESSAGE_UPDATE payload carrying every message field Discord can send.
fn full_message_update_payload() -> Value {
    let mut payload = json!({
        "id": "1",
        "channel_id": "2",
        "guild_id": "3",
        "author": { "id": "4", "username": "author" },
        "member": { "nick": "nick", "roles": ["6"] },
        "content": "full",
        "timestamp": "2026-10-10T00:00:00+00:00",
        "edited_timestamp": "2026-10-10T00:01:00+00:00",
        "mentions": [{ "id": "5", "username": "mentioned" }],
        "mention_roles": ["6"],
        "attachments": [{ "id": "7", "filename": "a.txt" }],
        "type": 19,
        "pinned": true,
        "tts": true,
        "flags": 4,
        "webhook_id": "8",
        "application_id": "9",
        "application": { "id": "9", "name": "app" },
        "embeds": [{ "title": "embed" }],
        "reactions": [{ "count": 2, "me": true }],
        "activity": { "type": 1, "party_id": "party" },
        "mention_everyone": true
    });
    // Split in two so the json! macro stays under the recursion limit.
    let rest = json!({
        "mention_channels": [{ "id": "10", "guild_id": "3", "type": 0, "name": "general" }],
        "sticker_items": [{ "id": "11", "name": "sticker", "format_type": 1 }],
        "stickers": [{ "id": "12", "name": "legacy", "type": 1, "format_type": 1 }],
        "position": 5,
        "role_subscription_data": {
            "role_subscription_listing_id": "13",
            "tier_name": "gold",
            "total_months_subscribed": 2,
            "is_renewal": true
        },
        "message_reference": { "type": 0, "message_id": "14", "channel_id": "2" },
        "message_snapshots": [{ "message": { "content": "snapshot" } }],
        "referenced_message": { "id": "14", "channel_id": "2", "content": "parent" },
        "interaction_metadata": { "id": "15", "type": 2, "user": { "id": "4", "username": "author" } },
        "interaction": { "id": "15", "type": 2, "name": "cmd" },
        "resolved": { "users": { "4": { "id": "4", "username": "author" } } },
        "components": [{
            "type": 1,
            "components": [{ "type": 2, "custom_id": "button", "style": 1, "label": "Go" }]
        }],
        "poll": {
            "question": { "text": "q?" },
            "answers": [{ "answer_id": 1, "poll_media": { "text": "a" } }],
            "allow_multiselect": true,
            "layout_type": 1
        },
        "call": { "participants": ["4"], "ended_timestamp": "2026-10-10T00:02:00+00:00" },
        "shared_client_theme": { "colors": ["ff0000"], "gradient_angle": 90, "base_mix": 50 }
    });
    if let (Some(fields), Value::Object(rest)) = (payload.as_object_mut(), rest) {
        fields.extend(rest);
    }
    payload
}

#[test]
fn merge_message_update_applies_every_field_present_in_the_payload() {
    let payload = full_message_update_payload();
    let partial: Message = serde_json::from_value(payload.clone()).unwrap();
    let cached = Message {
        id: test_id(1),
        channel_id: test_id(2),
        content: "stale".to_string(),
        ..Message::fixture()
    };

    let update: crate::model::MessageUpdate = serde_json::from_value(payload.clone()).unwrap();
    let mut merged = cached;
    assert!(update.apply_to(&mut merged));
    // Any field the merge skipped would still hold the cached default.
    assert_eq!(
        serde_json::to_value(&merged).unwrap(),
        serde_json::to_value(&partial).unwrap()
    );
    let serialized = serde_json::to_value(&partial).unwrap();
    for key in payload.as_object().unwrap().keys() {
        assert!(
            serialized.get(key).is_some(),
            "fixture field {key} does not survive decoding, so the check above cannot see it"
        );
    }
}

#[test]
fn merge_message_update_keeps_fields_the_payload_omits() {
    let full: Message = serde_json::from_value(full_message_update_payload()).unwrap();
    let sparse = json!({ "id": "1", "channel_id": "2", "content": "edited", "poll": null });
    let update: crate::model::MessageUpdate = serde_json::from_value(sparse).unwrap();
    let mut merged = full.clone();
    assert!(update.apply_to(&mut merged));

    let mut expected = full;
    expected.content = "edited".to_string();
    // An explicit null clears the field.
    expected.poll = None;
    assert_eq!(
        serde_json::to_value(&merged).unwrap(),
        serde_json::to_value(&expected).unwrap()
    );
    assert!(merged.components.is_some());
    assert!(merged.call.is_some());
}

#[test]
fn dispatch_config_maps_modes_to_handler_permits_and_warning_thresholds() {
    let serial = super::DispatchConfig::default();
    assert_eq!(serial.handler_permits(), 1);
    assert_eq!(serial.backlog_warn_threshold(), 5_000);

    let concurrent = super::DispatchConfig {
        mode: super::EventDispatchMode::Concurrent,
        max_concurrent_handlers: 0,
        queue_capacity: 3,
        ..super::DispatchConfig::default()
    };
    assert_eq!(concurrent.handler_permits(), 1);
    assert_eq!(concurrent.backlog_warn_threshold(), 1);

    let builder = super::Client::builder("token", Intents::from_bits(0))
        .event_dispatch(super::EventDispatchMode::Concurrent)
        .event_queue_capacity(0)
        .max_concurrent_handlers(0)
        .handler_shutdown_timeout(Duration::from_millis(250))
        .interaction_queue_capacity(0)
        .max_concurrent_interactions(0)
        .interaction_admission_timeout(Duration::from_millis(1500))
        .on_interaction_overload(|_| {});
    let dispatch = builder.dispatch;
    assert_eq!(dispatch.mode, super::EventDispatchMode::Concurrent);
    assert_eq!(dispatch.queue_capacity, 1);
    assert_eq!(dispatch.max_concurrent_handlers, 1);
    assert_eq!(dispatch.shutdown_timeout, Duration::from_millis(250));
    assert_eq!(dispatch.interaction_queue_capacity, 1);
    assert_eq!(dispatch.max_concurrent_interactions, 1);
    assert_eq!(
        dispatch.interaction_admission_timeout,
        Duration::from_millis(1500)
    );
    assert!(dispatch.interaction_overload.is_some());
}

#[test]
fn overflow_log_reports_the_first_drop_then_rate_limits() {
    let log = super::OverflowLog::default();
    assert_eq!(log.record(), Some(1));
    assert_eq!(log.record(), None);
    assert_eq!(log.dropped(), 2);

    let mut warning = super::BacklogWarning::default();
    assert!(warning.due());
    assert!(!warning.due());
}

/// Sets a flag when dropped, so tests can tell an aborted task from a
/// detached one.
#[cfg(feature = "sharding")]
struct TaskDropFlag(Arc<std::sync::atomic::AtomicBool>);

#[cfg(feature = "sharding")]
impl Drop for TaskDropFlag {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(feature = "sharding")]
async fn wait_for_flag(flag: &std::sync::atomic::AtomicBool, what: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !flag.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

// The fake-gateway helpers below serve the cache and sharding tests.
#[cfg(any(feature = "cache", feature = "sharding"))]
type FakeGatewaySocket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// A local gateway that sends HELLO, waits for IDENTIFY, and hands each
/// connection plus its IDENTIFY payload to `script`.
#[cfg(any(feature = "cache", feature = "sharding"))]
async fn spawn_fake_gateway<F, Fut>(script: F) -> (String, JoinHandleUnit)
where
    F: Fn(FakeGatewaySocket, Value) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/", listener.local_addr().unwrap());
    let script = Arc::new(script);
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let script = Arc::clone(&script);
            tokio::spawn(async move {
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let hello = json!({ "op": 10, "d": { "heartbeat_interval": 60_000 } });
                if socket
                    .send(WsMessage::Text(hello.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
                // Heartbeats may race IDENTIFY; skip anything but op 2.
                let identify = loop {
                    match socket.next().await {
                        Some(Ok(WsMessage::Text(text))) => {
                            let payload: Value = serde_json::from_str(&text).unwrap();
                            if payload["op"] == json!(2) {
                                break payload;
                            }
                        }
                        Some(Ok(_)) => {}
                        _ => return,
                    }
                };
                script(socket, identify).await;
            });
        }
    });
    (url, server)
}

#[cfg(any(feature = "cache", feature = "sharding"))]
type JoinHandleUnit = tokio::task::JoinHandle<()>;

#[cfg(any(feature = "cache", feature = "sharding"))]
async fn send_dispatch(socket: &mut FakeGatewaySocket, sequence: u64, name: &str, data: Value) {
    use futures_util::SinkExt;
    let payload = json!({ "op": 0, "s": sequence, "t": name, "d": data });
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            payload.to_string().into(),
        ))
        .await
        .unwrap();
}

#[cfg(any(feature = "cache", feature = "sharding"))]
async fn send_close(socket: &mut FakeGatewaySocket, code: u16) {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};
    let _ = socket
        .send(tokio_tungstenite::tungstenite::Message::Close(Some(
            CloseFrame {
                code: CloseCode::from(code),
                reason: "closed by test gateway".into(),
            },
        )))
        .await;
}

#[cfg(any(feature = "cache", feature = "sharding"))]
fn fake_ready_payload() -> Value {
    json!({
        "v": 10,
        "user": { "id": "1", "username": "bot" },
        "session_id": "session",
        "guilds": [],
        "application": { "id": "1", "flags": 0 }
    })
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn start_returns_a_terminal_close_error_without_waiting_for_a_stuck_handler() {
    struct StuckHandler {
        started: Arc<tokio::sync::Notify>,
        dropped: Arc<std::sync::atomic::AtomicBool>,
    }

    impl super::EventHandler for StuckHandler {
        async fn message_create(&self, _ctx: super::Context, _message: Arc<Message>) {
            let _flag = TaskDropFlag(Arc::clone(&self.dropped));
            self.started.notify_one();
            std::future::pending::<()>().await;
        }
    }

    let started = Arc::new(tokio::sync::Notify::new());
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handler_started = Arc::clone(&started);
    let (url, server) = spawn_fake_gateway(move |mut socket, _identify| {
        let handler_started = Arc::clone(&handler_started);
        async move {
            send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
            send_dispatch(
                &mut socket,
                2,
                "MESSAGE_CREATE",
                json!({ "id": "5", "channel_id": "6", "content": "hang" }),
            )
            .await;
            handler_started.notified().await;
            send_close(&mut socket, 4004).await;
        }
    })
    .await;

    let runtime = super::SharedRuntime::new(
        "token",
        None,
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let shard = super::start_gateway_shard(
        super::ShardLaunch {
            token: "token".to_string(),
            intents: 0,
            handler: Arc::new(StuckHandler {
                started,
                dropped: Arc::clone(&dropped),
            }),
            runtime: runtime.clone(),
            gateway_config: crate::ws::GatewayConnectionConfig::new(url),
            shard: (0, 1),
            presence: None,
            dispatch: super::DispatchConfig {
                shutdown_timeout: Duration::from_millis(50),
                ..super::DispatchConfig::default()
            },
            session: None,
        },
        super::ShardStartControl {
            supervisor_channels: None,
            boot_gate: None,
            failure: None,
        },
    );
    let error = tokio::time::timeout(Duration::from_secs(10), shard)
        .await
        .expect("start returns promptly after the gateway stops")
        .expect_err("a terminal close code is an error for the caller");

    assert!(error.to_string().contains("4004"), "{error}");
    assert!(
        dropped.load(std::sync::atomic::Ordering::SeqCst),
        "the stuck handler was aborted and joined before start returned"
    );
    assert!(super::read_gateway_commands(&runtime.gateway_commands).is_empty());
    server.abort();
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_returns_the_first_fatal_error_and_stops_the_other_shards() {
    use futures_util::StreamExt;

    let (closed_tx, mut closed_rx) = mpsc::unbounded_channel();
    let (url, server) = spawn_fake_gateway(move |mut socket, identify| {
        let closed_tx = closed_tx.clone();
        async move {
            match identify["d"]["shard"][0].as_u64() {
                // Shard 1 is rejected outright.
                Some(1) => send_close(&mut socket, 4004).await,
                // Shard 0 stays healthy until the client closes it.
                _ => {
                    send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
                    while let Some(Ok(message)) = socket.next().await {
                        if let tokio_tungstenite::tungstenite::Message::Close(frame) = message {
                            let _ = closed_tx.send(frame.map(|frame| frame.reason.to_string()));
                            return;
                        }
                    }
                }
            }
        }
    })
    .await;

    let runtime = super::SharedRuntime::new(
        "token",
        None,
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let supervisor = super::spawn_shard_supervisor(super::SpawnShardSupervisorConfig {
        token: "token".to_string(),
        intents: 0,
        handler: Arc::new(NoopEventHandler),
        runtime,
        gateway_config: crate::ws::GatewayConnectionConfig::new(url),
        total_shards: 2,
        boot_window_size: 2,
        boot_delay: super::SHARD_BOOT_DELAY,
        session_start_limit: None,
        budget_refresher: None,
        presence: None,
        dispatch: super::DispatchConfig {
            shutdown_timeout: Duration::from_millis(50),
            ..super::DispatchConfig::default()
        },
        sessions: Default::default(),
        background: None,
    })
    .await
    .unwrap();

    let error = tokio::time::timeout(Duration::from_secs(10), supervisor.wait())
        .await
        .expect("the shard 1 failure surfaces while shard 0 is still connected")
        .expect_err("shard 1's terminal close is returned");
    assert!(error.to_string().contains("4004"), "{error}");

    let reason = tokio::time::timeout(Duration::from_secs(5), closed_rx.recv())
        .await
        .expect("shard 0 was shut down")
        .expect("close observed");
    assert_eq!(reason.as_deref(), Some("supervisor shutdown"));
    server.abort();
}

/// A gateway that records which shard identified and when. Every
/// connection gets READY; with `close_first`, each shard's first connection
/// is then closed with that code, and later connections stay open.
#[cfg(feature = "sharding")]
async fn spawn_timed_gateway(
    close_first: Option<u16>,
) -> (
    String,
    JoinHandleUnit,
    Arc<std::sync::Mutex<Vec<(u64, std::time::Instant)>>>,
) {
    let identified = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&identified);
    let (url, server) = spawn_fake_gateway(move |mut socket, identify| {
        let seen = Arc::clone(&seen);
        async move {
            use futures_util::StreamExt;
            let shard = identify["d"]["shard"][0].as_u64().unwrap_or(0);
            let first = {
                let mut seen = seen.lock().unwrap();
                let first = !seen.iter().any(|(id, _)| *id == shard);
                seen.push((shard, std::time::Instant::now()));
                first
            };
            send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
            if let (true, Some(code)) = (first, close_first) {
                send_close(&mut socket, code).await;
                return;
            }
            while let Some(Ok(message)) = socket.next().await {
                if matches!(message, tokio_tungstenite::tungstenite::Message::Close(_)) {
                    break;
                }
            }
        }
    })
    .await;
    (url, server, identified)
}

/// An in-process supervisor whose built-in IDENTIFY gate starts from a
/// session-start budget of `remaining` starts that resets after
/// `reset_after` (no refresher: the reset restores `total`).
#[cfg(feature = "sharding")]
async fn spawn_budgeted_supervisor(
    url: String,
    total_shards: u32,
    max_concurrency: u32,
    remaining: u32,
    reset_after: Duration,
) -> ShardSupervisor {
    super::spawn_shard_supervisor(super::SpawnShardSupervisorConfig {
        token: "token".to_string(),
        intents: 0,
        handler: Arc::new(NoopEventHandler),
        runtime: super::SharedRuntime::new(
            "token",
            None,
            super::TypeMap::new(),
            CacheConfig::default(),
            None,
        ),
        gateway_config: crate::ws::GatewayConnectionConfig::new(url),
        total_shards,
        boot_window_size: max_concurrency,
        boot_delay: Duration::from_millis(100),
        session_start_limit: Some(SessionStartLimit {
            total: 1000,
            remaining,
            reset_after: u64::try_from(reset_after.as_millis()).unwrap(),
            max_concurrency,
        }),
        budget_refresher: None,
        presence: None,
        dispatch: super::DispatchConfig {
            shutdown_timeout: Duration::from_millis(50),
            ..super::DispatchConfig::default()
        },
        sessions: Default::default(),
        background: None,
    })
    .await
    .unwrap()
}

#[cfg(feature = "sharding")]
async fn wait_for_identifies(
    identified: &std::sync::Mutex<Vec<(u64, std::time::Instant)>>,
    count: usize,
) -> Vec<(u64, std::time::Instant)> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            {
                let seen = identified.lock().unwrap();
                if seen.len() >= count {
                    return seen.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {count} IDENTIFYs"))
}

/// Regression: in-process sharding waited only when `remaining` was 0, so
/// with one session start left and two shards both identified (and manual
/// `spawn_shards` ignored the budget). Each IDENTIFY now takes a start, and
/// the shard that finds none waits for the reset although its bucket is
/// free.
#[cfg(feature = "sharding")]
#[tokio::test]
async fn in_process_shards_identify_only_as_far_as_the_session_budget_reaches() {
    let (url, server, identified) = spawn_timed_gateway(None).await;
    let reset_after = Duration::from_millis(1_500);
    let started = std::time::Instant::now();
    let supervisor = spawn_budgeted_supervisor(url, 2, 2, 1, reset_after).await;

    let seen = wait_for_identifies(&identified, 2).await;
    assert!(
        seen[0].1 - started < reset_after,
        "first IDENTIFY is not held"
    );
    assert!(
        seen[1].1 - started >= reset_after,
        "second IDENTIFY came {:?} after the start, before the budget reset",
        seen[1].1 - started
    );
    assert_ne!(seen[0].0, seen[1].0, "each shard identified once");

    supervisor.shutdown_and_wait().await.unwrap();
    server.abort();
}

/// Regression: re-IDENTIFYs (here after close code 4009) were not counted
/// against the session-start budget. The first IDENTIFY uses the only
/// start, so the fresh session waits for the reset.
#[cfg(feature = "sharding")]
#[tokio::test]
async fn in_process_reidentify_after_4009_waits_for_the_session_budget() {
    let (url, server, identified) = spawn_timed_gateway(Some(4009)).await;
    let reset_after = Duration::from_secs(2);
    let started = std::time::Instant::now();
    let supervisor = spawn_budgeted_supervisor(url, 1, 1, 1, reset_after).await;

    let seen = wait_for_identifies(&identified, 2).await;
    assert!(
        seen[1].1 - started >= reset_after,
        "the re-IDENTIFY came {:?} after the start, before the budget reset",
        seen[1].1 - started
    );
    // Without the shared gate the client's own 5 s per-shard spacing would
    // also have delayed it past the reset; this bound shows the delay came
    // from the gate's budget, which replaces that spacing.
    assert!(
        seen[1].1 - seen[0].1 < Duration::from_millis(4_500),
        "{:?}",
        seen[1].1 - seen[0].1
    );

    supervisor.shutdown_and_wait().await.unwrap();
    server.abort();
}

struct NoopEventHandler;

impl super::EventHandler for NoopEventHandler {}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_wait_surfaces_a_later_failure_and_aborts_unresponsive_shards() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(2))));
    let runtime0 = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(0)
        .unwrap();
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&dropped));
    let supervisor = ShardSupervisor {
        manager: Arc::clone(&manager),
        tasks: vec![
            (
                0,
                tokio::spawn(async move {
                    let _flag = flag;
                    // Ignores Shutdown, like a shard stuck in a handler.
                    std::future::pending::<()>().await;
                    Ok(())
                }),
            ),
            (
                1,
                tokio::spawn(async {
                    Err(crate::error::DiscordError::gateway(
                        "4004 authentication failed",
                    ))
                }),
            ),
        ],
        stop_timeout: Duration::from_millis(20),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    let error = tokio::time::timeout(Duration::from_secs(5), supervisor.wait())
        .await
        .expect("shard 1's failure is not hidden behind the still-running shard 0")
        .unwrap_err();
    assert!(error.to_string().contains("4004"), "{error}");
    assert_eq!(
        runtime0.command_rx.try_recv().unwrap(),
        crate::sharding::ShardIpcMessage::Shutdown
    );
    assert!(
        dropped.load(std::sync::atomic::Ordering::SeqCst),
        "shard 0 was aborted and joined after the stop timeout"
    );
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn cancelling_shard_supervisor_wait_aborts_the_running_shards() {
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&dropped));
    let supervisor = ShardSupervisor {
        manager: Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(1)))),
        tasks: vec![(
            0,
            tokio::spawn(async move {
                let _flag = flag;
                std::future::pending::<()>().await;
                Ok(())
            }),
        )],
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    assert!(
        tokio::time::timeout(Duration::from_millis(20), supervisor.wait())
            .await
            .is_err()
    );
    wait_for_flag(&dropped, "a cancelled wait must not leave shards detached").await;
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn forward_shard_commands_waits_for_queue_space_instead_of_giving_up() {
    let (command_tx, command_rx) = std::sync::mpsc::channel();
    let (gateway_tx, mut gateway_rx) = mpsc::channel(1);
    super::forward_shard_commands(command_rx, gateway_tx);

    for status in ["one", "two"] {
        command_tx
            .send(crate::sharding::ShardIpcMessage::UpdatePresence(
                status.to_string(),
            ))
            .unwrap();
    }
    command_tx
        .send(crate::sharding::ShardIpcMessage::Shutdown)
        .unwrap();
    // Let the bridge hit the full queue before anything is consumed; the
    // old try_send gave up here and the Shutdown was lost.
    tokio::time::sleep(Duration::from_millis(20)).await;

    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::UpdatePresence(status)) if status == "one"
    ));
    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::UpdatePresence(status)) if status == "two"
    ));
    assert!(matches!(
        gateway_rx.recv().await,
        Some(GatewayCommand::Shutdown)
    ));
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn cache_backend_message_update_falls_back_to_memory_when_the_backend_read_fails() {
    let recorder = Arc::new(RecordingBackend {
        fail_get_message: true,
        ..RecordingBackend::default()
    });
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    let cache = crate::cache::CacheHandle::new();
    let create = decode_event(
        "MESSAGE_CREATE",
        json!({
            "id": "11",
            "channel_id": "10",
            "content": "before",
            "author": { "id": "5", "username": "author" }
        }),
    )
    .unwrap();
    let update = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "content": "after" }),
    )
    .unwrap();
    for event in [&create, &update] {
        super::apply_cache_updates(&cache, SINGLE_SHARD, event).await;
    }
    super::forward_cache_backend_updates(&forwarder, &cache, SINGLE_SHARD, &update).await;
    forwarder.flush().await;

    let stored = recorder
        .stored_message("10", "11")
        .expect("fallback stored");
    assert_eq!(stored.content, "after");
    assert_eq!(stored.author.expect("author kept").username, "author");
}

#[tokio::test]
async fn processor_death_raises_a_shard_fault_and_later_dispatches_are_dropped() {
    let pipeline = super::spawn_event_pipeline(
        Arc::new(NoopEventHandler),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let fault = pipeline.fault();
    let ingress = pipeline.ingress();
    // Let the pipeline tasks start, then drop the pipeline outside shutdown:
    // that aborts its tasks exactly like a processor that died while the
    // gateway kept running.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    drop(pipeline);
    let reason = tokio::time::timeout(Duration::from_secs(5), fault.raised())
        .await
        .expect("the processor's death is propagated promptly");
    assert!(reason.contains("stopped unexpectedly"), "{reason}");

    ingress.push(message_create_dispatch("1", "late"));
    ingress.push(message_create_dispatch("2", "late"));
    assert_eq!(
        ingress.dropped.load(std::sync::atomic::Ordering::Relaxed),
        2
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn client_builder_start_returns_the_gateway_error_to_its_caller() {
    let (url, server) = spawn_fake_gateway(|mut socket, identify| async move {
        // The builder's presence travels inside IDENTIFY.
        assert_eq!(identify["d"]["presence"]["status"], json!("idle"));
        send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
        send_close(&mut socket, 4014).await;
    })
    .await;
    let recorder = Arc::new(RecordingBackend::default());

    let error = tokio::time::timeout(
        Duration::from_secs(10),
        super::Client::builder("token", Intents::from_bits(0))
            .event_handler(NoopEventHandler)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url))
            .presence(crate::model::UpdatePresence {
                since: None,
                activities: Vec::new(),
                status: PresenceStatus::IDLE,
                afk: false,
            })
            .cache_backend(recorder.clone())
            .handler_shutdown_timeout(Duration::from_millis(50))
            .start(),
    )
    .await
    .expect("start returns once the gateway stops")
    .expect_err("4014 is not reconnectable");
    assert!(error.to_string().contains("4014"), "{error}");
    server.abort();

    // start() joins the backend worker before returning: the READY
    // invalidation is already applied and no write can arrive later.
    assert_eq!(recorder.calls(), vec!["clear_cache".to_string()]);
}

// ---------------------------------------------------------------------------
// Review round 2: shard consistency faults, cursor collectors, the
// interaction lane, backend resync barriers, and supervised startup.
// ---------------------------------------------------------------------------

#[test]
fn member_chunk_progress_requires_every_chunk_index() {
    fn chunk(index: u64, count: u64, user_id: &str) -> crate::event::GuildMembersChunkPayload {
        crate::event::GuildMembersChunkPayload {
            guild_id: test_id(42),
            members: vec![std::sync::Arc::new(Member {
                user: Some(Arc::new(User {
                    id: named_id(user_id),
                    ..User::fixture()
                })),
                ..Member::default()
            })],
            chunk_index: index,
            chunk_count: count,
            not_found: Vec::new(),
            presences: None,
            nonce: Some("n".to_string()),
            dropped_members: 0,
        }
    }

    // The last index arriving early is not completion.
    let mut progress = super::MemberChunkProgress::default();
    assert!(progress.add(chunk(2, 3, "c")).unwrap().is_none());
    assert!(progress.add(chunk(0, 3, "a")).unwrap().is_none());
    // A repeated chunk does not add its members twice.
    assert!(progress.add(chunk(0, 3, "a")).unwrap().is_none());
    assert_eq!(progress.describe(), "received 2 of 3 chunks");
    let members = progress.add(chunk(1, 3, "b")).unwrap().expect("complete");
    let ids: Vec<_> = members
        .iter()
        .filter_map(|member| member.user.as_ref().map(|user| user.id))
        .collect();
    assert_eq!(ids, vec![named_id("c"), named_id("a"), named_id("b")]);

    let mut inconsistent = super::MemberChunkProgress::default();
    assert!(inconsistent.add(chunk(0, 2, "a")).unwrap().is_none());
    assert!(inconsistent
        .add(chunk(1, 3, "b"))
        .unwrap_err()
        .to_string()
        .contains("chunk_count changed"));
    let mut out_of_range = super::MemberChunkProgress::default();
    assert!(out_of_range
        .add(chunk(5, 2, "a"))
        .unwrap_err()
        .to_string()
        .contains("out of range"));
    assert_eq!(
        super::MemberChunkProgress::default().describe(),
        "no chunks received"
    );
}

#[test]
fn member_chunk_progress_reports_members_that_did_not_decode() {
    fn chunk(index: u64, user_id: &str, dropped: usize) -> crate::event::GuildMembersChunkPayload {
        crate::event::GuildMembersChunkPayload {
            guild_id: test_id(42),
            members: vec![std::sync::Arc::new(Member {
                user: Some(Arc::new(User {
                    id: named_id(user_id),
                    ..User::fixture()
                })),
                ..Member::default()
            })],
            chunk_index: index,
            chunk_count: 2,
            not_found: Vec::new(),
            presences: None,
            nonce: Some("n".to_string()),
            dropped_members: dropped,
        }
    }

    let mut progress = super::MemberChunkProgress::default();
    assert!(progress.add(chunk(0, "a", 2)).unwrap().is_none());
    // A repeated chunk counts its drops once, like its members.
    assert!(progress.add(chunk(0, "a", 2)).unwrap().is_none());
    let error = progress.add(chunk(1, "b", 1)).unwrap_err();
    let crate::DiscordError::IncompleteMemberFetch(partial) = &error else {
        panic!("expected an incomplete fetch, got {error:?}");
    };
    assert_eq!(partial.guild_id, test_id(42));
    assert_eq!(partial.dropped, 3);
    let ids: Vec<_> = partial
        .members
        .iter()
        .filter_map(|member| member.user.as_ref().map(|user| user.id))
        .collect();
    assert_eq!(ids, vec![named_id("a"), named_id("b")]);
    assert_eq!(
        error.to_string(),
        "Gateway error: 3 members of guild 42 did not decode (2 decoded)"
    );
}

#[tokio::test]
async fn fetch_members_reports_members_that_did_not_decode() {
    let context = pipeline_test_context((0, 1));
    let mut commands = attach_test_messenger(&context, 0);
    let pending = tokio::spawn({
        let context = context.clone();
        async move {
            context
                .fetch_members_with_timeout(test_id(42), None, None, Duration::from_secs(5))
                .await
        }
    });
    let nonce = match commands.recv().await {
        Some(GatewayCommand::RequestGuildMembers(request)) => request.nonce.unwrap(),
        other => panic!("expected a member request, got {other:?}"),
    };
    // Chunk 0 decodes; chunk 1 holds one member that does not (`roles`
    // must be a list) beside one that does.
    super::process_gateway_dispatch(
        &context,
        #[cfg(feature = "cache")]
        None,
        members_chunk_dispatch("42", &nonce, 0, 2, "7"),
        false,
    )
    .await;
    super::process_gateway_dispatch(
        &context,
        #[cfg(feature = "cache")]
        None,
        super::GatewayDispatch::new(
            "GUILD_MEMBERS_CHUNK".to_string(),
            json!({
                "guild_id": "42",
                "members": [
                    { "user": { "id": "8", "username": "user-8" }, "roles": "none" },
                    { "user": { "id": "9", "username": "user-9" } }
                ],
                "chunk_index": 1,
                "chunk_count": 2,
                "nonce": nonce
            }),
        ),
        false,
    )
    .await;
    let error = pending.await.unwrap().unwrap_err();
    let crate::DiscordError::IncompleteMemberFetch(partial) = error else {
        panic!("expected an incomplete fetch, got {error:?}");
    };
    assert_eq!(partial.dropped, 1);
    let ids: Vec<_> = partial
        .members
        .iter()
        .filter_map(|member| member.user.as_ref().map(|user| user.id))
        .collect();
    assert_eq!(ids, vec![test_id(7), test_id(9)]);
    // The members that decoded are cached as usual.
    #[cfg(feature = "cache")]
    assert!(context
        .cache
        .member(test_id(42), test_id(9))
        .await
        .is_some());
}

#[tokio::test]
async fn fetch_members_reports_a_fetch_where_no_member_decoded() {
    let context = pipeline_test_context((0, 1));
    let mut commands = attach_test_messenger(&context, 0);
    let pending = tokio::spawn({
        let context = context.clone();
        async move {
            context
                .fetch_members_with_timeout(test_id(42), None, None, Duration::from_secs(5))
                .await
        }
    });
    let nonce = match commands.recv().await {
        Some(GatewayCommand::RequestGuildMembers(request)) => request.nonce.unwrap(),
        other => panic!("expected a member request, got {other:?}"),
    };
    super::process_gateway_dispatch(
        &context,
        #[cfg(feature = "cache")]
        None,
        super::GatewayDispatch::new(
            "GUILD_MEMBERS_CHUNK".to_string(),
            json!({
                "guild_id": "42",
                "members": [{ "roles": 1 }, { "roles": {} }],
                "chunk_index": 0,
                "chunk_count": 1,
                "nonce": nonce
            }),
        ),
        false,
    )
    .await;
    // 3.0.0 returned `Ok([])` here.
    match pending.await.unwrap() {
        Err(crate::DiscordError::IncompleteMemberFetch(partial)) => {
            assert!(partial.members.is_empty());
            assert_eq!(partial.dropped, 2);
        }
        other => panic!("expected an incomplete fetch, got {other:?}"),
    }
}

#[tokio::test]
async fn fetch_members_fails_instead_of_returning_a_list_with_a_missing_chunk() {
    let context = pipeline_test_context((0, 1));
    let mut commands = attach_test_messenger(&context, 0);
    let pending = tokio::spawn({
        let context = context.clone();
        async move {
            context
                .fetch_members_with_timeout(test_id(42), None, None, Duration::from_millis(200))
                .await
        }
    });
    let nonce = match commands.recv().await {
        Some(GatewayCommand::RequestGuildMembers(request)) => request.nonce.unwrap(),
        other => panic!("expected a member request, got {other:?}"),
    };
    // Chunk 1 of 3 is lost; the final index arrives anyway.
    for (index, user) in [(0, "7"), (2, "9")] {
        super::process_gateway_dispatch(
            &context,
            #[cfg(feature = "cache")]
            None,
            members_chunk_dispatch("42", &nonce, index, 3, user),
            false,
        )
        .await;
    }
    let error = pending.await.unwrap().unwrap_err();
    assert!(
        error.to_string().contains("received 2 of 3 chunks"),
        "{error}"
    );
}

#[cfg(all(feature = "voice", feature = "sharding"))]
#[tokio::test]
async fn ingress_overflow_stops_the_shard_invalidates_its_cache_and_fails_fetches() {
    let stall = Arc::new(tokio::sync::Notify::new());
    let server_stall = Arc::clone(&stall);
    let (url, server) = spawn_fake_gateway(move |mut socket, _identify| {
        let stall = Arc::clone(&server_stall);
        async move {
            use futures_util::StreamExt;
            send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
            send_dispatch(
                &mut socket,
                2,
                "GUILD_CREATE",
                json!({ "id": "77", "name": "cached", "channels": [{ "id": "78", "type": 0 }] }),
            )
            .await;
            // The test holds the voice lock now: the processor blocks on
            // the voice update while more dispatches pour in.
            stall.notified().await;
            send_dispatch(
                &mut socket,
                3,
                "VOICE_STATE_UPDATE",
                json!({ "guild_id": "77", "channel_id": "78", "user_id": "5", "session_id": "s" }),
            )
            .await;
            for sequence in 4..12 {
                send_dispatch(
                    &mut socket,
                    sequence,
                    "MESSAGE_CREATE",
                    json!({ "id": sequence.to_string(), "channel_id": "78", "guild_id": "77", "content": "x" }),
                )
                .await;
            }
            while let Some(Ok(_)) = socket.next().await {}
        }
    })
    .await;

    let runtime = super::SharedRuntime::new(
        "token",
        None,
        super::TypeMap::new(),
        CacheConfig::default(),
        None,
    );
    let shard = tokio::spawn(super::start_gateway_shard(
        super::ShardLaunch {
            token: "token".to_string(),
            intents: 0,
            handler: Arc::new(NoopEventHandler),
            runtime: runtime.clone(),
            gateway_config: crate::ws::GatewayConnectionConfig::new(url),
            shard: (0, 1),
            presence: None,
            dispatch: super::DispatchConfig {
                queue_capacity: 2,
                shutdown_timeout: Duration::from_millis(50),
                ..super::DispatchConfig::default()
            },
            session: None,
        },
        super::ShardStartControl {
            supervisor_channels: None,
            boot_gate: None,
            failure: None,
        },
    ));

    tokio::time::timeout(Duration::from_secs(5), async {
        while runtime.cache.guild(test_id(77)).await.is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("GUILD_CREATE was cached");
    let fetch = tokio::spawn({
        let context = runtime.context((0, 1));
        async move { context.fetch_members(test_id(77), None, None).await }
    });
    // Let the member request reach the (silent) gateway.
    tokio::task::yield_now().await;

    let voice = Arc::clone(&runtime.voice);
    let voice_guard = voice.write().await;
    stall.notify_one();

    let error = tokio::time::timeout(Duration::from_secs(10), shard)
        .await
        .expect("the overflowing shard stops instead of continuing with a gap")
        .unwrap()
        .expect_err("the overflow is reported to the caller");
    drop(voice_guard);
    assert!(error.to_string().contains("overflowed"), "{error}");

    let fetch_error = tokio::time::timeout(Duration::from_secs(5), fetch)
        .await
        .expect("pending fetches fail promptly")
        .unwrap()
        .unwrap_err();
    assert!(
        fetch_error.to_string().contains("shard stopped"),
        "{fetch_error}"
    );
    assert!(
        runtime.cache.guild(test_id(77)).await.is_none(),
        "the shard's cache generation was invalidated"
    );
    server.abort();
}

#[cfg(feature = "collectors")]
#[tokio::test]
async fn collectors_created_by_a_queued_handler_replay_events_published_before_it_ran() {
    struct LateCollectingHandler {
        cache: crate::cache::CacheHandle,
        results: mpsc::UnboundedSender<(Option<String>, Option<String>)>,
    }

    impl super::EventHandler for LateCollectingHandler {
        async fn message_create(&self, ctx: super::Context, message: Arc<Message>) {
            if message.content != "first" {
                return;
            }
            // Reproduce the race deterministically: the processor already
            // published B before this handler creates its collectors.
            while self.cache.message(test_id(500), test_id(2)).await.is_none() {
                tokio::task::yield_now().await;
            }
            let mut from_cursor = ctx
                .message_collector()
                .timeout(std::time::Duration::from_secs(5));
            let mut from_now = ctx
                .collectors()
                .message_collector()
                .timeout(std::time::Duration::from_millis(50));
            let replayed = from_cursor.next().await.map(|message| message.content);
            let live = from_now.next().await.map(|message| message.content);
            let _ = self.results.send((replayed, live));
        }
    }

    let context = pipeline_test_context((0, 1));
    let (results_tx, mut results_rx) = mpsc::unbounded_channel();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LateCollectingHandler {
            cache: context.cache.clone(),
            results: results_tx,
        }),
        context,
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    // A is published and its handler queued, then B is published, all
    // before A's handler runs.
    ingress.push(message_create_dispatch("1", "first"));
    ingress.push(message_create_dispatch("2", "second"));

    let (replayed, live) = tokio::time::timeout(Duration::from_secs(10), results_rx.recv())
        .await
        .expect("handler finished")
        .expect("handler reported");
    assert_eq!(replayed.as_deref(), Some("second"));
    assert_eq!(
        live, None,
        "a from-now subscription intentionally starts after B"
    );
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[cfg(feature = "collectors")]
#[tokio::test]
async fn collector_hub_replays_from_a_cursor_and_reports_journal_eviction_as_lag() {
    let hub = crate::collector::CollectorHub::with_capacity(2);
    let message = |id: &str| {
        Arc::new(Event::from_kind(
            "MESSAGE_CREATE",
            EventKind::MessageCreate(Arc::new(Message {
                id: named_id(id),
                channel_id: test_id(1),
                content: id.to_string(),
                ..Message::fixture()
            })),
        ))
    };

    let start = hub.cursor();
    let after_first = hub.publish(message("a"));
    assert_eq!(after_first.sequence(), start.sequence() + 1);
    hub.publish(message("b"));
    // The replay switches to live events without a gap or duplicate.
    let mut subscription = hub.subscribe_from(after_first);
    assert!(matches!(
        subscription.recv().await,
        Ok(event) if matches!(event.kind(), EventKind::MessageCreate(message) if message.content == "b")
    ));
    hub.publish(message("c"));
    assert!(matches!(
        subscription.recv().await,
        Ok(event) if matches!(event.kind(), EventKind::MessageCreate(message) if message.content == "c")
    ));

    // `start` points at "a", which the two-event journal has evicted.
    let mut lagging = hub
        .message_collector_from(start)
        .timeout(std::time::Duration::from_secs(1));
    assert_eq!(lagging.next().await.unwrap().content, "b");
    assert_eq!(lagging.lagged_events(), 1);

    // Reaction collectors replay from a cursor too.
    let reaction_start = hub.cursor();
    hub.publish(Arc::new(Event::from_kind(
        "MESSAGE_REACTION_ADD",
        EventKind::MessageReactionAdd(Box::new(ReactionEvent {
            user_id: Some(test_id(7)),
            message_id: Some(test_id(99)),
            channel_id: Some(test_id(1)),
            emoji: Some(Emoji::unicode("👍")),
            ..ReactionEvent::default()
        })),
    )));
    {
        let mut handler_ctx = pipeline_test_context((0, 1));
        handler_ctx.collectors = hub.clone();
        handler_ctx.event_cursor = Some(reaction_start);
        let mut reactions = handler_ctx
            .reaction_collector(test_id(99))
            .timeout(std::time::Duration::from_secs(1));
        assert!(reactions.next().await.is_some());
    }

    let mut from_now = hub.subscribe();
    drop(hub);
    assert!(matches!(
        from_now.recv().await,
        Err(tokio::sync::broadcast::error::RecvError::Closed)
    ));
}

fn interaction_dispatch(id: &str) -> super::GatewayDispatch {
    super::GatewayDispatch::new(
        "INTERACTION_CREATE".to_string(),
        json!({
            "id": "900",
            "application_id": "204",
            "token": "token",
            "channel_id": "205",
            "guild_id": "206",
            "type": 3,
            "data": { "custom_id": id, "component_type": 2 }
        }),
    )
}

fn interaction_custom_id(interaction: &Interaction) -> String {
    match interaction {
        Interaction::Component(component) => component.data.custom_id.clone(),
        _ => String::new(),
    }
}

/// Reports started interaction calls; blocks interactions listed in `gated`
/// and any message with content "stuck".
struct LaneHandler {
    started: mpsc::UnboundedSender<String>,
    gate: Arc<tokio::sync::Semaphore>,
    gated: Vec<&'static str>,
}

impl super::EventHandler for LaneHandler {
    async fn interaction_create(&self, ctx: super::Context, interaction: &Interaction) {
        let id = interaction_custom_id(interaction);
        assert!(ctx.event_received_at().is_some());
        let _ = self.started.send(id.clone());
        if self.gated.contains(&id.as_str()) {
            self.gate.acquire().await.expect("gate open").forget();
        }
    }

    async fn message_create(&self, _ctx: super::Context, message: Arc<Message>) {
        let _ = self.started.send(format!("message:{}", message.content));
        if message.content == "stuck" {
            self.gate.acquire().await.expect("gate open").forget();
        }
    }
}

type OverloadLog = Arc<std::sync::Mutex<Vec<(String, super::InteractionOverloadReason, Duration)>>>;

fn recording_overload_hook(log: &OverloadLog) -> super::InteractionOverloadHook {
    let log = Arc::clone(log);
    Arc::new(move |overloaded: super::OverloadedInteraction| {
        log.lock().unwrap().push((
            interaction_custom_id(&overloaded.interaction),
            overloaded.reason,
            overloaded.waited,
        ));
    })
}

#[tokio::test]
async fn interactions_have_reserved_slots_while_a_serial_handler_is_stuck() {
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LaneHandler {
            started: started_tx,
            gate: Arc::clone(&gate),
            gated: Vec::new(),
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "stuck"));
    assert_eq!(next_started(&mut started_rx).await, "message:stuck");
    // The Serial handler is blocked; the interaction must not wait for it.
    ingress.push(interaction_dispatch("urgent"));
    assert_eq!(next_started(&mut started_rx).await, "urgent");

    gate.add_permits(1);
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

// Real time: the overload hook runs on an OS thread, and a paused clock would
// let shutdown's bounded wait for that thread elapse virtually.
#[tokio::test]
async fn interaction_without_a_slot_goes_to_the_overload_hook_at_its_admission_deadline() {
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let overloads: OverloadLog = Arc::default();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LaneHandler {
            started: started_tx,
            gate: Arc::clone(&gate),
            gated: vec!["slow"],
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            max_concurrent_interactions: 1,
            interaction_admission_timeout: Duration::from_millis(200),
            interaction_overload: Some(recording_overload_hook(&overloads)),
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    ingress.push(interaction_dispatch("slow"));
    assert_eq!(next_started(&mut started_rx).await, "slow");
    ingress.push(interaction_dispatch("waiting"));
    ingress.push(interaction_dispatch("also-waiting"));

    tokio::time::timeout(Duration::from_secs(10), async {
        while overloads.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("both waiting interactions reached the hook");
    let overloads = overloads.lock().unwrap().clone();
    assert_eq!(overloads[0].0, "waiting");
    assert_eq!(overloads[1].0, "also-waiting");
    // `waited` is measured when the dispatcher gives up: at the deadline.
    for (_, reason, waited) in &overloads {
        assert_eq!(*reason, super::InteractionOverloadReason::AdmissionTimeout);
        assert!(*waited >= Duration::from_millis(200), "{waited:?}");
        assert!(*waited < Duration::from_secs(2), "{waited:?}");
    }
    assert!(started_rx.try_recv().is_err(), "no handler ran for them");

    gate.add_permits(1);
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[tokio::test]
async fn full_interaction_queue_goes_to_the_overload_hook_and_hook_panics_are_contained() {
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let overloads: OverloadLog = Arc::default();
    let recorder = recording_overload_hook(&overloads);
    let hook: super::InteractionOverloadHook = Arc::new(move |overloaded| {
        let panics = interaction_custom_id(&overloaded.interaction) == "i3";
        recorder(overloaded);
        if panics {
            panic!("overload hook failure under test");
        }
    });
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LaneHandler {
            started: started_tx,
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            gated: Vec::new(),
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            interaction_queue_capacity: 1,
            interaction_overload: Some(hook),
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    // Current-thread test: the processor handles all four before the
    // interaction dispatcher runs, so only the first fits in the queue.
    for id in ["i1", "i2", "i3", "i4"] {
        ingress.push(interaction_dispatch(id));
    }
    assert_eq!(next_started(&mut started_rx).await, "i1");
    // Later interactions are still processed after the panicking hook.
    ingress.push(interaction_dispatch("i5"));
    assert_eq!(next_started(&mut started_rx).await, "i5");

    // The hook runs on its own thread, after the pipeline moved on.
    tokio::time::timeout(Duration::from_secs(5), async {
        while overloads.lock().unwrap().len() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the hook thread received every overloaded interaction");
    let overloads = overloads.lock().unwrap().clone();
    let ids: Vec<_> = overloads.iter().map(|(id, _, _)| id.as_str()).collect();
    assert_eq!(ids, vec!["i2", "i3", "i4"]);
    assert!(overloads
        .iter()
        .all(|(_, reason, _)| *reason == super::InteractionOverloadReason::QueueFull));
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[tokio::test]
async fn interactions_start_in_arrival_order() {
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LaneHandler {
            started: started_tx,
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            gated: Vec::new(),
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            max_concurrent_interactions: 1,
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    for id in ["a", "b", "c"] {
        ingress.push(interaction_dispatch(id));
    }
    for expected in ["a", "b", "c"] {
        assert_eq!(next_started(&mut started_rx).await, expected);
    }
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn failed_backend_writes_quarantine_the_shard_and_retry_the_resync_on_a_timer() {
    let recorder = Arc::new(RecordingBackend {
        fail_put_message: true,
        ..RecordingBackend::default()
    });
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    let health = forwarder.health_handle();
    let message = |id: &str| {
        super::BackendWrite::PutMessage(Arc::new(Message {
            id: named_id(id),
            channel_id: test_id(10),
            ..Message::fixture()
        }))
    };
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;
    // The resync after the failed put fails too.
    recorder
        .fail_clear_shard_cache
        .store(true, std::sync::atomic::Ordering::SeqCst);
    forwarder.forward((0, 1), message("1"));
    forwarder.flush().await;
    let failing = health.health();
    assert!(!failing.healthy);
    assert_eq!(failing.failed_writes, 2, "the put and the first resync");
    assert_eq!(failing.pending_resync_shards, vec![(0, 1)]);
    assert!(failing
        .last_error
        .as_deref()
        .is_some_and(|error| error.contains("clear_shard_cache")));
    // Writes for the shard stay quarantined until the resync lands.
    forwarder.forward((0, 1), message("2"));
    assert_eq!(health.health().quarantined_writes, 1);

    // No further write arrives: the retry timer alone recovers the shard.
    recorder
        .fail_clear_shard_cache
        .store(false, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !health.health().healthy {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the resync was retried without waiting for another write");
    assert_eq!(health.health().resyncs, 1);
    assert_eq!(
        recorder.calls(),
        vec![
            "clear_cache".to_string(),
            "put_message:10:1".to_string(),
            "clear_shard_cache:0:1".to_string(),
            "clear_shard_cache:0:1".to_string(),
        ]
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn unmergeable_message_update_after_a_backend_read_error_resyncs_the_shard() {
    let recorder = Arc::new(RecordingBackend {
        fail_get_message: true,
        ..RecordingBackend::default()
    });
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    let update = decode_event(
        "MESSAGE_UPDATE",
        json!({ "id": "11", "channel_id": "10", "content": "after" }),
    )
    .unwrap();
    // The in-memory cache does not know the message either.
    super::forward_cache_backend_updates(
        &forwarder,
        &crate::cache::CacheHandle::new(),
        (1, 2),
        &update,
    )
    .await;
    forwarder.flush().await;
    assert_eq!(
        recorder.calls(),
        vec![
            "clear_cache".to_string(),
            "clear_shard_cache:1:2".to_string()
        ]
    );
    assert_eq!(forwarder.health_handle().health().failed_writes, 1);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn backend_worker_shutdown_aborts_a_hung_call_so_no_write_lands_afterwards() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let recorder = Arc::new(RecordingBackend {
        put_message_gate: Some(Arc::clone(&gate)),
        ..RecordingBackend::default()
    });
    let (forwarder, worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    forwarder.forward(
        (0, 1),
        super::BackendWrite::PutMessage(Arc::new(Message {
            id: test_id(1),
            channel_id: test_id(10),
            ..Message::fixture()
        })),
    );
    drop(forwarder);
    let error = worker
        .shutdown(Duration::from_millis(20))
        .await
        .expect_err("a hung backend call cannot finish in time");
    assert!(error.contains("aborted"), "{error}");

    // The backend call was cancelled, not merely detached.
    gate.add_permits(1);
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(recorder.calls(), vec!["clear_cache".to_string()]);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn dm_messages_are_tied_to_shard_zero_and_cleared_by_its_ready() {
    let cache = crate::cache::CacheHandle::new();
    let dm = decode_event(
        "MESSAGE_CREATE",
        json!({ "id": "31", "channel_id": "30", "content": "hi" }),
    )
    .unwrap();
    super::apply_cache_updates(&cache, (0, 2), &dm).await;
    assert_eq!(
        cache.channel(test_id(30)).await.unwrap().kind,
        ChannelType::DM
    );

    super::apply_cache_updates(&cache, (1, 2), &ready_dispatch_event()).await;
    assert!(cache.message(test_id(30), test_id(31)).await.is_some());
    super::apply_cache_updates(&cache, (0, 2), &ready_dispatch_event()).await;
    assert!(cache.message(test_id(30), test_id(31)).await.is_none());
}

#[cfg(feature = "sharding")]
#[tokio::test(start_paused = true)]
async fn shutdown_and_wait_cleans_up_even_when_sending_shutdown_fails() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(2))));
    // Shard 0 already stopped: its command channel is closed.
    drop(
        manager
            .lock()
            .expect("manager mutex poisoned")
            .prepare_runtime(0)
            .unwrap(),
    );
    let _runtime1 = manager
        .lock()
        .expect("manager mutex poisoned")
        .prepare_runtime(1)
        .unwrap();
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&dropped));
    let supervisor = ShardSupervisor {
        manager,
        tasks: vec![
            (0, tokio::spawn(async { Ok(()) })),
            (
                1,
                tokio::spawn(async move {
                    let _flag = flag;
                    // Ignores Shutdown.
                    std::future::pending::<()>().await;
                    Ok(())
                }),
            ),
        ],
        stop_timeout: Duration::from_secs(1),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    let error = supervisor
        .shutdown_and_wait()
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("timed out waiting for shard 1"), "{error}");
    assert!(error.contains("sending shutdown also failed"), "{error}");
    // Cleanup ran and was confirmed before returning.
    assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
}

#[cfg(feature = "sharding")]
#[tokio::test(start_paused = true)]
async fn wait_for_shutdown_never_exceeds_its_deadline_after_a_shard_error() {
    let manager = Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(2))));
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&dropped));
    let supervisor = ShardSupervisor {
        manager,
        tasks: vec![
            (
                0,
                tokio::spawn(async move {
                    let _flag = flag;
                    std::future::pending::<()>().await;
                    Ok(())
                }),
            ),
            (
                1,
                tokio::spawn(async { Err(crate::error::DiscordError::gateway("4004")) }),
            ),
        ],
        // Far longer than the caller's deadline.
        stop_timeout: Duration::from_secs(600),
        boot_scheduler: None,
        background: None,
        failures: None,
    };

    let started = tokio::time::Instant::now();
    let error = supervisor
        .wait_for_shutdown(Duration::from_millis(100))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("4004"), "{error}");
    assert!(
        started.elapsed() <= Duration::from_millis(100) + super::pipeline::ABORT_CONFIRM_GRACE,
        "{:?}",
        started.elapsed()
    );
    assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
}

/// Records which shards identified, keeps healthy shards connected, and
/// rejects the shards in `reject` with 4004.
#[cfg(feature = "sharding")]
async fn spawn_recording_gateway(
    reject: Vec<u64>,
) -> (
    String,
    JoinHandleUnit,
    Arc<std::sync::Mutex<Vec<u64>>>,
    mpsc::UnboundedReceiver<u64>,
) {
    let identified = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (closed_tx, closed_rx) = mpsc::unbounded_channel();
    let seen = Arc::clone(&identified);
    let (url, server) = spawn_fake_gateway(move |mut socket, identify| {
        let seen = Arc::clone(&seen);
        let reject = reject.clone();
        let closed_tx = closed_tx.clone();
        async move {
            use futures_util::StreamExt;
            let shard = identify["d"]["shard"][0].as_u64().unwrap_or(0);
            seen.lock().unwrap().push(shard);
            if reject.contains(&shard) {
                send_close(&mut socket, 4004).await;
                return;
            }
            send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
            while let Some(Ok(message)) = socket.next().await {
                if matches!(message, tokio_tungstenite::tungstenite::Message::Close(_)) {
                    break;
                }
            }
            let _ = closed_tx.send(shard);
        }
    })
    .await;
    (url, server, identified, closed_rx)
}

#[cfg(feature = "sharding")]
async fn spawn_test_supervisor(
    url: String,
    total_shards: u32,
    boot_delay: Duration,
) -> ShardSupervisor {
    super::spawn_shard_supervisor(super::SpawnShardSupervisorConfig {
        token: "token".to_string(),
        intents: 0,
        handler: Arc::new(NoopEventHandler),
        runtime: super::SharedRuntime::new(
            "token",
            None,
            super::TypeMap::new(),
            CacheConfig::default(),
            None,
        ),
        gateway_config: crate::ws::GatewayConnectionConfig::new(url),
        total_shards,
        boot_window_size: 1,
        boot_delay,
        session_start_limit: None,
        budget_refresher: None,
        presence: None,
        dispatch: super::DispatchConfig {
            shutdown_timeout: Duration::from_millis(50),
            ..super::DispatchConfig::default()
        },
        sessions: Default::default(),
        background: None,
    })
    .await
    .unwrap()
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn first_wave_failure_is_supervised_before_later_waves_launch() {
    let (url, server, identified, _closed) = spawn_recording_gateway(vec![0]).await;
    let supervisor = spawn_test_supervisor(url, 3, Duration::from_secs(5)).await;
    let manager = supervisor.manager();

    let error = tokio::time::timeout(Duration::from_secs(3), supervisor.wait())
        .await
        .expect("the wave-1 failure surfaces during the 5s boot delay")
        .unwrap_err();
    assert!(error.to_string().contains("4004"), "{error}");
    assert_eq!(*identified.lock().unwrap(), vec![0]);
    let manager = super::lock_sharding_manager(&manager);
    for status in manager.statuses() {
        assert_eq!(
            status.state,
            crate::sharding::ShardRuntimeState::Stopped,
            "shard {} must not be left queued or running",
            status.info.id
        );
    }
    server.abort();
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn cancelling_the_wait_between_boot_waves_stops_started_and_queued_shards() {
    let (url, server, identified, mut closed) = spawn_recording_gateway(Vec::new()).await;
    let boot_delay = Duration::from_millis(300);
    let supervisor = spawn_test_supervisor(url, 3, boot_delay).await;

    tokio::time::timeout(Duration::from_secs(5), async {
        while identified.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("wave 1 connected");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), supervisor.wait())
            .await
            .is_err()
    );

    // The started shard's connection is dropped...
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), closed.recv())
            .await
            .expect("shard 0 was stopped"),
        Some(0)
    );
    // ...and later waves never launch.
    tokio::time::sleep(boot_delay * 3).await;
    assert_eq!(*identified.lock().unwrap(), vec![0]);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pipeline_shutdown_reports_handlers_that_cannot_be_cancelled() {
    struct BlockingHandler {
        started: mpsc::UnboundedSender<()>,
    }

    impl super::EventHandler for BlockingHandler {
        async fn message_create(&self, _ctx: super::Context, _message: Arc<Message>) {
            let _ = self.started.send(());
            // Blocks the thread without ever yielding, so abort cannot land.
            std::thread::sleep(std::time::Duration::from_millis(1_500));
        }
    }

    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(BlockingHandler {
            started: started_tx,
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig::default(),
    );
    let ingress = pipeline.ingress();
    ingress.push(message_create_dispatch("1", "block"));
    started_rx.recv().await.expect("handler started");
    drop(ingress);

    let error = pipeline
        .shutdown(Duration::from_millis(20))
        .await
        .expect_err("an uncancellable handler is reported, not claimed stopped");
    assert!(error.contains("did not confirm cancellation"), "{error}");
}

#[cfg(feature = "sharding")]
fn supervisor_with(
    tasks: Vec<(u32, JoinHandle<Result<(), crate::error::DiscordError>>)>,
    boot_scheduler: Option<JoinHandle<()>>,
    background: Option<JoinHandle<Result<(), String>>>,
) -> ShardSupervisor {
    ShardSupervisor {
        manager: Arc::new(StdMutex::new(ShardingManager::new(ShardConfig::new(2)))),
        tasks,
        stop_timeout: Duration::from_secs(1),
        boot_scheduler,
        background,
        failures: None,
    }
}

#[cfg(feature = "sharding")]
#[tokio::test(start_paused = true)]
async fn shard_supervisor_wait_drains_background_work_within_the_stop_window() {
    let flushed = supervisor_with(
        vec![(0, tokio::spawn(async { Ok(()) }))],
        None,
        Some(tokio::spawn(async {
            sleep(Duration::from_millis(100)).await;
            Ok(())
        })),
    );
    flushed.wait().await.unwrap();

    let hung = supervisor_with(
        vec![(0, tokio::spawn(async { Ok(()) }))],
        None,
        Some(tokio::spawn(std::future::pending::<Result<(), String>>())),
    );
    let error = hung.wait().await.unwrap_err().to_string();
    assert!(error.contains("did not flush"), "{error}");

    let panicked = supervisor_with(
        vec![(0, tokio::spawn(async { Ok(()) }))],
        None,
        Some(tokio::spawn(async {
            if true {
                panic!("backend worker failure under test");
            }
            Ok(())
        })),
    );
    let error = panicked.wait().await.unwrap_err().to_string();
    assert!(error.contains("panicked"), "{error}");
}

#[cfg(feature = "sharding")]
#[tokio::test(start_paused = true)]
async fn shard_error_stops_the_boot_schedule_and_reports_cleanup_problems() {
    let boot_stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&boot_stopped));
    let supervisor = supervisor_with(
        vec![
            (
                0,
                tokio::spawn(async { Err(crate::error::DiscordError::gateway("4004")) }),
            ),
            (
                1,
                tokio::spawn(async {
                    sleep(Duration::from_millis(10)).await;
                    Err(crate::error::DiscordError::gateway("late failure"))
                }),
            ),
        ],
        Some(tokio::spawn(async move {
            let _flag = flag;
            std::future::pending::<()>().await;
        })),
        Some(tokio::spawn(std::future::pending::<Result<(), String>>())),
    );

    let error = supervisor.wait().await.unwrap_err().to_string();
    assert!(error.contains("4004"), "{error}");
    assert!(error.contains("did not flush"), "{error}");
    // The pending boot waves were cancelled.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(boot_stopped.load(std::sync::atomic::Ordering::SeqCst));
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn shard_supervisor_shutdown_cancels_pending_boot_waves() {
    let boot_stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&boot_stopped));
    let supervisor = supervisor_with(
        Vec::new(),
        Some(tokio::spawn(async move {
            let _flag = flag;
            std::future::pending::<()>().await;
        })),
        None,
    );
    supervisor.shutdown().unwrap();
    wait_for_flag(&boot_stopped, "shutdown aborts the boot scheduler").await;
    supervisor.wait().await.unwrap();
}

// ---------------------------------------------------------------------------
// Review round 3: reaping, backend worker death, frozen resync barriers,
// epoch fencing, fleet failure, isolated overload hooks, expiry-first
// admission, journal closure, and eager wait guards.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn backlogged_lanes_reap_finished_handlers_before_admitting_more() {
    struct QuickHandler;

    impl super::EventHandler for QuickHandler {}

    let pipeline = super::spawn_event_pipeline(
        Arc::new(QuickHandler),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            max_concurrent_interactions: 1,
            interaction_queue_capacity: 1_000,
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    // Both queues stay backlogged for the whole run: with receives
    // prioritized over reaping, every finished task stayed in the JoinSet.
    for id in 0..2_000 {
        ingress.push(message_create_dispatch(&id.to_string(), "quick"));
    }
    for id in 0..500 {
        ingress.push(interaction_dispatch(&format!("i{id}")));
    }
    let high_water = Arc::clone(&pipeline.handler_high_water);
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(30)).await.unwrap();
    let high_water = high_water.load(std::sync::atomic::Ordering::Relaxed);
    assert!(
        high_water <= 2,
        "one permit per lane, yet {high_water} handler tasks were held at once"
    );
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn backend_panics_are_contained_and_resynced_and_a_stopped_worker_is_reported() {
    let recorder = Arc::new(RecordingBackend::default());
    recorder
        .panic_on_put_member
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (forwarder, worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    let health = forwarder.health_handle();
    let member = super::BackendWrite::PutMember {
        guild_id: test_id(1),
        user_id: test_id(2),
        member: Arc::new(Member::default()),
    };
    forwarder.forward((0, 1), member);
    forwarder.flush().await;
    let after_panic = health.health();
    assert!(
        after_panic.worker_running,
        "the panic did not kill the worker"
    );
    assert_eq!(after_panic.failed_writes, 1);
    assert!(after_panic
        .last_error
        .as_deref()
        .is_some_and(|error| error.contains("panicked")));
    assert!(after_panic.healthy, "the shard was resynced right away");
    assert_eq!(
        recorder.calls(),
        vec![
            "clear_cache".to_string(),
            "clear_shard_cache:0:1".to_string()
        ]
    );

    // A worker that stops while the client runs is reported, and later
    // writes are counted instead of vanishing.
    drop(worker);
    tokio::time::timeout(Duration::from_secs(5), async {
        while health.health().worker_running {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the worker's exit is reported");
    forwarder.forward(
        (0, 1),
        super::BackendWrite::DeleteMember {
            guild_id: test_id(1),
            user_id: test_id(2),
        },
    );
    let stopped = health.health();
    assert!(!stopped.healthy);
    assert!(!stopped.worker_running);
    assert_eq!(stopped.dropped_writes, 1);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn further_losses_cannot_postpone_a_pending_resync() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let recorder = Arc::new(RecordingBackend {
        put_message_gate: Some(Arc::clone(&gate)),
        ..RecordingBackend::default()
    });
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 1, Duration::from_secs(5));
    let put = |id: &str| {
        super::BackendWrite::PutMessage(Arc::new(Message {
            id: named_id(id),
            channel_id: test_id(10),
            ..Message::fixture()
        }))
    };
    let delete = || super::BackendWrite::DeleteMember {
        guild_id: test_id(1),
        user_id: test_id(2),
    };
    // Establish shard 0/2's generation first.
    gate.add_permits(0);
    forwarder.forward((0, 2), super::BackendWrite::ClearShard);
    forwarder.flush().await;

    // Shard 0/2 keeps the queue busy; shard 1/2 loses a write.
    forwarder.forward((0, 2), put("1"));
    forwarder.forward((1, 2), delete());
    tokio::task::yield_now().await;
    // The worker now holds put 1 (blocked); put 2 takes the free slot and
    // shard 1/2 loses again. A moving barrier would now wait for put 2.
    forwarder.forward((0, 2), put("2"));
    forwarder.forward((1, 2), delete());
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }

    gate.add_permits(2);
    forwarder.flush().await;
    let calls = recorder.calls();
    let first_put = calls
        .iter()
        .position(|call| call == "put_message:10:1")
        .expect("put 1 applied");
    assert_eq!(
        calls[first_put + 1],
        "clear_shard_cache:1:2",
        "the resync runs right after the writes queued before the first loss: {calls:?}"
    );
    assert!(calls.contains(&"put_message:10:2".to_string()));
    let health = forwarder.health_handle().health();
    assert!(health.healthy);
    assert_eq!(health.quarantined_writes, 1);
}

/// Delegates to a [`crate::cache::CacheHandle`] but holds `put_message`
/// calls until released, modelling a write that is already on its way to a
/// remote store when its client stops.
#[cfg(feature = "cache")]
struct DelayedStore {
    store: crate::cache::CacheHandle,
    put_gate: Arc<tokio::sync::Semaphore>,
    /// Every clear waits for a permit.
    clear_gate: Arc<tokio::sync::Semaphore>,
    /// Message ids whose `put_message` fails.
    fail_put: std::sync::Mutex<std::collections::HashSet<MessageId>>,
    /// The next this many clears commit but report a failure, as if the
    /// response were lost.
    lose_clear_responses: std::sync::atomic::AtomicUsize,
}

#[cfg(feature = "cache")]
impl DelayedStore {
    fn maybe_lose_response(
        &self,
        outcome: Result<crate::cache::CacheClear, crate::error::DiscordError>,
    ) -> Result<crate::cache::CacheClear, crate::error::DiscordError> {
        // A compare-exchange loop rather than `fetch_update`, which newer
        // toolchains deprecate and the MSRV's replacement lacks.
        let mut remaining = self
            .lose_clear_responses
            .load(std::sync::atomic::Ordering::SeqCst);
        let lost = loop {
            if remaining == 0 {
                break false;
            }
            match self.lose_clear_responses.compare_exchange(
                remaining,
                remaining - 1,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            ) {
                Ok(_) => break true,
                Err(actual) => remaining = actual,
            }
        };
        if lost {
            return Err(crate::error::DiscordError::model("clear response lost"));
        }
        outcome
    }

    fn new(store: &crate::cache::CacheHandle, put_permits: usize) -> Self {
        Self::with_clear_permits(store, put_permits, tokio::sync::Semaphore::MAX_PERMITS)
    }

    fn with_clear_permits(
        store: &crate::cache::CacheHandle,
        put_permits: usize,
        clear_permits: usize,
    ) -> Self {
        Self {
            store: store.clone(),
            put_gate: Arc::new(tokio::sync::Semaphore::new(put_permits)),
            clear_gate: Arc::new(tokio::sync::Semaphore::new(clear_permits)),
            fail_put: std::sync::Mutex::default(),
            lose_clear_responses: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

#[cfg(feature = "cache")]
impl crate::cache::CacheBackend for DelayedStore {
    async fn clear_cache(
        &self,
        expected_epoch: u64,
        clear_id: crate::cache::CacheClearId,
    ) -> Result<crate::cache::CacheClear, crate::error::DiscordError> {
        self.clear_gate.acquire().await.expect("gate open").forget();
        let outcome = self.store.clear_cache(expected_epoch, clear_id).await;
        self.maybe_lose_response(outcome)
    }

    async fn clear_shard_cache(
        &self,
        expected_epoch: u64,
        clear_id: crate::cache::CacheClearId,
        shard_id: u32,
        shard_count: u32,
    ) -> Result<crate::cache::CacheClear, crate::error::DiscordError> {
        self.clear_gate.acquire().await.expect("gate open").forget();
        let outcome = self
            .store
            .clear_shard_cache(expected_epoch, clear_id, shard_id, shard_count)
            .await;
        self.maybe_lose_response(outcome)
    }

    async fn purge_expired_entries(&self) -> Result<(), crate::error::DiscordError> {
        self.store.purge_expired_entries().await
    }

    async fn put_member(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
        member: Arc<Member>,
    ) -> Result<(), crate::error::DiscordError> {
        self.store
            .put_member(epoch, guild_id, user_id, member)
            .await
    }

    async fn get_member(
        &self,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<Option<Arc<Member>>, crate::error::DiscordError> {
        self.store.get_member(guild_id, user_id).await
    }

    async fn list_members(
        &self,
        guild_id: GuildId,
    ) -> Result<Vec<Arc<Member>>, crate::error::DiscordError> {
        self.store.list_members(guild_id).await
    }

    async fn delete_member(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<(), crate::error::DiscordError> {
        self.store.delete_member(epoch, guild_id, user_id).await
    }

    async fn put_message(
        &self,
        epoch: u64,
        message: Arc<Message>,
    ) -> Result<(), crate::error::DiscordError> {
        self.put_gate.acquire().await.expect("gate open").forget();
        if self.fail_put.lock().unwrap().contains(&message.id) {
            return Err(crate::error::DiscordError::model("put refused"));
        }
        self.store.put_message(epoch, message).await
    }

    async fn get_message(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<Option<Arc<Message>>, crate::error::DiscordError> {
        self.store.get_message(channel_id, message_id).await
    }

    async fn list_messages(
        &self,
        channel_id: ChannelId,
    ) -> Result<Vec<Arc<Message>>, crate::error::DiscordError> {
        self.store.list_messages(channel_id).await
    }

    async fn delete_message(
        &self,
        epoch: u64,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<(), crate::error::DiscordError> {
        self.store
            .delete_message(epoch, channel_id, message_id)
            .await
    }

    async fn put_presence(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
        presence: Arc<crate::model::Presence>,
    ) -> Result<(), crate::error::DiscordError> {
        self.store
            .put_presence(epoch, guild_id, user_id, presence)
            .await
    }

    async fn get_presence(
        &self,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<Option<Arc<crate::model::Presence>>, crate::error::DiscordError> {
        self.store.get_presence(guild_id, user_id).await
    }

    async fn list_presences(
        &self,
        guild_id: GuildId,
    ) -> Result<Vec<Arc<crate::model::Presence>>, crate::error::DiscordError> {
        self.store.list_presences(guild_id).await
    }

    async fn delete_presence(
        &self,
        epoch: u64,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<(), crate::error::DiscordError> {
        self.store.delete_presence(epoch, guild_id, user_id).await
    }
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn a_previous_clients_late_write_and_late_clear_are_both_rejected() {
    let store = crate::cache::CacheHandle::new();
    let old_backend = Arc::new(DelayedStore::new(&store, 0));
    let old_puts = Arc::clone(&old_backend.put_gate);
    let message = |id: &str| {
        super::BackendWrite::PutMessage(Arc::new(Message {
            id: named_id(id),
            channel_id: test_id(10),
            ..Message::fixture()
        }))
    };
    let cached = |id: &'static str| {
        let store = store.clone();
        async move { store.message(test_id(10), named_id(id)).await.is_some() }
    };

    // The old client claims the store and submits a write that is delayed
    // on its way to the store.
    let (old_client, old_worker) = super::CacheBackendForwarder::spawn(
        Arc::clone(&old_backend) as _,
        16,
        Duration::from_secs(5),
    );
    old_client.forward((0, 1), super::BackendWrite::ClearShard);
    old_client.forward((0, 1), message("old"));
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }

    // A replacement client claims the store with a newer epoch and writes.
    let (new_client, _new_worker) = super::CacheBackendForwarder::spawn(
        Arc::new(DelayedStore::new(&store, 1)),
        16,
        Duration::from_secs(5),
    );
    new_client.forward((0, 1), super::BackendWrite::ClearShard);
    new_client.forward((0, 1), message("new"));
    new_client.flush().await;
    assert!(new_client.health_handle().health().healthy);

    // The old write finally arrives: its epoch is older than the store's.
    old_puts.add_permits(1);
    old_client.flush().await;
    assert!(!cached("old").await, "the late write was rejected");
    assert!(cached("new").await);

    // The old client's next clear (its shard reconnecting) is conditional on
    // the epoch it last saw, so it cannot erase the replacement's data or
    // take a newer epoch; the old client stops mirroring instead.
    old_client.forward((0, 1), super::BackendWrite::ClearShard);
    old_client.flush().await;
    assert!(cached("new").await, "the stale clear was rejected");
    let old_health = old_client.health_handle().health();
    assert!(old_health.superseded);
    assert!(!old_health.healthy);
    old_client.forward((0, 1), message("after-takeover"));
    assert!(old_client.health_handle().health().dropped_writes >= 1);
    drop(old_client);
    let error = old_worker
        .shutdown(Duration::from_secs(5))
        .await
        .expect_err("a superseded client reports it");
    assert!(error.contains("another client"), "{error}");

    let new_health = new_client.health_handle().health();
    assert!(new_health.healthy && !new_health.superseded);
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn a_failing_shard_stops_later_boot_waves_before_its_drain_finishes() {
    struct StuckOnMessage {
        started: Arc<tokio::sync::Notify>,
    }

    impl super::EventHandler for StuckOnMessage {
        async fn message_create(&self, _ctx: super::Context, _message: Arc<Message>) {
            self.started.notify_one();
            std::future::pending::<()>().await;
        }
    }

    let started = Arc::new(tokio::sync::Notify::new());
    let handler_started = Arc::clone(&started);
    let identified = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&identified);
    let (url, server) = spawn_fake_gateway(move |mut socket, identify| {
        let handler_started = Arc::clone(&handler_started);
        let seen = Arc::clone(&seen);
        async move {
            use futures_util::StreamExt;
            let shard = identify["d"]["shard"][0].as_u64().unwrap_or(0);
            seen.lock().unwrap().push(shard);
            send_dispatch(&mut socket, 1, "READY", fake_ready_payload()).await;
            if shard == 0 {
                send_dispatch(
                    &mut socket,
                    2,
                    "MESSAGE_CREATE",
                    json!({ "id": "5", "channel_id": "6", "content": "hang" }),
                )
                .await;
                handler_started.notified().await;
                send_close(&mut socket, 4004).await;
            }
            while let Some(Ok(_)) = socket.next().await {}
        }
    })
    .await;

    let supervisor = super::spawn_shard_supervisor(super::SpawnShardSupervisorConfig {
        token: "token".to_string(),
        intents: 0,
        handler: Arc::new(StuckOnMessage { started }),
        runtime: super::SharedRuntime::new(
            "token",
            None,
            super::TypeMap::new(),
            CacheConfig::default(),
            None,
        ),
        gateway_config: crate::ws::GatewayConnectionConfig::new(url),
        total_shards: 3,
        boot_window_size: 1,
        boot_delay: Duration::from_millis(300),
        session_start_limit: None,
        budget_refresher: None,
        presence: None,
        dispatch: super::DispatchConfig {
            // Shard 0's drain outlasts several boot delays.
            shutdown_timeout: Duration::from_secs(2),
            ..super::DispatchConfig::default()
        },
        sessions: Default::default(),
        background: None,
    })
    .await
    .unwrap();

    // Nobody awaits the supervisor yet: the boot scheduler must stop on its
    // own once shard 0 raised its failure.
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    assert_eq!(*identified.lock().unwrap(), vec![0]);

    let error = tokio::time::timeout(Duration::from_secs(10), supervisor.wait())
        .await
        .expect("the wait finishes")
        .unwrap_err();
    assert!(error.to_string().contains("4004"), "{error}");
    assert_eq!(*identified.lock().unwrap(), vec![0]);
    server.abort();
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn a_blocking_overload_hook_does_not_stall_internal_processing() {
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = std::sync::Mutex::new(release_rx);
    let (hooked_tx, mut hooked_rx) = mpsc::unbounded_channel();
    let hook: super::InteractionOverloadHook = Arc::new(move |_overloaded| {
        let _ = hooked_tx.send(());
        // Blocks its thread until the test releases it.
        let _ = release_rx.lock().unwrap().recv();
    });
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let context = pipeline_test_context((0, 1));
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LaneHandler {
            started: started_tx,
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            gated: vec!["slow"],
        }),
        context.clone(),
        None,
        super::DispatchConfig {
            interaction_queue_capacity: 1,
            max_concurrent_interactions: 1,
            interaction_overload: Some(hook),
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    ingress.push(interaction_dispatch("slow"));
    assert_eq!(next_started(&mut started_rx).await, "slow");
    // "waiting" takes the dispatcher's hand, "queued" the queue slot, and
    // "overflow" goes to the hook, which then blocks.
    for id in ["waiting", "queued", "overflow"] {
        ingress.push(interaction_dispatch(id));
    }
    tokio::time::timeout(Duration::from_secs(5), hooked_rx.recv())
        .await
        .expect("the hook ran")
        .unwrap();

    // Internal processing continues while the hook is blocked.
    ingress.push(message_create_dispatch("7", "after"));
    wait_for_cached_message(&context.cache, "7").await;

    for _ in 0..4 {
        let _ = release_tx.send(());
    }
    drop(release_tx);
    drop(ingress);
    // The stuck "slow" handler is aborted by the shutdown timeout; the
    // overload hook thread must still finish.
    let _ = pipeline.shutdown(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn an_expired_interaction_is_not_admitted_even_when_a_slot_frees_up() {
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let overloads: OverloadLog = Arc::default();
    let pipeline = super::spawn_event_pipeline(
        Arc::new(LaneHandler {
            started: started_tx,
            gate: Arc::clone(&gate),
            gated: vec!["holder"],
        }),
        pipeline_test_context((0, 1)),
        #[cfg(feature = "cache")]
        None,
        super::DispatchConfig {
            max_concurrent_interactions: 1,
            interaction_admission_timeout: Duration::from_millis(200),
            interaction_overload: Some(recording_overload_hook(&overloads)),
            ..super::DispatchConfig::default()
        },
    );
    let ingress = pipeline.ingress();
    ingress.push(interaction_dispatch("holder"));
    assert_eq!(next_started(&mut started_rx).await, "holder");
    ingress.push(interaction_dispatch("late"));
    tokio::task::yield_now().await;

    // Free the slot, then keep this current-thread runtime busy past the
    // deadline so the dispatcher next runs with both the slot and the
    // deadline ready.
    gate.add_permits(1);
    std::thread::sleep(std::time::Duration::from_millis(400));
    tokio::time::timeout(Duration::from_secs(5), async {
        while overloads.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the late interaction reached the hook");
    let overloads = overloads.lock().unwrap().clone();
    assert_eq!(overloads[0].0, "late");
    assert_eq!(
        overloads[0].1,
        super::InteractionOverloadReason::AdmissionTimeout
    );
    assert!(
        started_rx.try_recv().is_err(),
        "the expired interaction must not reach the handler"
    );
    drop(ingress);
    pipeline.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[cfg(feature = "collectors")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subscription_never_misses_the_last_event_published_before_the_hub_closes() {
    for round in 0..500 {
        let hub = crate::collector::CollectorHub::with_capacity(4);
        let mut subscription = hub.subscribe();
        let reader = tokio::spawn(async move {
            let first = subscription.recv().await;
            let second = subscription.recv().await;
            (first.is_ok(), second.is_err())
        });
        let publisher = std::thread::spawn(move || {
            hub.publish(Arc::new(decode_event("LAST", json!({})).unwrap()));
            drop(hub);
        });
        publisher.join().unwrap();
        let (got_event, then_closed) = reader.await.unwrap();
        assert!(
            got_event && then_closed,
            "round {round}: the final event was skipped when the hub closed"
        );
    }
}

#[cfg(feature = "sharding")]
#[tokio::test]
async fn dropping_an_unpolled_wait_future_aborts_the_shards() {
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = TaskDropFlag(Arc::clone(&dropped));
    let supervisor = supervisor_with(
        vec![(
            0,
            tokio::spawn(async move {
                let _flag = flag;
                std::future::pending::<()>().await;
                Ok(())
            }),
        )],
        None,
        None,
    );
    let wait = supervisor.wait();
    drop(wait);
    wait_for_flag(&dropped, "an unpolled wait future still owns its shards").await;
}

// ---------------------------------------------------------------------------
// Review round 4: store-wide epochs, recovery boundaries, and shutdown.
// ---------------------------------------------------------------------------

#[cfg(feature = "cache")]
fn put_message_write(id: &str) -> super::BackendWrite {
    super::BackendWrite::PutMessage(Arc::new(Message {
        id: named_id(id),
        channel_id: test_id(10),
        ..Message::fixture()
    }))
}

#[cfg(feature = "cache")]
async fn store_has_message(store: &crate::cache::CacheHandle, id: &str) -> bool {
    store.message(test_id(10), named_id(id)).await.is_some()
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn recovery_discards_writes_admitted_before_it_instead_of_replaying_them_after_the_clear() {
    let store = crate::cache::CacheHandle::new();
    // One clear permit: the claim passes, the recovery clear waits.
    let backend = Arc::new(DelayedStore::with_clear_permits(
        &store,
        tokio::sync::Semaphore::MAX_PERMITS,
        1,
    ));
    backend.fail_put.lock().unwrap().insert(named_id("a"));
    let clear_gate = Arc::clone(&backend.clear_gate);
    let (forwarder, _worker) =
        super::CacheBackendForwarder::spawn(backend, 16, Duration::from_secs(5));
    let health = forwarder.health_handle();
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;

    // A fails; B was admitted before the failure was noticed.
    forwarder.forward((0, 1), put_message_write("a"));
    forwarder.forward((0, 1), put_message_write("b"));
    tokio::time::timeout(Duration::from_secs(5), async {
        while health.health().pending_resync_shards.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("A's failure started recovery");
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    // B's delete arrives while the recovery clear is blocked.
    forwarder.forward(
        (0, 1),
        super::BackendWrite::DeleteMessages {
            channel_id: test_id(10),
            message_ids: vec![named_id("b")],
        },
    );

    clear_gate.add_permits(1);
    forwarder.flush().await;
    let healed = health.health();
    assert!(healed.healthy, "{healed:?}");
    assert!(
        !store_has_message(&store, "b").await,
        "B ran after the clear although its delete was discarded during recovery"
    );
    assert_eq!(healed.quarantined_writes, 2, "B and its delete");
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn a_new_shard_layout_claims_the_store_and_old_layout_writes_cannot_touch_it() {
    let store = crate::cache::CacheHandle::new();
    let member_write = |guild: u64, user: &str| super::BackendWrite::PutMember {
        guild_id: test_id(guild),
        user_id: named_id(user),
        member: Arc::new(Member::default()),
    };
    // Guild on shard 1 of 2 in the new layout.
    let shard1_guild = 1_u64 << 22;

    // A single-shard client mirrors guild data.
    let (old_client, _old_worker) = super::CacheBackendForwarder::spawn(
        Arc::new(DelayedStore::new(
            &store,
            tokio::sync::Semaphore::MAX_PERMITS,
        )),
        16,
        Duration::from_secs(5),
    );
    old_client.forward((0, 1), super::BackendWrite::ClearShard);
    old_client.forward((0, 1), member_write(shard1_guild, "old-member"));
    old_client.forward((0, 1), put_message_write("old"));
    old_client.flush().await;

    // A two-shard client starts. Only shard 0's READY has arrived, but its
    // first clear claims the whole store, so the old layout's shard-1 data
    // does not survive.
    let (new_client, _new_worker) = super::CacheBackendForwarder::spawn(
        Arc::new(DelayedStore::new(
            &store,
            tokio::sync::Semaphore::MAX_PERMITS,
        )),
        16,
        Duration::from_secs(5),
    );
    new_client.forward((0, 2), super::BackendWrite::ClearShard);
    new_client.forward((0, 2), put_message_write("new"));
    new_client.forward((1, 2), member_write(shard1_guild, "new-member"));
    new_client.flush().await;
    let shard1 = test_id(shard1_guild);
    assert!(store.member(shard1, named_id("old-member")).await.is_none());
    assert!(!store_has_message(&store, "old").await);

    // The old layout's writer can neither insert stale data nor delete
    // new-layout data.
    old_client.forward((0, 1), put_message_write("stale"));
    old_client.forward(
        (0, 1),
        super::BackendWrite::DeleteMessages {
            channel_id: test_id(10),
            message_ids: vec![named_id("new")],
        },
    );
    old_client.forward(
        (0, 1),
        super::BackendWrite::DeleteMember {
            guild_id: shard1,
            user_id: named_id("new-member"),
        },
    );
    old_client.flush().await;
    assert!(!store_has_message(&store, "stale").await);
    assert!(store_has_message(&store, "new").await);
    assert!(store.member(shard1, named_id("new-member")).await.is_some());
}

#[cfg(feature = "cache")]
#[tokio::test(start_paused = true)]
async fn worker_shutdown_names_shards_whose_recovery_it_could_not_finish() {
    let recorder = Arc::new(RecordingBackend {
        fail_put_message: true,
        ..RecordingBackend::default()
    });
    // The drain bound is shorter than the first retry delay (500 ms).
    let (forwarder, worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_millis(300));
    let health = forwarder.health_handle();
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;
    recorder
        .fail_clear_shard_cache
        .store(true, std::sync::atomic::Ordering::SeqCst);
    forwarder.forward((0, 1), put_message_write("1"));
    forwarder.flush().await;
    assert_eq!(health.health().pending_resync_shards, vec![(0, 1)]);

    drop(forwarder);
    let error = worker
        .shutdown(Duration::from_millis(300))
        .await
        .expect_err("unresolved recovery is not a clean shutdown");
    assert!(error.contains("[(0, 1)]"), "{error}");
    assert_eq!(health.health().pending_resync_shards, vec![(0, 1)]);
}

#[cfg(feature = "cache")]
#[tokio::test(start_paused = true)]
async fn worker_shutdown_finishes_pending_recovery_within_its_bound() {
    let recorder = Arc::new(RecordingBackend {
        fail_put_message: true,
        ..RecordingBackend::default()
    });
    let (forwarder, worker) =
        super::CacheBackendForwarder::spawn(recorder.clone(), 16, Duration::from_secs(5));
    let health = forwarder.health_handle();
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;
    recorder
        .fail_clear_shard_cache
        .store(true, std::sync::atomic::Ordering::SeqCst);
    forwarder.forward((0, 1), put_message_write("1"));
    forwarder.flush().await;
    assert_eq!(health.health().pending_resync_shards, vec![(0, 1)]);

    // The store recovers while the client is shutting down: the worker keeps
    // retrying after its queue closed instead of abandoning the shard.
    recorder
        .fail_clear_shard_cache
        .store(false, std::sync::atomic::Ordering::SeqCst);
    drop(forwarder);
    worker.shutdown(Duration::from_secs(5)).await.unwrap();
    let healed = health.health();
    assert!(healed.pending_resync_shards.is_empty());
    assert_eq!(healed.resyncs, 1);
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn a_committed_clear_whose_response_was_lost_does_not_supersede_the_client() {
    let store = crate::cache::CacheHandle::new();
    let backend = Arc::new(DelayedStore::new(
        &store,
        tokio::sync::Semaphore::MAX_PERMITS,
    ));
    let (forwarder, worker) =
        super::CacheBackendForwarder::spawn(Arc::clone(&backend) as _, 16, Duration::from_secs(5));
    let health = forwarder.health_handle();
    let lose_next_clear_response = || {
        backend
            .lose_clear_responses
            .store(1, std::sync::atomic::Ordering::SeqCst);
    };

    // The claiming full clear commits, but its response is lost.
    lose_next_clear_response();
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;
    let after_claim = health.health();
    assert!(
        after_claim.healthy && !after_claim.superseded,
        "the retried claim was recognized as this client's own commit: {after_claim:?}"
    );
    forwarder.forward((0, 1), put_message_write("1"));
    forwarder.flush().await;
    assert!(store_has_message(&store, "1").await);

    // A shard clear (the shard reconnecting) commits, and its response is
    // lost too.
    lose_next_clear_response();
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;
    let after_shard_clear = health.health();
    assert!(
        after_shard_clear.healthy && !after_shard_clear.superseded,
        "{after_shard_clear:?}"
    );
    assert!(
        !store_has_message(&store, "1").await,
        "the committed clear took effect"
    );
    assert_eq!(after_shard_clear.failed_writes, 2, "the two lost responses");
    assert_eq!(after_shard_clear.resyncs, 2);

    // Mirroring continues under the epoch the store actually holds.
    forwarder.forward((0, 1), put_message_write("2"));
    forwarder.flush().await;
    assert!(store_has_message(&store, "2").await);
    drop(forwarder);
    worker.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[cfg(feature = "cache")]
#[tokio::test]
async fn a_lost_rejection_of_the_initial_claim_is_epoch_discovery_not_a_takeover() {
    // A store left at epoch 1 by an earlier (stopped) client.
    let store = crate::cache::CacheHandle::new();
    let earlier = crate::cache::CacheClearId {
        client: 7,
        sequence: 0,
    };
    assert_eq!(
        crate::cache::CacheBackend::clear_cache(&store, 0, earlier)
            .await
            .unwrap(),
        crate::cache::CacheClear::Applied(1)
    );
    crate::cache::CacheBackend::put_message(
        &store,
        1,
        Arc::new(Message {
            id: named_id("left-over"),
            channel_id: test_id(10),
            ..Message::fixture()
        }),
    )
    .await
    .unwrap();

    // The new client's claim expects 0; the store's Rejected(1) answer is
    // lost, and the in-doubt retry gets Rejected(1) again.
    let backend = Arc::new(DelayedStore::new(
        &store,
        tokio::sync::Semaphore::MAX_PERMITS,
    ));
    backend
        .lose_clear_responses
        .store(1, std::sync::atomic::Ordering::SeqCst);
    let (forwarder, worker) =
        super::CacheBackendForwarder::spawn(Arc::clone(&backend) as _, 16, Duration::from_secs(5));
    let health = forwarder.health_handle();
    forwarder.forward((0, 1), super::BackendWrite::ClearShard);
    forwarder.flush().await;
    let after_claim = health.health();
    assert!(
        after_claim.healthy && !after_claim.superseded,
        "a rejection before the first applied clear only reports the epoch: {after_claim:?}"
    );
    assert!(
        !store_has_message(&store, "left-over").await,
        "the claim applied after discovering the epoch"
    );

    forwarder.forward((0, 1), put_message_write("mine"));
    forwarder.flush().await;
    assert!(store_has_message(&store, "mine").await);
    drop(forwarder);
    worker.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[test]
fn client_builder_identify_gate_reaches_the_connection_config() {
    struct NeverGate;
    impl crate::ws::IdentifyGate for NeverGate {
        fn acquire(
            &self,
            _shard_id: u32,
            _shard_count: u32,
        ) -> crate::ws::IdentifyPermitFuture<'_> {
            Box::pin(std::future::pending())
        }
    }

    let builder =
        super::Client::builder("token", Intents::from_bits(0)).identify_gate(Arc::new(NeverGate));
    assert!(builder.gateway_config.identify_gate_ref().is_some());
}

/// How the context of [`context_in_mock_voice_call`] came to track the call.
#[cfg(feature = "voice")]
#[derive(Clone, Copy, Debug)]
enum MockVoiceJoin {
    /// `join_voice`, then the bot's voice state, then the server update.
    StateFirst,
    /// `join_voice`, then the server update, then the bot's voice state.
    ServerFirst,
    /// The server update, then the bot's voice state, with no `join_voice`
    /// on this context (the request went out another way).
    ServerFirstUntracked,
}

/// A context whose tracked voice state points at a mock voice gateway:
/// guild 1, channel and user of the mock DAVE call.
#[cfg(feature = "voice")]
async fn context_in_mock_voice_call(endpoint: String, join: MockVoiceJoin) -> super::Context {
    use crate::voice_runtime::test_call::{BOT, CHANNEL};

    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let (command_tx, _command_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);
    super::write_gateway_commands(&context.gateway_commands).insert(
        0,
        ShardMessenger {
            shard_id: 0,
            command_tx,
        },
    );
    let state = Event::from_kind(
        "VOICE_STATE_UPDATE",
        EventKind::VoiceStateUpdate(Box::new(VoiceState {
            guild_id: Some(test_id(1)),
            channel_id: Some(test_id(CHANNEL)),
            user_id: Some(test_id(BOT)),
            session_id: Some("session".to_string()),
            ..VoiceState::default()
        })),
    );
    let server = Event::from_kind(
        "VOICE_SERVER_UPDATE",
        EventKind::VoiceServerUpdate(Box::new(VoiceServerUpdate {
            guild_id: test_id(1),
            token: "token".to_string(),
            endpoint: Some(endpoint),
        })),
    );
    let events = match join {
        MockVoiceJoin::StateFirst => [state, server],
        MockVoiceJoin::ServerFirst | MockVoiceJoin::ServerFirstUntracked => [server, state],
    };
    if !matches!(join, MockVoiceJoin::ServerFirstUntracked) {
        context
            .join_voice(test_id(1), test_id(CHANNEL), false, true)
            .await
            .unwrap();
    }
    for event in events {
        super::apply_voice_updates(&context.voice(), &event).await;
    }
    context
}

/// `Context::connect_voice_runtime` keeps 3.0.0's behaviour: no DAVE session
/// of its own, so callers that drive MLS on its handle keep working.
#[cfg(feature = "voice")]
#[tokio::test]
async fn context_connect_voice_runtime_leaves_dave_to_the_caller() {
    use crate::voice_runtime::test_call::{DaveCall, BOT};

    let mut call = DaveCall::with_connector(|endpoint| async move {
        context_in_mock_voice_call(endpoint, MockVoiceJoin::StateFirst)
            .await
            .connect_voice_runtime(test_id(1), test_id(BOT))
            .await
            .unwrap()
    })
    .await;
    assert_eq!(call.identify["d"]["max_dave_protocol_version"], 1);
    assert!(call.handle.is_playable());
    assert!(!call.handle.dave_status().ready);
    let error = call
        .handle
        .send_opus_frame(&[0x78, 1], Duration::from_millis(20))
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("not supported by send_opus_frame"),
        "{error}"
    );
    // No key package went out on the caller's behalf: the first message the
    // gateway sees is the caller's own.
    call.handle
        .set_speaking(crate::voice::VoiceSpeakingFlags::MICROPHONE, 0)
        .unwrap();
    assert_eq!(call.next_json().await["op"], 5);
    call.close().await;
}

/// `connect_voice_runtime_with_dave` connects whichever order the bot's
/// VOICE_STATE_UPDATE and the VOICE_SERVER_UPDATE came in after
/// `join_voice`. A server update that came first used to be dropped (the
/// guild was not tracked yet), so the connection had a session ID but no
/// token or endpoint and connecting failed.
#[cfg(feature = "voice")]
#[tokio::test]
async fn context_connect_voice_runtime_with_dave_runs_the_session() {
    use crate::voice_runtime::test_call::{expect_key_package, DaveCall, BOT};

    for join in [
        MockVoiceJoin::StateFirst,
        MockVoiceJoin::ServerFirst,
        MockVoiceJoin::ServerFirstUntracked,
    ] {
        let mut call = DaveCall::with_connector(|endpoint| async move {
            context_in_mock_voice_call(endpoint, join)
                .await
                .connect_voice_runtime_with_dave(test_id(1), test_id(BOT))
                .await
                .unwrap_or_else(|error| panic!("{join:?}: {error}"))
        })
        .await;
        let key_package = expect_key_package(call.next_binary().await);
        assert!(!call.handle.is_playable(), "{join:?}");
        call.welcome_runtime(&key_package, 5).await;
        assert!(call.handle.dave_status().can_send_audio(), "{join:?}");
        call.close().await;
    }
}

/// `join_voice` tracks the guild along with the request, leaves an already
/// tracked connection alone, and tracks nothing when the request cannot be
/// sent.
#[cfg(feature = "voice")]
#[tokio::test]
async fn context_join_voice_tracks_the_guild_with_the_request() {
    use crate::voice::VoiceConnectionStatus;

    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let guild_id = test_id(1);

    // No messenger: an error, and nothing tracked.
    assert!(context
        .join_voice(guild_id, test_id(2), false, false)
        .await
        .is_err());
    assert!(context.voice().read().await.connection(guild_id).is_none());

    let (command_tx, mut command_rx) = mpsc::channel(GATEWAY_COMMAND_QUEUE_CAPACITY);
    super::write_gateway_commands(&context.gateway_commands).insert(
        0,
        ShardMessenger {
            shard_id: 0,
            command_tx,
        },
    );
    context
        .join_voice(guild_id, test_id(2), true, false)
        .await
        .unwrap();
    assert!(matches!(
        command_rx.try_recv(),
        Ok(GatewayCommand::SendPayload(_))
    ));
    {
        let voice = context.voice();
        let voice = voice.read().await;
        let connection = voice.connection(guild_id).expect("tracked by join_voice");
        assert_eq!(connection.channel_id, test_id(2));
        assert_eq!(connection.status, VoiceConnectionStatus::Connecting);
        assert!(connection.self_mute);
        assert!(voice.player(guild_id).is_some());
        assert_eq!(
            voice
                .runtime_options(guild_id)
                .map(|options| options.channel_id),
            Some(test_id(2))
        );
    }

    // Already tracked (here with a session): a second join leaves it alone;
    // the bot's voice state moves it.
    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(guild_id),
                channel_id: Some(test_id(2)),
                session_id: Some("session".to_string()),
                ..VoiceState::default()
            })),
        ),
    )
    .await;
    context
        .join_voice(guild_id, test_id(3), false, false)
        .await
        .unwrap();
    {
        let voice = context.voice();
        let voice = voice.read().await;
        let connection = voice.connection(guild_id).expect("still tracked");
        assert_eq!(connection.channel_id, test_id(2));
        assert_eq!(connection.session_id.as_deref(), Some("session"));
    }

    // The shard is gone: the request fails and tracks nothing; a server
    // update kept for that guild survives the failed join.
    drop(command_rx);
    let other_guild = test_id(4);
    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "VOICE_SERVER_UPDATE",
            EventKind::VoiceServerUpdate(Box::new(VoiceServerUpdate {
                guild_id: other_guild,
                token: "token".to_string(),
                endpoint: Some("voice.discord.media".to_string()),
            })),
        ),
    )
    .await;
    assert!(context
        .join_voice(other_guild, test_id(5), false, false)
        .await
        .is_err());
    assert!(context
        .voice()
        .read()
        .await
        .connection(other_guild)
        .is_none());
    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(other_guild),
                channel_id: Some(test_id(5)),
                session_id: Some("session".to_string()),
                ..VoiceState::default()
            })),
        ),
    )
    .await;
    assert!(context
        .voice_runtime_config(other_guild, test_id(9))
        .await
        .is_some());
    assert!(context
        .join_voice(guild_id, test_id(3), false, false)
        .await
        .is_err());
    assert!(context.voice().read().await.connection(guild_id).is_some());
}

/// Other members' VOICE_STATE_UPDATEs in the bot's guild used to replace the
/// bot's tracked channel and session ID (join, move) or clear its connection
/// (leave), so `connect_voice_runtime*` authenticated with someone else's
/// session or found no configuration. Only the bot's own (user from READY)
/// now reach the tracked connection.
#[cfg(feature = "voice")]
#[tokio::test]
async fn apply_voice_updates_track_only_the_bots_own_voice_state() {
    let context = super::Context::new(
        Arc::new(DiscordHttpClient::new("token", None)),
        Arc::new(RwLock::new(super::TypeMap::new())),
    );
    let guild_id = test_id(701);
    let bot_id = test_id(702);
    let other_id = test_id(703);
    let state = |user_id, channel_id: Option<u64>, session_id: &str| {
        Event::from_kind(
            "VOICE_STATE_UPDATE",
            EventKind::VoiceStateUpdate(Box::new(VoiceState {
                guild_id: Some(guild_id),
                channel_id: channel_id.map(test_id),
                user_id: Some(user_id),
                session_id: Some(session_id.to_string()),
                ..VoiceState::default()
            })),
        )
    };
    let tracked = || async {
        let voice = context.voice();
        let voice = voice.read().await;
        let connection = voice.connection(guild_id)?;
        Some((connection.channel_id, connection.session_id.clone()))
    };

    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "READY",
            EventKind::Ready(Box::new(ReadyPayload {
                user: User {
                    id: bot_id,
                    username: "bot".to_string(),
                    ..User::fixture()
                },
                session_id: "gateway-session".to_string(),
                application: None,
                resume_gateway_url: None,
            })),
        ),
    )
    .await;
    assert_eq!(context.voice().read().await.current_user(), Some(bot_id));
    super::apply_voice_updates(&context.voice(), &state(bot_id, Some(710), "bot-session")).await;
    super::apply_voice_updates(
        &context.voice(),
        &Event::from_kind(
            "VOICE_SERVER_UPDATE",
            EventKind::VoiceServerUpdate(Box::new(VoiceServerUpdate {
                guild_id,
                token: "voice-token".to_string(),
                endpoint: Some("voice.discord.media".to_string()),
            })),
        ),
    )
    .await;
    let bot_connection = Some((test_id(710), Some("bot-session".to_string())));
    assert_eq!(tracked().await, bot_connection);

    // Another member joins, moves, and leaves: the bot's connection stays.
    for event in [
        state(other_id, Some(710), "other-session"),
        state(other_id, Some(720), "other-session"),
        state(other_id, None, "other-session"),
    ] {
        super::apply_voice_updates(&context.voice(), &event).await;
        assert_eq!(tracked().await, bot_connection);
    }
    let config = context
        .voice_runtime_config(guild_id, bot_id)
        .await
        .expect("the bot's connection is still complete");
    assert_eq!(config.session_id, "bot-session");
    let options = context.voice().read().await.runtime_options(guild_id);
    assert_eq!(
        options.map(|options| options.channel_id),
        Some(test_id(710))
    );

    // The bot's own move and leave still apply.
    super::apply_voice_updates(&context.voice(), &state(bot_id, Some(711), "bot-session")).await;
    assert_eq!(
        tracked().await,
        Some((test_id(711), Some("bot-session".to_string())))
    );
    super::apply_voice_updates(&context.voice(), &state(bot_id, None, "bot-session")).await;
    assert_eq!(tracked().await.and_then(|(_, session)| session), None);
    assert!(context
        .voice_runtime_config(guild_id, bot_id)
        .await
        .is_none());
}

// ---------------------------------------------------------------------------
// Session handoff between processes
// ---------------------------------------------------------------------------

type HandoffSocket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// A local gateway that sends HELLO, reads the client's IDENTIFY or RESUME,
/// and hands the connection and that payload to `script`.
async fn spawn_session_gateway<F, Fut>(script: F) -> (String, tokio::task::JoinHandle<()>)
where
    F: Fn(HandoffSocket, Value) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/", listener.local_addr().unwrap());
    let script = Arc::new(script);
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let script = Arc::clone(&script);
            tokio::spawn(async move {
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let hello = json!({ "op": 10, "d": { "heartbeat_interval": 60_000 } });
                if socket
                    .send(WsMessage::Text(hello.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
                let opening = loop {
                    match socket.next().await {
                        Some(Ok(WsMessage::Text(text))) => {
                            let payload: Value = serde_json::from_str(&text).unwrap();
                            if payload["op"] == json!(2) || payload["op"] == json!(6) {
                                break payload;
                            }
                        }
                        Some(Ok(_)) => {}
                        _ => return,
                    }
                };
                script(socket, opening).await;
            });
        }
    });
    (url, server)
}

async fn send_handoff_dispatch(socket: &mut HandoffSocket, sequence: u64, name: &str, data: Value) {
    use futures_util::SinkExt;
    let payload = json!({ "op": 0, "s": sequence, "t": name, "d": data });
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            payload.to_string().into(),
        ))
        .await
        .unwrap();
}

/// Waits for the client's close frame and returns its code.
async fn client_close_code(socket: &mut HandoffSocket) -> Option<u16> {
    use futures_util::StreamExt;
    while let Some(Ok(message)) = socket.next().await {
        if let tokio_tungstenite::tungstenite::Message::Close(frame) = message {
            return frame.map(|frame| u16::from(frame.code));
        }
    }
    None
}

fn handoff_ready_payload(resume_url: &str) -> Value {
    json!({
        "v": 10,
        "user": { "id": "11", "username": "bot" },
        "session_id": "session-a",
        "resume_gateway_url": resume_url,
        "guilds": [],
        "application": { "id": "12", "flags": 0 }
    })
}

fn handoff_message(id: &str, content: &str) -> Value {
    json!({ "id": id, "channel_id": "6", "content": content })
}

/// Records what reached the handler; a message with content `"slow"` never
/// finishes (the shutdown timeout aborts it).
#[derive(Clone, Default)]
struct HandoffRecorder {
    seen: Arc<std::sync::Mutex<Vec<String>>>,
    progress: Arc<tokio::sync::Notify>,
    application_ids: Arc<std::sync::Mutex<Vec<Option<crate::model::ApplicationId>>>>,
}

impl HandoffRecorder {
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn record(&self, entry: String) {
        self.seen.lock().unwrap().push(entry);
        self.progress.notify_waiters();
    }

    async fn wait_for(&self, entry: &str) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let notified = self.progress.notified();
                if self.seen().iter().any(|seen| seen == entry) {
                    return;
                }
                notified.await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the handler never saw {entry}; saw {:?}", self.seen()));
    }
}

impl super::EventHandler for HandoffRecorder {
    async fn ready(&self, _ctx: super::Context, _ready: &ReadyPayload) {
        self.record("READY".to_string());
    }

    async fn resumed(&self, ctx: super::Context) {
        self.application_ids
            .lock()
            .unwrap()
            .push(ctx.rest().application_id());
        self.record("RESUMED".to_string());
    }

    async fn message_create(&self, _ctx: super::Context, message: Arc<Message>) {
        self.record(message.content.clone());
        if message.content == "slow" {
            std::future::pending::<()>().await;
        }
    }
}

/// Process 1 identifies, hands off while a handler is stuck and two events
/// wait behind it, and process 2 resumes: Discord replays the two events,
/// RESUMED reaches the handler instead of READY, and the second handoff
/// points after RESUMED.
#[tokio::test]
async fn a_handed_off_session_is_resumed_by_the_next_process_with_the_unhandled_events() {
    let (closes_tx, mut closes_rx) = mpsc::unbounded_channel();
    let (resumes_tx, mut resumes_rx) = mpsc::unbounded_channel();
    let url_cell = Arc::new(std::sync::OnceLock::<String>::new());
    let url_for_script = Arc::clone(&url_cell);
    let (url, server) = spawn_session_gateway(move |mut socket, opening| {
        let closes_tx = closes_tx.clone();
        let resumes_tx = resumes_tx.clone();
        let resume_url = url_for_script.get().cloned().unwrap_or_default();
        async move {
            if opening["op"] == json!(2) {
                send_handoff_dispatch(&mut socket, 1, "READY", handoff_ready_payload(&resume_url))
                    .await;
                send_handoff_dispatch(
                    &mut socket,
                    2,
                    "MESSAGE_CREATE",
                    handoff_message("2", "slow"),
                )
                .await;
                send_handoff_dispatch(
                    &mut socket,
                    3,
                    "MESSAGE_CREATE",
                    handoff_message("3", "three"),
                )
                .await;
                send_handoff_dispatch(
                    &mut socket,
                    4,
                    "MESSAGE_CREATE",
                    handoff_message("4", "four"),
                )
                .await;
            } else {
                resumes_tx.send(opening.clone()).unwrap();
                // The replay of everything after the RESUME sequence.
                let after = opening["d"]["seq"].as_u64().unwrap();
                for sequence in after + 1..=4 {
                    let content = if sequence == 3 { "three" } else { "four" };
                    send_handoff_dispatch(
                        &mut socket,
                        sequence,
                        "MESSAGE_CREATE",
                        handoff_message(&sequence.to_string(), content),
                    )
                    .await;
                }
                send_handoff_dispatch(&mut socket, 5, "RESUMED", Value::Null).await;
            }
            closes_tx
                .send(client_close_code(&mut socket).await)
                .unwrap();
        }
    })
    .await;
    url_cell.set(url.clone()).unwrap();

    // Process 1.
    let first = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    let run = tokio::spawn(
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url.clone()))
            .event_handler(first.clone())
            .handler_shutdown_timeout(Duration::from_millis(200))
            .handoff(handoff.clone())
            .start(),
    );
    first.wait_for("slow").await;
    handoff.request();
    assert_eq!(closes_rx.recv().await.unwrap(), Some(4000));
    tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .expect("start returns once the stuck handler was aborted")
        .unwrap()
        .unwrap();
    assert_eq!(first.seen(), vec!["READY", "slow"]);
    let sessions = handoff.take_sessions();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert_eq!(session.session_id(), "session-a");
    assert_eq!(
        session.sequence(),
        2,
        "the last event handed to the handler; 3 and 4 were only queued"
    );
    assert_eq!(session.shard(), (0, 1));
    assert_eq!(session.intents(), crate::gateway_intents::GUILDS);
    assert_eq!(session.application_id(), Some(test_id(12)));
    assert_eq!(session.user_id(), Some(test_id(11)));
    assert!(session.resume_gateway_url().is_some());

    // The snapshot crosses the process boundary as JSON.
    let json = serde_json::to_string(&sessions).unwrap();
    let sessions: Vec<super::GatewaySession> = serde_json::from_str(&json).unwrap();

    // Process 2.
    let second = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    let run = tokio::spawn(
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url))
            .event_handler(second.clone())
            .handoff(handoff.clone())
            .resume_sessions(sessions)
            .start(),
    );
    let resume = tokio::time::timeout(Duration::from_secs(10), resumes_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resume["d"]["session_id"], json!("session-a"));
    assert_eq!(resume["d"]["seq"], json!(2));
    second.wait_for("RESUMED").await;
    handoff.request();
    assert_eq!(closes_rx.recv().await.unwrap(), Some(4000));
    tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        second.seen(),
        vec!["three", "four", "RESUMED"],
        "the replayed events arrive, READY does not"
    );
    assert_eq!(
        *second.application_ids.lock().unwrap(),
        vec![Some(test_id(12))],
        "the application id comes from the session"
    );
    let sessions = handoff.take_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_id(), "session-a");
    assert_eq!(sessions[0].sequence(), 5);
    assert_eq!(
        sessions[0].user_id(),
        Some(test_id(11)),
        "carried over from the first READY"
    );
    server.abort();
}

/// Three processes, two of which stop without notice (their tasks are
/// aborted: the connection ends with no close frame, as when a process is
/// killed). Each next process resumes from the last checkpoint:
///
/// - process 1 stops while a handler is stuck and one event waits behind it:
///   the waiting event is replayed, the handled ones are not;
/// - process 2 handles one more event after its checkpoint and stops: that
///   event is delivered again to process 3 (at least once).
#[tokio::test]
async fn a_process_that_stops_without_notice_is_resumed_from_its_last_checkpoint() {
    let (closes_tx, mut closes_rx) = mpsc::unbounded_channel();
    let (resumes_tx, mut resumes_rx) = mpsc::unbounded_channel();
    // Lets the script send sequence 6 once the test has taken process 2's
    // checkpoint.
    let after_checkpoint = Arc::new(tokio::sync::Notify::new());
    let url_cell = Arc::new(std::sync::OnceLock::<String>::new());
    let url_for_script = Arc::clone(&url_cell);
    let script_gate = Arc::clone(&after_checkpoint);
    let (url, server) = spawn_session_gateway(move |mut socket, opening| {
        let closes_tx = closes_tx.clone();
        let resumes_tx = resumes_tx.clone();
        let after_checkpoint = Arc::clone(&script_gate);
        let resume_url = url_for_script.get().cloned().unwrap_or_default();
        async move {
            if opening["op"] == json!(2) {
                send_handoff_dispatch(&mut socket, 1, "READY", handoff_ready_payload(&resume_url))
                    .await;
                for (sequence, content) in [(2, "two"), (3, "slow"), (4, "four")] {
                    send_handoff_dispatch(
                        &mut socket,
                        sequence,
                        "MESSAGE_CREATE",
                        handoff_message(&sequence.to_string(), content),
                    )
                    .await;
                }
            } else {
                resumes_tx.send(opening.clone()).unwrap();
                match opening["d"]["seq"].as_u64().unwrap() {
                    // Process 2: the event process 1 never handed out, then
                    // one more after the test took the checkpoint.
                    3 => {
                        send_handoff_dispatch(
                            &mut socket,
                            4,
                            "MESSAGE_CREATE",
                            handoff_message("4", "four"),
                        )
                        .await;
                        send_handoff_dispatch(&mut socket, 5, "RESUMED", Value::Null).await;
                        after_checkpoint.notified().await;
                        send_handoff_dispatch(
                            &mut socket,
                            6,
                            "MESSAGE_CREATE",
                            handoff_message("6", "six"),
                        )
                        .await;
                    }
                    // Process 3: everything after process 2's checkpoint.
                    5 => {
                        send_handoff_dispatch(
                            &mut socket,
                            6,
                            "MESSAGE_CREATE",
                            handoff_message("6", "six"),
                        )
                        .await;
                        send_handoff_dispatch(&mut socket, 7, "RESUMED", Value::Null).await;
                    }
                    other => panic!("unexpected RESUME at sequence {other}"),
                }
            }
            closes_tx
                .send(client_close_code(&mut socket).await)
                .unwrap();
        }
    })
    .await;
    url_cell.set(url.clone()).unwrap();
    let client = |recorder: &HandoffRecorder, handoff: &super::GatewayHandoff| {
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url.clone()))
            .event_handler(recorder.clone())
            .handoff(handoff.clone())
    };
    // What the next process is given: the checkpoint as it crosses the
    // process boundary.
    let stored = |handoff: &super::GatewayHandoff| -> Vec<super::GatewaySession> {
        serde_json::from_str(&serde_json::to_string(&handoff.checkpoint()).unwrap()).unwrap()
    };

    // Process 1.
    let first = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    assert!(
        handoff.checkpoint().is_empty(),
        "nothing before the client starts"
    );
    let run = tokio::spawn(client(&first, &handoff).start());
    first.wait_for("slow").await;
    let checkpoint = stored(&handoff);
    assert_eq!(checkpoint.len(), 1);
    assert_eq!(checkpoint[0].session_id(), "session-a");
    assert_eq!(
        checkpoint[0].sequence(),
        3,
        "the last event handed to the handler; 4 waits behind the stuck call"
    );
    assert_eq!(checkpoint[0].shard(), (0, 1));
    assert_eq!(checkpoint[0].application_id(), Some(test_id(12)));
    assert_eq!(checkpoint[0].user_id(), Some(test_id(11)));
    assert!(checkpoint[0].resume_gateway_url().is_some());
    assert!(
        !handoff.is_requested(),
        "a checkpoint asks nothing of the client"
    );
    run.abort();
    assert_eq!(
        closes_rx.recv().await.unwrap(),
        None,
        "no close frame: Discord keeps the session"
    );
    assert_eq!(first.seen(), vec!["READY", "two", "slow"]);

    // Process 2.
    let second = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    let run = tokio::spawn(
        client(&second, &handoff)
            .resume_sessions(checkpoint.clone())
            .start(),
    );
    let resume = tokio::time::timeout(Duration::from_secs(10), resumes_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resume["d"]["session_id"], json!("session-a"));
    assert_eq!(resume["d"]["seq"], json!(3));
    second.wait_for("RESUMED").await;
    let checkpoint = stored(&handoff);
    assert_eq!(checkpoint.len(), 1);
    assert_eq!(checkpoint[0].session_id(), "session-a");
    assert_eq!(checkpoint[0].sequence(), 5);
    assert_eq!(
        checkpoint[0].user_id(),
        Some(test_id(11)),
        "carried over from the first READY"
    );
    after_checkpoint.notify_one();
    second.wait_for("six").await;
    run.abort();
    assert_eq!(closes_rx.recv().await.unwrap(), None);
    assert_eq!(
        second.seen(),
        vec!["four", "RESUMED", "six"],
        "four was replayed; two and slow were handed out before the checkpoint"
    );

    // Process 3, from the checkpoint taken before `six`.
    let third = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    let run = tokio::spawn(client(&third, &handoff).resume_sessions(checkpoint).start());
    let resume = tokio::time::timeout(Duration::from_secs(10), resumes_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resume["d"]["seq"], json!(5));
    third.wait_for("RESUMED").await;
    assert_eq!(
        third.seen(),
        vec!["six", "RESUMED"],
        "handled by process 2 after its checkpoint, so delivered again"
    );

    // A handoff still works on a client that was checkpointed, and records
    // the same session a checkpoint reports.
    assert_eq!(stored(&handoff)[0].sequence(), 7);
    handoff.request();
    assert_eq!(closes_rx.recv().await.unwrap(), Some(4000));
    tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        handoff.checkpoint().is_empty(),
        "a stopped shard is no longer checkpointed"
    );
    let sessions = handoff.take_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_id(), "session-a");
    assert_eq!(sessions[0].sequence(), 7);
    server.abort();
}

/// A shard that is between sessions (Discord refused the RESUME and the
/// shard identifies again) is not checkpointed with the session it lost.
#[tokio::test]
async fn a_session_discord_ended_leaves_the_checkpoint_until_the_next_ready_is_handled() {
    let (openings_tx, mut openings_rx) = mpsc::unbounded_channel();
    let ready_gate = Arc::new(tokio::sync::Notify::new());
    let script_gate = Arc::clone(&ready_gate);
    let (url, server) = spawn_session_gateway(move |mut socket, opening| {
        let openings_tx = openings_tx.clone();
        let ready_gate = Arc::clone(&script_gate);
        async move {
            use futures_util::SinkExt;
            openings_tx.send(opening["op"].clone()).unwrap();
            if opening["op"] == json!(6) {
                // INVALID_SESSION, not resumable.
                let invalid = json!({ "op": 9, "d": false });
                socket
                    .send(tokio_tungstenite::tungstenite::Message::Text(
                        invalid.to_string().into(),
                    ))
                    .await
                    .unwrap();
            } else {
                ready_gate.notified().await;
                send_handoff_dispatch(&mut socket, 1, "READY", fake_handoff_ready()).await;
            }
            client_close_code(&mut socket).await;
        }
    })
    .await;
    let recorder = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    let inherited = super::GatewaySession::for_test("session-old", 40, Some(&url), (0, 1), 1);
    let run = tokio::spawn(
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url))
            .event_handler(recorder.clone())
            .handoff(handoff.clone())
            .resume_sessions([inherited.clone()])
            .start(),
    );
    assert_eq!(openings_rx.recv().await.unwrap(), json!(6), "RESUME first");
    // The shard waits two seconds after INVALID_SESSION and then identifies.
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(15), openings_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        json!(2),
        "IDENTIFY after the refusal"
    );
    assert!(
        handoff.checkpoint().is_empty(),
        "the refused session is gone and the new one has no READY yet"
    );
    ready_gate.notify_one();
    recorder.wait_for("READY").await;
    let checkpoint = handoff.checkpoint();
    assert_eq!(checkpoint.len(), 1);
    assert_eq!(checkpoint[0].session_id(), "session");
    assert_eq!(checkpoint[0].sequence(), 1);
    run.abort();
    server.abort();
}

/// A session opened with other intents (or for another shard layout) is not
/// resumed: the shard identifies and READY follows.
#[tokio::test]
async fn a_session_that_does_not_match_the_client_is_identified_instead() {
    let (openings_tx, mut openings_rx) = mpsc::unbounded_channel();
    let (url, server) = spawn_session_gateway(move |mut socket, opening| {
        let openings_tx = openings_tx.clone();
        async move {
            openings_tx.send(opening["op"].clone()).unwrap();
            send_handoff_dispatch(&mut socket, 1, "READY", fake_handoff_ready()).await;
            client_close_code(&mut socket).await;
        }
    })
    .await;
    let recorder = HandoffRecorder::default();
    let handoff = super::GatewayHandoff::new();
    let other_intents = super::GatewaySession::for_test(
        "session-old",
        40,
        Some(&url),
        (0, 1),
        crate::gateway_intents::GUILDS.bits() | crate::gateway_intents::GUILD_MEMBERS.bits(),
    );
    let other_layout = super::GatewaySession::for_test("session-old", 40, Some(&url), (0, 2), 1);
    let run = tokio::spawn(
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url))
            .event_handler(recorder.clone())
            .handoff(handoff.clone())
            .resume_sessions([other_intents, other_layout])
            .start(),
    );
    recorder.wait_for("READY").await;
    assert_eq!(
        openings_rx.recv().await.unwrap(),
        json!(2),
        "IDENTIFY, not RESUME"
    );
    handoff.request();
    tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let sessions = handoff.take_sessions();
    assert_eq!(sessions[0].session_id(), "session");
    assert_eq!(sessions[0].sequence(), 1);
    server.abort();
}

fn fake_handoff_ready() -> Value {
    json!({
        "v": 10,
        "user": { "id": "1", "username": "bot" },
        "session_id": "session",
        "guilds": [],
        "application": { "id": "1", "flags": 0 }
    })
}

/// A handoff before the shard has a session closes like a shutdown and
/// records nothing (the ledger tests cover a READY that was read but not
/// yet handed to the handler).
#[tokio::test]
async fn a_handoff_before_the_shard_has_a_session_records_none() {
    let (url, server) = spawn_session_gateway(move |mut socket, _opening| async move {
        client_close_code(&mut socket).await;
    })
    .await;
    let handoff = super::GatewayHandoff::new();
    // Requested before the client even starts: the first connection
    // identifies, then closes like a shutdown.
    handoff.request();
    tokio::time::timeout(
        Duration::from_secs(10),
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url))
            .event_handler(NoopEventHandler)
            .handoff(handoff.clone())
            .start(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(handoff.take_sessions().is_empty());
    server.abort();
}

/// In-process shards: a shard with a handed-off session resumes at once,
/// even with no session starts left and while the other shard waits for the
/// budget; the handoff then ends that wait, and only the resumed shard
/// records a session.
#[cfg(feature = "sharding")]
#[tokio::test]
async fn a_resuming_shard_skips_the_identify_budget_and_a_waiting_shard_stops_on_handoff() {
    let (openings_tx, mut openings_rx) = mpsc::unbounded_channel();
    let (url, server) = spawn_session_gateway(move |mut socket, opening| {
        let openings_tx = openings_tx.clone();
        async move {
            openings_tx.send(opening.clone()).unwrap();
            if opening["op"] == json!(6) {
                send_handoff_dispatch(&mut socket, 8, "RESUMED", Value::Null).await;
            }
            client_close_code(&mut socket).await;
        }
    })
    .await;
    let handoff = super::GatewayHandoff::new();
    let recorder = HandoffRecorder::default();
    let mut sessions = std::collections::BTreeMap::new();
    sessions.insert(
        1,
        super::GatewaySession::for_test("session-shard-1", 7, Some(&url), (1, 2), 0),
    );
    let supervisor = super::spawn_shard_supervisor(super::SpawnShardSupervisorConfig {
        token: "token".to_string(),
        intents: 0,
        handler: Arc::new(recorder.clone()),
        runtime: super::SharedRuntime::new(
            "token",
            None,
            super::TypeMap::new(),
            CacheConfig::default(),
            None,
        )
        .with_handoff(Some(handoff.clone())),
        gateway_config: crate::ws::GatewayConnectionConfig::new(url),
        total_shards: 2,
        boot_window_size: 1,
        boot_delay: Duration::from_secs(60),
        session_start_limit: Some(SessionStartLimit {
            total: 1000,
            remaining: 0,
            reset_after: 60_000,
            max_concurrency: 1,
        }),
        budget_refresher: None,
        presence: None,
        dispatch: super::DispatchConfig {
            shutdown_timeout: Duration::from_millis(200),
            ..super::DispatchConfig::default()
        },
        sessions,
        background: None,
    })
    .await
    .unwrap();

    let opening = tokio::time::timeout(Duration::from_secs(5), openings_rx.recv())
        .await
        .expect("the resuming shard connects without waiting for the budget")
        .unwrap();
    assert_eq!(opening["op"], json!(6));
    assert_eq!(opening["d"]["seq"], json!(7));
    recorder.wait_for("RESUMED").await;

    handoff.request();
    tokio::time::timeout(Duration::from_secs(10), supervisor.wait())
        .await
        .expect("the shard waiting for an IDENTIFY permit stops on the handoff")
        .unwrap();
    assert!(
        openings_rx.try_recv().is_err(),
        "shard 0 never identified (no budget)"
    );
    let sessions = handoff.take_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].shard(), (1, 2));
    assert_eq!(sessions[0].sequence(), 8);
    server.abort();
}

/// A shard still queued for a later identify wave stops on a handoff
/// instead of connecting.
#[cfg(feature = "sharding")]
#[tokio::test]
async fn a_shard_queued_for_a_later_identify_wave_stops_on_handoff() {
    let (url, server) = spawn_session_gateway(move |mut socket, _opening| async move {
        send_handoff_dispatch(&mut socket, 1, "READY", fake_handoff_ready()).await;
        client_close_code(&mut socket).await;
    })
    .await;
    let handoff = super::GatewayHandoff::new();
    let recorder = HandoffRecorder::default();
    let supervisor = super::spawn_shard_supervisor(super::SpawnShardSupervisorConfig {
        token: "token".to_string(),
        intents: 0,
        handler: Arc::new(recorder.clone()),
        runtime: super::SharedRuntime::new(
            "token",
            None,
            super::TypeMap::new(),
            CacheConfig::default(),
            None,
        )
        .with_handoff(Some(handoff.clone())),
        gateway_config: crate::ws::GatewayConnectionConfig::new(url),
        total_shards: 2,
        boot_window_size: 1,
        boot_delay: Duration::from_secs(60),
        session_start_limit: None,
        budget_refresher: None,
        presence: None,
        dispatch: super::DispatchConfig {
            shutdown_timeout: Duration::from_millis(200),
            ..super::DispatchConfig::default()
        },
        sessions: Default::default(),
        background: None,
    })
    .await
    .unwrap();
    recorder.wait_for("READY").await;
    handoff.request();
    tokio::time::timeout(Duration::from_secs(10), supervisor.wait())
        .await
        .expect("the queued shard does not wait for its wave")
        .unwrap();
    let sessions = handoff.take_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].shard(), (0, 2));
    server.abort();
}

/// Regression (review of f76ee19): a resumed connection that upgrades but
/// never sends HELLO had no setup deadline and did not read the control
/// channel, so `GatewayHandoff::request()` never completed. The session is
/// now handed back unchanged.
#[tokio::test]
async fn a_handoff_while_a_resume_waits_for_hello_hands_the_session_back() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/", listener.local_addr().unwrap());
    let (upgraded_tx, upgraded_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let _socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        upgraded_tx.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let handoff = super::GatewayHandoff::new();
    let session = super::GatewaySession::for_test(
        "session-silent",
        77,
        Some(&url),
        (0, 1),
        crate::gateway_intents::GUILDS.bits(),
    )
    .with_application_id(test_id(12));
    let run = tokio::spawn(
        super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url))
            .event_handler(NoopEventHandler)
            .handoff(handoff.clone())
            .resume_sessions([session])
            .start(),
    );
    upgraded_rx.await.unwrap();
    handoff.request();
    tokio::time::timeout(Duration::from_secs(5), run)
        .await
        .expect("the request is served while the connection waits for HELLO")
        .unwrap()
        .unwrap();
    let sessions = handoff.take_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_id(), "session-silent");
    assert_eq!(sessions[0].sequence(), 77, "nothing was resumed or handled");
    assert_eq!(sessions[0].application_id(), Some(test_id(12)));
    server.abort();
}

/// Records the client's application id each time READY reaches the handler.
#[derive(Clone, Default)]
struct ApplicationIdProbe {
    seen: Arc<std::sync::Mutex<Vec<Option<crate::model::ApplicationId>>>>,
    ready: Arc<tokio::sync::Notify>,
}

impl super::EventHandler for ApplicationIdProbe {
    async fn ready(&self, ctx: super::Context, _ready: &ReadyPayload) {
        self.seen.lock().unwrap().push(ctx.rest().application_id());
        self.ready.notify_one();
    }
}

/// Regression (review of f76ee19): after a session from a snapshot could
/// not be resumed, the READY processor only filled an application id that
/// was absent, so REST routes kept the rejected snapshot's application. A
/// snapshot's id is now provisional and gives way to the fresh READY's; an
/// id set on the builder still wins.
#[tokio::test]
async fn a_rejected_sessions_application_id_gives_way_to_the_fresh_ready() {
    let (url, server) = spawn_session_gateway(move |mut socket, opening| async move {
        use futures_util::SinkExt;
        if opening["op"] == json!(6) {
            let invalid = json!({ "op": 9, "d": false });
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    invalid.to_string().into(),
                ))
                .await
                .unwrap();
        } else {
            let mut ready = fake_handoff_ready();
            ready["application"]["id"] = json!("999");
            send_handoff_dispatch(&mut socket, 1, "READY", ready).await;
        }
        client_close_code(&mut socket).await;
    })
    .await;

    for (builder_id, expected) in [(None, test_id(999)), (Some(test_id(555)), test_id(555))] {
        let probe = ApplicationIdProbe::default();
        let handoff = super::GatewayHandoff::new();
        let session = super::GatewaySession::for_test(
            "session-rejected",
            5,
            Some(&url),
            (0, 1),
            crate::gateway_intents::GUILDS.bits(),
        )
        .with_application_id(test_id(123));
        let mut builder = super::Client::builder("token", crate::gateway_intents::GUILDS)
            .gateway_config(crate::ws::GatewayConnectionConfig::new(url.clone()))
            .event_handler(probe.clone())
            .handoff(handoff.clone())
            .resume_sessions([session]);
        if let Some(id) = builder_id {
            builder = builder.application_id(id);
        }
        let run = tokio::spawn(builder.start());
        tokio::time::timeout(Duration::from_secs(10), probe.ready.notified())
            .await
            .expect("INVALID_SESSION falls back to IDENTIFY and READY");
        assert_eq!(
            *probe.seen.lock().unwrap(),
            vec![Some(expected)],
            "builder id {builder_id:?}"
        );
        handoff.request();
        tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let sessions = handoff.take_sessions();
        assert_eq!(sessions[0].session_id(), "session");
        assert_eq!(sessions[0].application_id(), Some(expected));
    }
    server.abort();
}

/// Regression (second review, of 3dc6888): shard A cleared the provisional
/// flag and was preempted before storing READY's id; shard B then saw "id
/// set, not provisional", skipped the replacement, and ran its READY
/// handler with the rejected snapshot's id. Here the test thread is shard A,
/// stopped at exactly that point: shard B must wait and then see the new id.
#[test]
fn a_concurrent_ready_waits_for_the_corrected_application_id() {
    let http = Arc::new(DiscordHttpClient::new("token", None));
    let source = Arc::new(super::ApplicationIdSource::default());
    source.set_provisional(&http, test_id(123));
    assert_eq!(http.application_id(), Some(test_id(123)));

    // Shard A decided to replace the provisional id but has not stored it.
    let mut shard_a = source.lock();
    assert!(*shard_a);
    *shard_a = false;
    let shard_b = {
        let (http, source) = (Arc::clone(&http), Arc::clone(&source));
        std::thread::spawn(move || {
            let replaced = source.adopt_ready(&http, test_id(999));
            (replaced, http.application_id())
        })
    };
    std::thread::sleep(Duration::from_millis(50));
    assert!(!shard_b.is_finished(), "shard B must wait for shard A");
    http.set_application_id(test_id(999));
    drop(shard_a);
    let (replaced, seen) = shard_b.join().unwrap();
    assert!(!replaced, "shard A already replaced it");
    assert_eq!(
        seen,
        Some(test_id(999)),
        "shard B's READY sees the corrected id"
    );
}

/// The same race with two real "shards" racing their READYs, many times
/// (the reviewer's probe failed 60 times in 300,000 rounds before the fix).
#[test]
fn concurrent_readies_never_see_a_provisional_application_id() {
    const ROUNDS: usize = 20_000;
    let http = Arc::new(DiscordHttpClient::new("token", None));
    let source = Arc::new(super::ApplicationIdSource::default());
    let start = Arc::new(std::sync::Barrier::new(3));
    let done = Arc::new(std::sync::Barrier::new(3));
    let shards: Vec<_> = (0..2)
        .map(|_| {
            let (http, source) = (Arc::clone(&http), Arc::clone(&source));
            let (start, done) = (Arc::clone(&start), Arc::clone(&done));
            std::thread::spawn(move || {
                let mut stale = 0;
                for _ in 0..ROUNDS {
                    start.wait();
                    source.adopt_ready(&http, test_id(999));
                    if http.application_id() != Some(test_id(999)) {
                        stale += 1;
                    }
                    done.wait();
                }
                stale
            })
        })
        .collect();
    for _ in 0..ROUNDS {
        // A fresh client that resumed with the rejected snapshot's id.
        *source.lock() = true;
        http.set_application_id(test_id(123));
        start.wait();
        done.wait();
    }
    let stale: usize = shards.into_iter().map(|shard| shard.join().unwrap()).sum();
    assert_eq!(stale, 0, "a READY handler saw the rejected snapshot's id");
}
