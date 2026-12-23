//! Discord's December 2026 Color Picker (component 28). Exercise the public
//! API, including both interaction entry points and every label constructor.
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a malformed fixture or unexpected interaction fails this test"
)]

use discordrs::request::{Checkbox, ColorPicker, InteractionResponse, Label, Modal};
use discordrs::{
    decode_event, decode_interaction, parse_interaction, parse_modal_submission,
    ColorPickerBuilder, ComponentId, ComponentType, EventKind, Interaction, LabelBuilder,
    MessageComponent, MessageComponentDefault, ModalBuilder, V2ModalComponent, V2ModalSubmission,
};
use serde_json::{json, Value};

#[test]
fn modal_callback_uses_labels_and_preserves_optional_fields() {
    let picker = ColorPickerBuilder::new("accent")
        .id(ComponentId::new(2))
        .default_color(0x58_65_F2)
        .required(true);
    let first = LabelBuilder::with_color_picker("Accent", picker)
        .description("Card accent")
        .id(ComponentId::new(1));
    let modal = ModalBuilder::new("theme", "Theme")
        .add_label(first)
        .add_color_picker(
            "Banner",
            Some("Optional"),
            ColorPickerBuilder::new("banner").required(false),
        )
        .try_build()
        .expect("two labeled pickers");
    let response = InteractionResponse::modal(modal);
    response.validate().expect("modal callback");
    assert_eq!(
        serde_json::to_string(&response).expect("wire bytes"),
        concat!(
            r#"{"type":9,"data":{"custom_id":"theme","title":"Theme","components":["#,
            r#"{"type":18,"id":1,"label":"Accent","description":"Card accent","component":"#,
            r#"{"type":28,"id":2,"custom_id":"accent","required":true,"default":5793266}},"#,
            r#"{"type":18,"label":"Banner","description":"Optional","component":"#,
            r#"{"type":28,"custom_id":"banner","required":false}}]}}"#,
        )
    );
    assert_eq!(
        serde_json::to_value(
            ColorPickerBuilder::new("color")
                .try_build()
                .expect("minimal")
        )
        .expect("wire"),
        json!({"type":28,"custom_id":"color"})
    );
}

#[test]
fn request_validation_checks_color_and_ids_before_sending() {
    for valid in [0, 1, 0xFF_FFFF] {
        let picker = ColorPicker::new("색".repeat(100))
            .default_color(valid)
            .required(false)
            .id(ComponentId::new(0));
        picker.validate().expect("100 Unicode characters");
        let model: MessageComponent =
            serde_json::from_value(serde_json::to_value(&picker).expect("wire")).expect("model");
        assert_eq!(model.default, Some(MessageComponentDefault::Color(valid)));
        assert_eq!(model.default_color(), Some(valid));
        assert_eq!(model.default_checked(), None);
    }
    for bad in [0x0100_0000, u32::MAX] {
        let picker = ColorPickerBuilder::new("accent").default_color(bad);
        assert!(picker.validate().is_err());
        assert!(picker.clone().try_build().is_err());
        let unvalidated = ModalBuilder::new("theme", "Theme")
            .add_color_picker("Accent", None, picker)
            .build();
        assert!(InteractionResponse::modal(unvalidated).validate().is_err());
    }
    for name in [String::new(), "색".repeat(101)] {
        assert!(ColorPicker::new(name).validate().is_err());
    }
    let duplicate_custom = Modal::new("theme", "Theme")
        .component(Label::new("Accent", ColorPicker::new("key")))
        .component(Label::new("Agree", Checkbox::new("key")));
    assert!(duplicate_custom.validate().is_err());
    let same_id = |id| {
        ModalBuilder::new("theme", "Theme")
            .add_label(
                LabelBuilder::with_color_picker("Accent", ColorPickerBuilder::new("accent").id(id))
                    .id(id),
            )
            .try_build()
    };
    assert!(same_id(ComponentId::new(1)).is_err());
    assert!(same_id(ComponentId::new(0)).is_ok());
}

fn form() -> Value {
    json!({
        "type": 5, "id":"1","application_id":"2","token":"fixture","version":1,
        "data": {
            "custom_id":"theme",
            "components":[
                {"type":18,"id":1,"component":{"type":28,"id":2,"custom_id":"accent","value":5763719}},
                {"type":18,"id":3,"component":{"type":28,"id":4,"custom_id":"banner","value":null}},
                {"type":18,"id":5,"component":{"type":28,"id":6,"custom_id":"black","value":0}},
                {"type":18,"id":7,"component":{"type":28,"id":8,"custom_id":"white","value":16777215}},
                {"type":18,"id":9,"component":{"type":23,"id":10,"custom_id":"show","value":false}}
            ]
        }
    })
}

fn check(interaction: &Interaction, expected: &V2ModalSubmission) {
    let Interaction::ModalSubmit(submit) = interaction else {
        panic!("expected a modal submission");
    };
    assert_eq!(submit.submission, *expected);
}

#[test]
fn gateway_and_typed_http_agree_on_null_black_white_and_missing() {
    let fixture = form();
    let expected = parse_modal_submission(&fixture).expect("wrapped modal data");
    assert_eq!(expected.get_color("accent"), Some(0x57_F2_87));
    assert_eq!(expected.get_color("white"), Some(0xFF_FFFF));
    assert_eq!(expected.get_color("black"), Some(0));
    assert_eq!(expected.get_color("banner"), None);
    assert_eq!(expected.get_color_value("banner"), Some(None));
    assert_eq!(expected.get_color_value("black"), Some(Some(0)));
    assert_eq!(expected.get_color_value("absent"), None);
    assert_eq!(expected.get_color_value("show"), None);
    assert_eq!(expected.get_checkbox("show"), Some(false));
    assert_eq!(expected.get_checkbox("black"), None);
    assert_eq!(expected.get_select_values("accent"), None);
    assert_eq!(expected.get_text("accent"), None);
    assert_eq!(expected.components[0].custom_id(), "accent");
    assert_eq!(
        expected.components[0].component_type(),
        ComponentType::COLOR_PICKER
    );
    assert_eq!(
        expected,
        parse_modal_submission(&fixture["data"]).expect("bare modal data")
    );
    let wire = fixture.to_string();
    // The typed HTTP endpoint calls decode_interaction on the verified text.
    check(
        &decode_interaction(&wire).expect("typed HTTP decoder"),
        &expected,
    );
    check(
        &parse_interaction(&fixture).expect("parsed tree"),
        &expected,
    );
    let event = decode_event("INTERACTION_CREATE", &wire).expect("gateway event");
    let EventKind::InteractionCreate(interaction) = event.kind() else {
        panic!("expected INTERACTION_CREATE");
    };
    check(interaction, &expected);
    // Normalized submissions discard wrappers but must retain an explicit null.
    let normalized = serde_json::to_value(&expected).expect("encode submission");
    assert_eq!(
        normalized["components"][1],
        json!({"type":28,"custom_id":"banner","value":null})
    );
    assert_eq!(normalized["components"][2]["value"], 0);
    assert_eq!(
        expected,
        parse_modal_submission(&normalized).expect("read normalized data")
    );
}

#[test]
fn picker_submissions_never_coerce_or_truncate_invalid_colors() {
    for invalid in [
        r#"{"type":28,"custom_id":"c"}"#,
        r#"{"type":28,"custom_id":"c","values":[42]}"#,
        r#"{"type":28,"value":0}"#,
        r#"{"type":28,"custom_id":"c","value":-1}"#,
        r#"{"type":28,"custom_id":"c","value":16777216}"#,
        r#"{"type":28,"custom_id":"c","value":4294967296}"#,
        r#"{"type":28,"custom_id":"c","value":1.0}"#,
        r#"{"type":28,"custom_id":"c","value":"42"}"#,
        r##"{"type":28,"custom_id":"c","value":"#123456"}"##,
        r#"{"type":28,"custom_id":"c","value":false}"#,
        r#"{"type":28,"custom_id":"c","value":{}}"#,
        r#"{"type":28,"custom_id":"c","value":[]}"#,
        r#"{"type":28,"custom_id":"c","value":null,"value":2}"#,
    ] {
        assert!(
            serde_json::from_str::<V2ModalComponent>(invalid).is_err(),
            "{invalid}"
        );
    }
    let shuffled: V2ModalComponent =
        serde_json::from_str(r#"{"value":7,"custom_id":"c","type":28}"#).expect("type last");
    assert_eq!(
        shuffled,
        V2ModalComponent::ColorPicker {
            custom_id: "c".to_owned(),
            value: Some(7)
        }
    );
    let mut bad = form();
    bad["data"]["components"][0]["component"]["value"] = json!(0x0100_0000);
    assert!(parse_modal_submission(&bad).is_err());
    assert!(decode_interaction(&bad.to_string()).is_err());
}

#[test]
fn wide_model_accessors_check_wire_type_component_kind_and_rgb_range() {
    let read = |wire| serde_json::from_value::<MessageComponent>(wire).expect("component");
    let checked = read(json!({"type":23,"default":false,"value":true}));
    assert_eq!(checked.default_checked(), Some(false));
    assert_eq!(checked.default_color(), None);
    assert_eq!(checked.value_color(), None);
    let unrelated = read(json!({"type":4,"default":10,"value":10}));
    assert_eq!(unrelated.default_color(), None);
    assert_eq!(unrelated.value_color(), None);
    let malformed = read(json!({"type":28,"default":16777216,"value":16777216}));
    assert_eq!(malformed.default_color(), None);
    assert_eq!(malformed.value_color(), None);
    for color in [
        json!(0),
        json!(0xFF_FFFF),
        json!(null),
        json!("17"),
        json!(false),
    ] {
        let component = read(json!({"type":28,"value":color}));
        assert_eq!(
            component.value_color(),
            color.as_u64().and_then(|n| u32::try_from(n).ok())
        );
    }
}
