use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::model::{test_id, Embed, PresenceStatus};

fn guild_create_payload() -> serde_json::Value {
    json!({
        "id": "10",
        "name": "guild",
        "roles": [{ "id": "11", "name": "role", "permissions": "0" }],
        "features": ["COMMUNITY"],
        "member_count": 2,
        "channels": [
            { "id": "20", "type": 0, "name": "general" },
            { "id": "21", "type": 2, "guild_id": "99", "name": "voice" }
        ],
        "threads": [{ "id": "22", "type": 11, "name": "thread" }],
        "members": [
            { "user": { "id": "30", "username": "a" }, "roles": ["11"] },
            { "user": { "id": "31", "username": "b" }, "roles": [] }
        ],
        "presences": [
            { "user": { "id": "30" }, "status": "online" },
            { "user_id": "31", "status": "idle" }
        ],
        "voice_states": [{ "user_id": "30", "channel_id": "21", "session_id": "s" }],
        "emojis": [{ "id": "40", "name": "emoji" }],
        "stickers": [],
        // A complete scheduled event: `Guild::guild_scheduled_events` is
        // typed, so a partial one would fail the dispatch.
        "guild_scheduled_events": [{
            "id": "50",
            "guild_id": "10",
            "name": "raid night",
            "scheduled_start_time": "2026-10-11T20:00:00+00:00",
            "privacy_level": 2,
            "status": 1,
            "entity_type": 2,
            "channel_id": "21"
        }]
    })
}

fn assert_normalized(created: &GuildCreate) {
    assert_eq!(created.id(), test_id(10));
    assert_eq!(created.guild.name, "guild");
    assert!(created.guild.roles.is_empty(), "roles move to `roles`");
    assert_eq!(created.roles.len(), 1);
    assert_eq!(created.guild.member_count, Some(2));
    assert!(created.guild.channels.is_empty());
    assert!(created.guild.members.is_empty());
    assert!(created.guild.presences.is_empty());
    assert!(created.guild.guild_scheduled_events.is_empty());

    let channel_guilds: Vec<_> = created
        .channels
        .iter()
        .chain(created.threads.iter())
        .map(|channel| channel.guild_id)
        .collect();
    // A channel that names a guild keeps it; the others get this guild.
    assert_eq!(
        channel_guilds,
        vec![Some(test_id(10)), Some(test_id(99)), Some(test_id(10))]
    );
    assert_eq!(created.voice_states[0].guild_id, Some(test_id(10)));

    assert_eq!(created.members.len(), 2);
    assert_eq!(
        created.members[0].user.as_ref().map(|user| user.id),
        Some(test_id(30))
    );
    let presence_users: Vec<_> = created
        .presences
        .iter()
        .map(|presence| presence.user_id)
        .collect();
    assert_eq!(presence_users, vec![Some(test_id(30)), Some(test_id(31))]);
    assert_eq!(created.emojis.len(), 1);
    assert_eq!(created.guild_scheduled_events.len(), 1);
}

/// The fast path's result for a payload that must be an available guild.
fn decode_available(text: &str) -> Result<GuildCreate, serde_json::Error> {
    GuildCreatePayload::from_json_str(text).map(|payload| match payload {
        GuildCreatePayload::Available(guild) => *guild,
        GuildCreatePayload::Unavailable(guild) => panic!("unexpected {guild:?}"),
    })
}

#[test]
fn guild_create_reads_an_unavailable_guild_without_making_one_up() {
    for text in [
        r#"{"id":"10","unavailable":true}"#,
        r#"{ "unavailable" : true , "id" : "10" }"#,
        // Fields beside `unavailable: true` are not trusted as a guild.
        r#"{"id":"10","name":"g","unavailable":true,"members":[]}"#,
    ] {
        let payload = GuildCreatePayload::from_json_str(text).unwrap();
        assert!(
            matches!(payload, GuildCreatePayload::Unavailable(UnavailableGuild { id }) if id == test_id(10)),
            "{text}: {payload:?}"
        );
        assert_eq!(payload.id(), test_id(10));
        assert!(payload.available().is_none());
    }

    let available =
        GuildCreatePayload::from_json_str(r#"{"id":"10","name":"g","unavailable":false}"#).unwrap();
    assert_eq!(
        available.available().map(|guild| guild.guild.name.as_str()),
        Some("g")
    );
    let missing_id = GuildCreatePayload::from_json_str(r#"{"unavailable":true}"#).unwrap_err();
    assert!(
        missing_id.to_string().contains("missing field `id`"),
        "{missing_id}"
    );
    assert!(GuildCreatePayload::from_json_str(r#"{"id":"x","unavailable":true}"#).is_err());
}

#[test]
fn guild_create_shares_presences_and_roles_without_spare_capacity() {
    // The cache keeps these allocations for as long as the guild and its
    // members are cached, so the decoder's doubling slack must not stay;
    // roles are separate `Arc`s, not a list inside the shared guild.
    let payload = json!({
        "id": "10",
        "name": "guild",
        "roles": (11..16).map(|id| json!({ "id": id.to_string(), "name": "r" })).collect::<Vec<_>>(),
        "presences": [{
            "user": { "id": "30" },
            "status": "online",
            "activities": [{ "name": "Custom Status", "type": 4 }]
        }]
    });
    let created = decode_available(&payload.to_string()).unwrap();
    let activities = created.presences[0].activities.as_ref().unwrap();
    assert_eq!((activities.len(), activities.capacity()), (1, 1));
    assert_eq!(created.roles.len(), 5);
    assert!(created.guild.roles.is_empty());
    assert!(created
        .roles
        .iter()
        .all(|role| Arc::strong_count(role) == 1));
}

#[test]
fn guild_create_fast_path_matches_the_guild_conversion() {
    let payload = guild_create_payload();
    let fast = decode_available(&payload.to_string()).unwrap();
    let slow = GuildCreate::from(serde_json::from_value::<Guild>(payload).unwrap());
    assert_normalized(&fast);
    assert_normalized(&slow);
    assert_eq!(
        serde_json::to_value(fast.to_guild()).unwrap(),
        serde_json::to_value(slow.to_guild()).unwrap()
    );
    // Freshly decoded units are not shared with anything yet.
    assert!(fast
        .members
        .iter()
        .all(|member| Arc::strong_count(member) == 1));
}

#[test]
fn guild_create_to_guild_puts_every_collection_back() {
    let payload = guild_create_payload();
    let created = decode_available(&payload.to_string()).unwrap();
    let guild = created.to_guild();
    assert_eq!(guild.channels.len(), 2);
    assert_eq!(guild.threads.len(), 1);
    assert_eq!(guild.members.len(), 2);
    assert_eq!(guild.presences.len(), 2);
    assert_eq!(guild.voice_states.len(), 1);
    assert_eq!(guild.emojis.len(), 1);
    assert_eq!(guild.guild_scheduled_events.len(), 1);
}

#[test]
fn guild_create_fast_path_accepts_escaped_keys_and_rejects_bad_payloads() {
    let escaped = r#"{"id":"10","name":"guild","members":[{"roles":[]}]}"#;
    let created = decode_available(escaped).unwrap();
    assert_eq!(created.guild.name, "guild");
    assert_eq!(created.members.len(), 1);

    let missing_name = decode_available(r#"{"id":"10"}"#).unwrap_err();
    assert!(missing_name.to_string().contains("name"), "{missing_name}");
    assert!(decode_available(r#"{"id":"10","name":"g","members":{}}"#).is_err());
    assert!(decode_available(r#"{"id":"10","name":"g"} trailing"#).is_err());
    assert!(decode_available("[]").is_err());
}

#[test]
fn guild_create_reads_received_activity_buttons_on_the_fast_path() {
    // The live failure: `buttons` as label strings failed the whole guild.
    let mut payload = guild_create_payload();
    payload["presences"][0]["activities"] = json!([
        { "type": 0, "name": "VALORANT", "buttons": ["Get Valorant Tracker"] },
        { "type": 0, "name": "Medal", "buttons": ["Follow on Medal", "Hosting"] }
    ]);
    let text = payload.to_string();
    // Strict pass only: the lenient one is not needed for this shape.
    let created = match GuildCreatePayload::decode_json_str(&text, None).unwrap() {
        GuildCreatePayload::Available(guild) => guild,
        other => panic!("unexpected {other:?}"),
    };
    let activities = created.presences[0].activities.as_ref().unwrap();
    assert_eq!(
        activities[0].buttons.as_deref().unwrap(),
        ["Get Valorant Tracker"]
    );
    assert_eq!(
        activities[1].buttons.as_deref().unwrap(),
        ["Follow on Medal", "Hosting"]
    );
}

#[test]
fn guild_create_drops_only_the_elements_that_do_not_decode() {
    let mut payload = guild_create_payload();
    payload["members"] = json!([
        { "user": { "id": "30", "username": "a" }, "roles": ["11"] },
        // `roles` must be snowflakes.
        { "user": { "id": "31", "username": "b" }, "roles": [{}] },
        { "user": { "id": "32", "username": "c" }, "roles": [] }
    ]);
    payload["presences"] = json!([
        {
            "user": { "id": "30" },
            "status": "online",
            "activities": [
                // `type` must be an integer: only this activity goes.
                { "type": "playing", "name": "Broken" },
                { "type": 4, "name": "Custom Status", "state": "kept" }
            ]
        },
        // Not an object.
        42,
        // No user id the cache could key it by.
        { "user": { "id": {} }, "status": "idle" },
        // A field of the wrong type reads as absent, as in PRESENCE_UPDATE.
        { "user": { "id": "32" }, "status": 7, "client_status": { "desktop": "dnd" } }
    ]);
    payload["voice_states"] = json!([
        { "user_id": "30", "channel_id": "21", "session_id": "s" },
        { "user_id": "31", "channel_id": "21", "session_id": 5 }
    ]);
    let text = payload.to_string();
    assert!(GuildCreatePayload::decode_json_str(&text, None).is_err());

    let mut skipped = Skipped::default();
    let lenient = GuildCreatePayload::decode_json_str(&text, Some(&mut skipped)).unwrap();
    assert_eq!(
        skipped,
        Skipped {
            members: 1,
            presences: 2,
            activities: 1,
            voice_states: 1,
        }
    );
    let created = decode_available(&text).unwrap();
    assert_eq!(lenient.id(), created.id());

    let member_ids: Vec<_> = created
        .members
        .iter()
        .map(|member| member.user.as_ref().unwrap().id)
        .collect();
    assert_eq!(member_ids, [test_id(30), test_id(32)]);

    assert_eq!(created.presences.len(), 2);
    let first = &created.presences[0];
    assert_eq!(first.user_id, Some(test_id(30)));
    assert_eq!(first.status, Some(PresenceStatus::ONLINE));
    let activities = first.activities.as_ref().unwrap();
    assert_eq!(activities.len(), 1);
    assert_eq!(activities[0].state.as_deref(), Some("kept"));
    let second = &created.presences[1];
    assert_eq!(second.user_id, Some(test_id(32)));
    assert_eq!(second.status, None);
    assert_eq!(
        second
            .client_status
            .as_ref()
            .and_then(|status| status.desktop.clone()),
        Some(PresenceStatus::DND)
    );

    // The kept voice state still gets the guild filled in.
    assert_eq!(created.voice_states.len(), 1);
    assert_eq!(created.voice_states[0].guild_id, Some(test_id(10)));
    // Everything else is the strict decode's.
    assert_eq!(created.guild.name, "guild");
    assert_eq!(created.channels.len(), 2);
    assert_eq!(created.roles.len(), 1);
}

#[test]
fn guild_create_keeps_guild_structure_strict() {
    // The guild's own fields, channels, and roles are not dropped
    // element by element: a mistake there is a model bug to report.
    for (field, value) in [
        ("name", json!(5)),
        ("channels", json!([{ "id": "20", "type": "text" }])),
        ("roles", json!([{ "id": {} }])),
        ("members", json!({})),
    ] {
        let mut payload = guild_create_payload();
        payload[field] = value;
        assert!(decode_available(&payload.to_string()).is_err(), "{field}");
    }
}

/// Values that must not reach a logged reason. The numbers are larger than
/// any line or column these payloads produce.
const LEAKS: [&str; 9] = [
    "Valorant",
    "leak",
    "987654321",
    "123.456789",
    "true",
    "false",
    "array-secret",
    "object-secret",
    "424242",
];

fn assert_no_value(reason: &str) {
    for leak in LEAKS {
        assert!(!reason.contains(leak), "{leak:?} leaked: {reason}");
    }
}

#[test]
fn redacted_errors_keep_the_reason_but_not_the_values() {
    // An activity with one wrong-shaped field, the value serde's own
    // message shows (arrays and objects show only their kind), and the
    // reason logged instead.
    let cases = [
        // A string where a number belongs; the quoted value even contains
        // serde's own separator.
        (
            r#"{"name":"n","type":"Get \"Valorant\", expected leak"}"#,
            Some("Valorant"),
            "data error: expected u8",
        ),
        // Numbers, booleans, arrays, and objects where a string belongs.
        (
            r#"{"name":987654321,"type":0}"#,
            Some("987654321"),
            "data error: expected a string",
        ),
        (
            r#"{"name":123.456789,"type":0}"#,
            Some("123.456789"),
            "data error: expected a string",
        ),
        (
            r#"{"name":true,"type":0}"#,
            Some("true"),
            "data error: expected a string",
        ),
        (
            r#"{"name":false,"type":0}"#,
            Some("false"),
            "data error: expected a string",
        ),
        (
            r#"{"name":["array-secret",424242],"type":0}"#,
            None,
            "data error: expected a string",
        ),
        (
            r#"{"name":{"object-secret":424242},"type":0}"#,
            None,
            "data error: expected a string",
        ),
        // Out of range for the discriminant's storage.
        (
            r#"{"name":"n","type":424242}"#,
            Some("424242"),
            "data error: expected u8",
        ),
        (
            r#"{"type":0,"state":"object-secret"}"#,
            None,
            "data error: missing field `name`",
        ),
    ];
    for (json, shown, reason) in cases {
        let error = serde_json::from_str::<Activity>(json).unwrap_err();
        if let Some(shown) = shown {
            assert!(error.to_string().contains(shown), "{error}");
        }
        let logged = redacted(&error);
        assert!(logged.starts_with(reason), "{json}: {logged}");
        assert!(logged.contains(" at line 1 column "), "{logged}");
        assert_no_value(&logged);
    }

    // GUILD_CREATE wraps the guild's own field errors once more: both
    // positions leave the clause and the outer one is reported.
    let error = decode_available(r#"{"id":"10","name":987654321}"#).unwrap_err();
    assert!(error.to_string().contains("987654321"));
    let logged = redacted(&error);
    assert!(
        logged.starts_with("data error: expected a string at line 1 column "),
        "{logged}"
    );
    assert_no_value(&logged);

    // A message without serde's structure (custom errors may embed the
    // value) contributes only its category and position.
    let custom = <serde_json::Error as de::Error>::custom("option value 424242 is out of range");
    assert_eq!(redacted(&custom), "data error at line 0 column 0");

    // Syntax errors keep their category.
    let error = serde_json::from_str::<Activity>(r#"{"name":"x" "#).unwrap_err();
    assert!(redacted(&error).starts_with("unexpected end of input at line 1 column "));
    let error = serde_json::from_str::<Activity>(r#"{"name":"x",}"#).unwrap_err();
    assert!(redacted(&error).starts_with("syntax error at line 1 column "));
}

#[test]
fn redacted_keeps_only_the_last_expected_clause_of_structured_messages() {
    // A quoted value containing serde's separator does not move the split.
    assert_eq!(
        decoder_clause(r#"invalid type: string "a, expected b", expected u8 at line 1 column 9"#)
            .as_deref(),
        Some("expected u8")
    );
    assert_eq!(
        decoder_clause("unknown variant `x`, expected one of `a`, `b`").as_deref(),
        Some("expected one of `a`, `b`")
    );
    assert_eq!(
        decoder_clause("invalid length 424242, expected a tuple of size 2").as_deref(),
        Some("expected a tuple of size 2")
    );
    assert_eq!(decoder_clause("option value 424242 is out of range"), None);
    assert_eq!(decoder_clause("invalid snowflake"), None);
}

fn cached_message() -> Message {
    serde_json::from_value(json!({
        "id": "2",
        "channel_id": "1",
        "guild_id": "9",
        "author": { "id": "5", "username": "author", "global_name": "Author", "avatar": "a" },
        "content": "before",
        "edited_timestamp": "2026-01-01T00:00:00Z",
        "pinned": true,
        "flags": 4,
        "embeds": [{ "title": "embed" }],
        "mention_roles": ["7"],
        "components": [{ "type": 1, "components": [] }]
    }))
    .unwrap()
}

fn update(value: serde_json::Value) -> MessageUpdate {
    serde_json::from_value(value).unwrap()
}

#[test]
fn message_update_distinguishes_missing_null_empty_false_and_zero() {
    let mut message = cached_message();
    let patch = update(json!({
        "id": "2",
        "channel_id": "1",
        "edited_timestamp": null,
        "embeds": [],
        "pinned": false,
        "flags": 0
    }));
    assert!(patch.content.is_missing());
    assert_eq!(patch.edited_timestamp, NullablePatch::null());
    assert_eq!(patch.pinned, Patch::Value(Nullable::Value(false)));
    assert_eq!(patch.flags, Patch::Value(Nullable::Value(0)));
    assert!(patch.apply_to(&mut message));

    assert_eq!(message.content, "before", "missing keeps");
    assert_eq!(message.guild_id, Some(test_id(9)), "missing keeps");
    assert_eq!(message.mention_roles, vec![test_id(7)], "missing keeps");
    assert!(message.components.is_some(), "missing keeps");
    assert_eq!(message.edited_timestamp, None, "null clears");
    assert!(message.embeds.is_empty(), "[] replaces with empty");
    assert_eq!(message.pinned, Some(false), "false is a value");
    assert_eq!(message.flags, Some(0), "0 is a value");
}

#[test]
fn message_update_replaces_present_values_and_clears_nullable_lists() {
    let mut message = cached_message();
    let patch = update(json!({
        "id": "2",
        "channel_id": "1",
        "content": "after",
        "embeds": [{ "title": "new" }],
        "components": null,
        "mention_roles": []
    }));
    assert!(patch.apply_to(&mut message));
    assert_eq!(message.content, "after");
    assert_eq!(
        message
            .embeds
            .first()
            .and_then(|embed: &Embed| embed.title.as_deref()),
        Some("new")
    );
    assert!(message.components.is_none());
    assert!(message.mention_roles.is_empty());
}

#[test]
fn message_update_rejects_null_for_non_nullable_fields() {
    let error = serde_json::from_value::<MessageUpdate>(json!({
        "id": "2",
        "channel_id": "1",
        "content": null
    }))
    .unwrap_err();
    assert!(error.to_string().contains("string"), "{error}");
    assert!(serde_json::from_value::<MessageUpdate>(json!({
        "id": "2",
        "channel_id": "1",
        "embeds": null
    }))
    .is_err());
}

#[test]
fn message_update_merges_a_nested_partial_author() {
    let mut message = cached_message();
    let patch = update(json!({
        "id": "2",
        "channel_id": "1",
        "author": { "id": "5", "global_name": null, "avatar": "b" }
    }));
    assert!(
        patch.author_user().is_none(),
        "no username, so not a full user"
    );
    assert!(patch.apply_to(&mut message));
    let author = message.author.as_ref().unwrap();
    assert_eq!(author.username, "author", "missing keeps");
    assert_eq!(author.global_name, None, "null clears");
    assert_eq!(author.avatar.as_deref(), Some("b"), "value replaces");

    // A partial for another user without a username cannot replace the
    // cached author: nothing is made up.
    let other = update(json!({ "id": "2", "channel_id": "1", "author": { "id": "6" } }));
    assert!(other.apply_to(&mut message));
    assert_eq!(
        message.author.as_ref().map(|user| user.id),
        Some(test_id(5))
    );

    // A complete author fills an empty slot.
    message.author = None;
    let complete = update(json!({
        "id": "2",
        "channel_id": "1",
        "author": { "id": "6", "username": "new" }
    }));
    assert_eq!(
        complete.author_user().map(|user| user.username),
        Some("new".to_string())
    );
    assert!(complete.apply_to(&mut message));
    assert_eq!(
        message.author.as_ref().map(|user| user.id),
        Some(test_id(6))
    );

    let cleared = update(json!({ "id": "2", "channel_id": "1", "author": null }));
    assert!(cleared.apply_to(&mut message));
    assert!(message.author.is_none());
}

#[test]
fn message_update_ignores_another_message() {
    let mut message = cached_message();
    let mut patch = MessageUpdate::new(test_id(3), test_id(1));
    patch.content = Patch::Value("other".to_string());
    assert!(!patch.targets(&message));
    assert!(!patch.apply_to(&mut message));
    assert_eq!(message.content, "before");

    let mut wrong_channel = MessageUpdate::new(test_id(2), test_id(8));
    wrong_channel.content = Patch::Value("other".to_string());
    assert!(!wrong_channel.apply_to(&mut message));
    assert_eq!(message.content, "before");
}

#[test]
fn message_update_serializes_only_sent_fields() {
    let mut patch = MessageUpdate::new(test_id(2), test_id(1));
    patch.edited_timestamp = NullablePatch::null();
    patch.embeds = Patch::Value(Vec::new());
    patch.author = Patch::Value(Nullable::Value(PartialUser::new(test_id(5))));
    assert_eq!(
        serde_json::to_value(&patch).unwrap(),
        json!({
            "id": "2",
            "channel_id": "1",
            "author": { "id": "5" },
            "edited_timestamp": null,
            "embeds": []
        })
    );
}

#[test]
fn partial_user_applies_only_to_the_same_user() {
    let mut user = User {
        id: test_id(5),
        username: "name".to_string(),
        global_name: Some("Name".to_string()),
        ..User::fixture()
    };
    let mut partial = PartialUser::new(test_id(6));
    partial.username = Patch::Value("other".to_string());
    assert!(!partial.apply_to(&mut user));
    assert_eq!(user.username, "name");

    let mut same = PartialUser::new(test_id(5));
    same.global_name = NullablePatch::null();
    same.bot = Patch::Value(Nullable::Value(false));
    assert!(same.apply_to(&mut user));
    assert_eq!(user.global_name, None);
    assert_eq!(user.bot, Some(false));
    assert_eq!(user.username, "name");
    assert!(same.to_user().is_none());
}

#[test]
fn partial_users_patch_display_name_styles() {
    let mut user: User = serde_json::from_value(json!({ "id": "5", "username": "u" })).unwrap();
    let set: PartialUser = serde_json::from_value(json!({
        "id": "5",
        "display_name_styles": { "font_id": 11, "effect_id": 1, "colors": [1] }
    }))
    .unwrap();
    assert!(set.apply_to(&mut user));
    assert!(user.display_name_styles.is_some());

    let omitted: PartialUser = serde_json::from_value(json!({ "id": "5" })).unwrap();
    assert!(omitted.apply_to(&mut user));
    assert!(user.display_name_styles.is_some(), "omitted keeps");

    let cleared: PartialUser =
        serde_json::from_value(json!({ "id": "5", "display_name_styles": null })).unwrap();
    assert!(cleared.apply_to(&mut user));
    assert!(user.display_name_styles.is_none(), "null clears");
}

#[test]
fn member_updates_keep_omitted_fields_and_refuse_other_users() {
    let mut member: Member = serde_json::from_value(json!({
        "user": { "id": "5", "username": "before" },
        "roles": ["1"],
        "nick": "nick",
        "deaf": true,
        "avatar": "a1"
    }))
    .unwrap();
    let update: MemberUpdate = serde_json::from_value(json!({
        "guild_id": "9",
        "user": { "id": "5", "username": "after" },
        "roles": ["2", "3"],
        "avatar": null
    }))
    .unwrap();
    assert!(update.nick.is_missing() && update.deaf.is_missing());
    assert!(update.apply_to(&mut member));
    assert_eq!(member.roles, [test_id(2), test_id(3)]);
    assert_eq!(member.nick.as_deref(), Some("nick"), "omitted keeps");
    assert_eq!(member.deaf, Some(true));
    assert_eq!(member.avatar, None, "null clears");
    assert!(Arc::ptr_eq(member.user.as_ref().unwrap(), &update.user));

    let other = MemberUpdate::new(
        test_id(9),
        serde_json::from_value::<User>(json!({ "id": "6", "username": "x" })).unwrap(),
    );
    assert!(!other.apply_to(&mut member));
    assert_eq!(member.user.as_ref().unwrap().id, test_id(5));
}

#[test]
fn guild_updates_apply_sent_fields_and_lists_and_refuse_other_guilds() {
    let mut guild: Guild = serde_json::from_value(json!({
        "id": "10", "name": "before", "description": "d", "member_count": 7,
        "roles": [{ "id": "11", "name": "old" }],
        "emojis": [{ "id": "40", "name": "e" }]
    }))
    .unwrap();
    let mut update = GuildUpdate::new(test_id(10));
    update.name = Patch::Value("after".to_string());
    update.description = Patch::Value(Nullable::Null);
    update.roles = Patch::Value(vec![Arc::new(
        serde_json::from_value(json!({ "id": "12", "name": "new" })).unwrap(),
    )]);
    update.emojis = Patch::Value(Vec::new());

    // The cache's variant leaves the lists alone (its guilds keep none).
    let mut fields_only = guild.clone();
    assert!(update.apply_fields(&mut fields_only));
    assert_eq!(fields_only.name, "after");
    assert_eq!(fields_only.roles.len(), 1);
    assert_eq!(fields_only.roles[0].name, "old");

    assert!(update.apply_to(&mut guild));
    assert_eq!(guild.name, "after");
    assert_eq!(guild.description, None, "null clears");
    assert_eq!(guild.member_count, Some(7), "GUILD_CREATE-only fields stay");
    assert_eq!(guild.roles[0].name, "new");
    assert!(guild.emojis.is_empty());

    assert!(!GuildUpdate::new(test_id(99)).apply_to(&mut guild));
    assert_eq!(guild.name, "after");

    // `From<Guild>` sends every field: an absent optional value clears.
    let rest: Guild = serde_json::from_value(json!({ "id": "10", "name": "rest" })).unwrap();
    assert!(GuildUpdate::from(rest).apply_to(&mut guild));
    assert_eq!(guild.name, "rest");
    assert!(guild.roles.is_empty());
    assert_eq!(guild.member_count, Some(7));
}

#[test]
fn member_update_decoder_follows_the_derived_rules() {
    let ok: MemberUpdate = serde_json::from_str(
        r#"{"guild_id":"9","user":{"id":"5","username":"u"},"roles":[],"unknown":[1],"nick":null}"#,
    )
    .unwrap();
    assert!(matches!(ok.nick, Patch::Value(Nullable::Null)));
    assert!(ok.avatar.is_missing());
    for (text, message) in [
        (
            r#"{"user":{"id":"5","username":"u"}}"#,
            "missing field `guild_id`",
        ),
        (r#"{"guild_id":"9"}"#, "missing field `user`"),
        (
            r#"{"guild_id":"9","user":{"id":"5","username":"u"},"nick":"a","nick":"b"}"#,
            "duplicate field `nick`",
        ),
        (
            r#"{"guild_id":"9","guild_id":"9","user":{"id":"5","username":"u"}}"#,
            "duplicate field `guild_id`",
        ),
        (
            r#"["9",{"id":"5","username":"u"}]"#,
            "invalid type: sequence",
        ),
    ] {
        let error = serde_json::from_str::<MemberUpdate>(text)
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{text}: {error}");
    }
    // Serializes back without the fields that were not sent.
    let written = serde_json::to_value(&ok).unwrap();
    assert_eq!(
        written,
        json!({ "guild_id": "9", "user": { "id": "5", "username": "u" }, "roles": [], "nick": null })
    );
}

#[test]
fn bot_join_actor_roundtrips_and_patches_independently_of_the_author() {
    use crate::event::{decode_event, EventKind};
    let payload = json!({
        "id": "2", "channel_id": "1", "type": 7,
        "author": {"id":"3","username":"app","bot":true},
        "actor": {"id":"4","username":"installer","avatar":"icon"}
    });
    let received = decode_event("MESSAGE_CREATE", &payload.to_string()).unwrap();
    let EventKind::MessageCreate(initial) = received.kind() else {
        panic!("expected MESSAGE_CREATE");
    };
    assert_eq!(initial.kind, Some(crate::MessageType::USER_JOIN));
    let mut message = initial.as_ref().clone();
    let installer = initial.actor.as_ref().unwrap();
    assert_eq!(installer.id, test_id(4));
    let author = initial.author.as_ref().unwrap();
    assert_eq!(author.id, test_id(3));
    let direct: Message = serde_json::from_value(payload).unwrap();
    assert_eq!(
        serde_json::to_value(&direct).unwrap()["actor"]["username"],
        "installer"
    );

    let patch = MessageUpdate::new(test_id(2), test_id(1));
    assert!(serde_json::to_value(&patch).unwrap().get("actor").is_none());
    assert!(patch.apply_to(&mut message));
    assert!(Arc::ptr_eq(message.actor.as_ref().unwrap(), installer));
    let patch = decode_event(
        "MESSAGE_UPDATE",
        r#"{"id":"2","channel_id":"1","actor":{"id":"4","avatar":null}}"#,
    )
    .unwrap();
    let EventKind::MessageUpdate(patch) = patch.kind() else {
        panic!("expected MESSAGE_UPDATE");
    };
    assert!(patch.apply_to(&mut message));
    let actor = message.actor.as_ref().unwrap();
    assert_eq!(actor.username, "installer");
    assert_eq!(actor.avatar, None);
    assert_eq!(installer.avatar.as_deref(), Some("icon"));
    let replacement =
        update(json!({"id":"2","channel_id":"1","actor":{"id":"5","username":"other"}}));
    assert!(replacement.apply_to(&mut message));
    assert_eq!(message.actor.as_ref().unwrap().id, test_id(5));
    let clear = update(json!({"id":"2","channel_id":"1","actor":null}));
    assert_eq!(
        serde_json::to_value(&clear).unwrap().get("actor"),
        Some(&serde_json::Value::Null)
    );
    assert!(clear.apply_to(&mut message));
    assert!(message.actor.is_none());
    assert!(Arc::ptr_eq(message.author.as_ref().unwrap(), author));
}

#[test]
fn delayed_message_scan_preserves_distinct_flag_domains_and_unknown_bits() {
    use crate::bitfield::{
        attachment_flags, content_scan_flags, embed_flags, embed_media_flags, unfurled_media_flags,
    };
    let mut message = cached_message();
    assert_eq!(message.embeds[0].embed_flags().bits(), 0);
    let patch = update(json!({
        "id":"2","channel_id":"1",
        "embeds":[{"flags":240,"image":{"url":"https://example.org/img","flags":32}}],
        "attachments":[{"id":"77","filename":"file","flags":511}],
        "components":[{"type":11,"media":{"url":"https://example.org/img","flags":1,"content_scan_metadata":{"flags":7}}}]
    }));
    assert!(patch.apply_to(&mut message));
    let attachment = message.attachments[0].attachment_flags();
    assert_eq!(attachment.bits(), 511);
    assert_eq!(attachment.flag_names().len(), 8);
    assert!(attachment.contains(attachment_flags::IS_ANIMATED.bits()));
    let embed = &message.embeds[0];
    assert_eq!(embed.embed_flags().flag_names().len(), 4);
    assert!(embed
        .embed_flags()
        .contains(embed_flags::IS_CONTENT_INVENTORY_ENTRY.bits()));
    assert_eq!(
        embed.image.as_ref().unwrap().flags,
        Some(embed_media_flags::IS_ANIMATED)
    );
    let media = message.components.as_ref().unwrap()[0]
        .media
        .as_ref()
        .unwrap();
    assert_eq!(media.flags, Some(unfurled_media_flags::IS_ANIMATED));
    assert_eq!(
        media.content_scan_metadata.unwrap().flags,
        content_scan_flags::IS_EXPLICIT_CONTENT
            | content_scan_flags::IS_GORE_CONTENT
            | content_scan_flags::IS_SELF_HARM_CONTENT
    );
    let wire = serde_json::to_value(&message).unwrap();
    assert_eq!(wire["attachments"][0]["flags"], 511);
    assert_eq!(
        wire["components"][0]["media"]["content_scan_metadata"]["flags"],
        7
    );
}
