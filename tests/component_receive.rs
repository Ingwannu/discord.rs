//! Contract tests for modern layouts crossing the REST and gateway boundary.
use discordrs::{
    bitfield::{content_scan_flags, unfurled_media_flags},
    AuditLogActionType, ComponentType, MenuActionItemStyle, MessageComponent, ThumbnailSize,
};
use serde_json::json;

#[test]
fn walk_hidden_items_grouped_actions_and_accessories_in_wire_order() -> serde_json::Result<()> {
    let tree = json!({"type":17,"components":[{"type":24,"items":[
        {"label":"Closed","description":"first","expanded":false,"components":[
            {"type":9,"components":[{"type":10,"content":"Inside"}],
             "accessory":{"type":25,"groups":[
                {"label":"Manage","components":[{"type":26,"label":"Edit","custom_id":"edit"}]},
                {"components":[{"type":26,"style":2,"label":"Remove","custom_id":"remove"},
                    {"type":26,"style":3,"label":"Help","url":"https://example.org"}]}
             ]}}
        ]},
        {"label":"More","components":[{"type":1,"components":[{"type":2,"style":2,"custom_id":"press","label":"Press"}]}]}
    ]}]});
    let root: MessageComponent = serde_json::from_value(tree.clone())?;
    assert_eq!(serde_json::to_value(&root)?, tree);
    let nodes: Vec<_> = root.iter().collect();
    assert_eq!(
        nodes.iter().map(|c| c.kind.get()).collect::<Vec<_>>(),
        [17, 24, 9, 10, 25, 26, 26, 26, 1, 2]
    );
    assert_eq!(nodes[1].collapsible_items().count(), 2);
    assert_eq!(nodes[1].gallery_items().count(), 0);
    assert_eq!(
        nodes[5].menu_action_item_style(),
        Some(MenuActionItemStyle::DEFAULT)
    );
    assert_eq!(
        nodes[6].menu_action_item_style(),
        Some(MenuActionItemStyle::DANGER)
    );
    assert_eq!(
        nodes[7].menu_action_item_style(),
        Some(MenuActionItemStyle::LINK)
    );
    assert_eq!(nodes[6].button_style(), None);
    assert_eq!(nodes[9].menu_action_item_style(), None);
    Ok(())
}

#[test]
fn sizes_and_scan_results_survive_receipt() -> serde_json::Result<()> {
    let defaults = MessageComponent::new(ComponentType::THUMBNAIL);
    assert_eq!(
        defaults.thumbnail_size(),
        Some(ThumbnailSize::LARGE_RESPONSIVE)
    );
    for size in [0, 1, 2, 3, 4, 255] {
        let wire = json!({"type":11,"size":size,"media":{"url":"https://example.org/a","flags":1,
            "content_scan_metadata":{"flags":5},"placeholder":"aa","placeholder_version":1}});
        let thumb: MessageComponent = serde_json::from_value(wire.clone())?;
        assert_eq!(serde_json::to_value(&thumb)?, wire);
        assert_eq!(thumb.thumbnail_size().map(ThumbnailSize::get), Some(size));
        assert!(thumb.media.as_ref().is_some_and(|m| m.flags
            == Some(unfurled_media_flags::IS_ANIMATED)
            && m.content_scan_metadata.is_some_and(|c| c.flags
                == content_scan_flags::IS_EXPLICIT_CONTENT
                    | content_scan_flags::IS_SELF_HARM_CONTENT)));
    }
    for wire in [json!({"type":13,"size":3}), json!({"type":11,"size":256})] {
        let file: MessageComponent = serde_json::from_value(wire.clone())?;
        assert_eq!(file.thumbnail_size(), None);
        assert_eq!(serde_json::to_value(file)?, wire);
    }
    assert_eq!(AuditLogActionType::CHANNEL_POSITION_UPDATE.get(), 16);
    assert_eq!(AuditLogActionType::ROLE_POSITION_UPDATE.get(), 33);
    Ok(())
}
