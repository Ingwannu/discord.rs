//! New layout positions in Discord's 2026-12-17 Component Reference.
//!
//! [Decision Log] A collapsible item's children are a narrower set than a
//! container's. Separate enums make nested collapsibles and mixed select
//! rows impossible to construct. The extra conversions keep validation and
//! serialization on one typed tree. Group and item wrappers have no IDs
//! and do not count toward the message's 40 components. The shared tally
//! covers controls even in initially hidden items.

use super::{
    at, check_count, check_len, child_path, entry_some, limits, ActionRow, Button, ButtonRow,
    ComponentId, ComponentType, DiscordError, Emoji, FileComponent, MediaGallery, Section,
    SelectRow, Separator, Tally, TextDisplay,
};
use crate::model::MenuActionItemStyle;
use serde::ser::{SerializeMap, Serializer};
use serde::Serialize;

/// A client-side expandable layout (type 24), at the top level or in a container.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Collapsible {
    /// Message-scoped numeric ID.
    pub id: Option<ComponentId>,
    /// One to ten independently expandable items.
    pub items: Vec<CollapsibleItem>,
}
impl Collapsible {
    /// An empty layout; add at least one item.
    pub fn new() -> Self {
        Self::default()
    }
    /// Appends one clickable heading and its content.
    pub fn add_item(mut self, item: impl Into<CollapsibleItem>) -> Self {
        self.items.push(item.into());
        self
    }
    /// Checks children, IDs, and the message-wide component budget.
    pub fn validate(&self) -> Result<(), DiscordError> {
        let mut tally = Tally::default();
        self.check("", &mut tally)?;
        tally.check_total()
    }
    pub(super) fn check<'a>(
        &'a self,
        path: &str,
        tally: &mut Tally<'a>,
    ) -> Result<(), DiscordError> {
        tally.component(self.id, path)?;
        check_count(
            path,
            "collapsible items",
            self.items.len(),
            1,
            limits::MAX_COLLAPSIBLE_ITEMS,
        )?;
        for (i, item) in self.items.iter().enumerate() {
            item.check(&child_path(path, "items", i), tally)?;
        }
        Ok(())
    }
}

/// One heading and its content. Expanding does not send an interaction.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct CollapsibleItem {
    /// Plain text, 1-100 characters.
    pub label: String,
    /// Plain text, 1-100 characters when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Initial state on the client; defaults to collapsed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    /// At least one child.
    pub components: Vec<CollapsibleItemComponent>,
}
impl CollapsibleItem {
    /// An initially collapsed heading; add at least one child.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: None,
            expanded: None,
            components: Vec::new(),
        }
    }
    /// Appends a child.
    pub fn add_component(mut self, child: impl Into<CollapsibleItemComponent>) -> Self {
        self.components.push(child.into());
        self
    }
    pub(super) fn check<'a>(
        &'a self,
        path: &str,
        tally: &mut Tally<'a>,
    ) -> Result<(), DiscordError> {
        check_len(
            path,
            "collapsible item label",
            &self.label,
            1,
            limits::MAX_COLLAPSIBLE_ITEM_TEXT_LENGTH,
        )?;
        if let Some(description) = &self.description {
            check_len(
                path,
                "collapsible item description",
                description,
                1,
                limits::MAX_COLLAPSIBLE_ITEM_TEXT_LENGTH,
            )?;
        }
        check_count(
            path,
            "collapsible item components",
            self.components.len(),
            1,
            limits::MAX_COMPONENTS_V2_TOTAL,
        )?;
        for (i, child) in self.components.iter().enumerate() {
            child.check(&child_path(path, "components", i), tally)?;
        }
        Ok(())
    }
}

/// Children allowed in an item. Neither a container nor a collapsible may be nested here.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum CollapsibleItemComponent {
    /// A row of controls.
    ActionRow(ActionRow),
    /// Text and an accessory.
    Section(Section),
    /// Markdown text.
    TextDisplay(TextDisplay),
    /// Images and video.
    MediaGallery(MediaGallery),
    /// Uploaded file.
    File(FileComponent),
    /// Divider or space.
    Separator(Separator),
}
impl CollapsibleItemComponent {
    fn check<'a>(&'a self, path: &str, tally: &mut Tally<'a>) -> Result<(), DiscordError> {
        match self {
            Self::ActionRow(c) => c.check(path, tally),
            Self::Section(c) => c.check(path, tally),
            Self::TextDisplay(c) => c.check(path, tally),
            Self::MediaGallery(c) => c.check(path, tally),
            Self::File(c) => c.check(path, tally),
            Self::Separator(c) => c.check(path, tally),
        }
    }
}
macro_rules! child_from {
    ($($ty:ty => $variant:ident),* $(,)?) => {$(
        impl From<$ty> for CollapsibleItemComponent {
            fn from(value: $ty) -> Self {
                Self::$variant(value.into())
            }
        }
    )*};
}
child_from! {
    ActionRow => ActionRow,
    ButtonRow => ActionRow,
    MixedRow => ActionRow,
    SelectRow => ActionRow,
    Section => Section,
    TextDisplay => TextDisplay,
    MediaGallery => MediaGallery,
    FileComponent => File,
    Separator => Separator,
}

/// An overflow menu (type 25) in a row or as a section accessory.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct OverflowMenu {
    /// Message-scoped numeric ID.
    pub id: Option<ComponentId>,
    /// One to eight groups with at most eight actions in total.
    pub groups: Vec<OverflowMenuGroup>,
}
impl OverflowMenu {
    /// An empty menu; add at least one group.
    pub fn new() -> Self {
        Self::default()
    }
    /// Appends a group of related actions.
    pub fn add_group(mut self, group: impl Into<OverflowMenuGroup>) -> Self {
        self.groups.push(group.into());
        self
    }
    pub(super) fn check<'a>(
        &'a self,
        path: &str,
        tally: &mut Tally<'a>,
    ) -> Result<(), DiscordError> {
        tally.component(self.id, path)?;
        check_count(
            path,
            "overflow menu groups",
            self.groups.len(),
            1,
            limits::MAX_OVERFLOW_MENU_GROUPS,
        )?;
        let mut total = 0;
        for (i, group) in self.groups.iter().enumerate() {
            group.check(&child_path(path, "groups", i), tally)?;
            total += group.components.len();
        }
        check_count(
            path,
            "menu action items across all groups",
            total,
            1,
            limits::MAX_MENU_ACTION_ITEMS,
        )
    }
}

/// An optional heading followed by one to eight actions.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct OverflowMenuGroup {
    /// Plain text, 1-80 characters when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Actions in display order.
    pub components: Vec<MenuActionItem>,
}
impl OverflowMenuGroup {
    /// An unlabelled group; add at least one item.
    pub fn new() -> Self {
        Self::default()
    }
    /// Appends one action.
    pub fn add_item(mut self, item: impl Into<MenuActionItem>) -> Self {
        self.components.push(item.into());
        self
    }
    pub(super) fn check<'a>(
        &'a self,
        path: &str,
        tally: &mut Tally<'a>,
    ) -> Result<(), DiscordError> {
        if let Some(label) = &self.label {
            check_len(
                path,
                "menu group label",
                label,
                1,
                limits::MAX_MENU_LABEL_LENGTH,
            )?;
        }
        check_count(
            path,
            "menu action items",
            self.components.len(),
            1,
            limits::MAX_MENU_ACTION_ITEMS,
        )?;
        for (i, item) in self.components.iter().enumerate() {
            item.check(&child_path(path, "components", i), tally)?;
        }
        Ok(())
    }
}

/// The destination determines the wire style and whether the action has a custom ID or a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuActionTarget {
    /// Standard action with a custom ID (style 1).
    Default(String),
    /// Destructive action with a custom ID (style 2).
    Danger(String),
    /// URL with no interaction (style 3).
    Link(String),
}
impl MenuActionTarget {
    /// The wire style for this destination.
    pub fn style(&self) -> MenuActionItemStyle {
        match self {
            Self::Default(_) => MenuActionItemStyle::DEFAULT,
            Self::Danger(_) => MenuActionItemStyle::DANGER,
            Self::Link(_) => MenuActionItemStyle::LINK,
        }
    }
}

/// A menu action item (type 26), only valid in an overflow menu group.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MenuActionItem {
    /// Message-scoped numeric ID.
    pub id: Option<ComponentId>,
    /// The interaction or external link.
    pub target: MenuActionTarget,
    /// Text, 1-80 characters.
    pub label: String,
    /// Secondary text, 1-100 characters.
    pub description: Option<String>,
    /// Icon beside the label.
    pub emoji: Option<Emoji>,
    /// Disable this item independently of its siblings.
    pub disabled: Option<bool>,
}
impl MenuActionItem {
    /// Creates an action with a label and the specified destination.
    pub fn new(target: MenuActionTarget, label: impl Into<String>) -> Self {
        Self {
            id: None,
            target,
            label: label.into(),
            description: None,
            emoji: None,
            disabled: None,
        }
    }
    pub(super) fn check<'a>(
        &'a self,
        path: &str,
        tally: &mut Tally<'a>,
    ) -> Result<(), DiscordError> {
        tally.component(self.id, path)?;
        check_len(
            path,
            "menu action label",
            &self.label,
            1,
            limits::MAX_MENU_LABEL_LENGTH,
        )?;
        if let Some(description) = &self.description {
            check_len(
                path,
                "menu action description",
                description,
                1,
                limits::MAX_MENU_DESCRIPTION_LENGTH,
            )?;
        }
        match &self.target {
            MenuActionTarget::Default(id) | MenuActionTarget::Danger(id) => {
                check_len(
                    path,
                    "menu action custom_id",
                    id,
                    1,
                    limits::MAX_CUSTOM_ID_LENGTH,
                )?;
                tally.custom_id(id, path)
            }
            MenuActionTarget::Link(url) => {
                check_len(path, "menu action url", url, 1, limits::MAX_MENU_URL_LENGTH)
            }
        }
    }
}
impl Serialize for MenuActionItem {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("type", &ComponentType::MENU_ACTION_ITEM)?;
        entry_some(&mut map, "id", &self.id)?;
        map.serialize_entry("style", &self.target.style())?;
        map.serialize_entry("label", &self.label)?;
        entry_some(&mut map, "description", &self.description)?;
        entry_some(&mut map, "emoji", &self.emoji)?;
        entry_some(&mut map, "disabled", &self.disabled)?;
        match &self.target {
            MenuActionTarget::Default(id) | MenuActionTarget::Danger(id) => {
                map.serialize_entry("custom_id", id)?
            }
            MenuActionTarget::Link(url) => map.serialize_entry("url", url)?,
        }
        map.end()
    }
}

/// A button or menu in a Components V2 action row. Select menus require a separate row.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum RowAction {
    /// An ordinary button.
    Button(Button),
    /// A menu of additional actions.
    OverflowMenu(OverflowMenu),
}

/// An action row containing at least one overflow menu. Rows without a menu
/// remain button rows and work without the Components V2 flag.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MixedRow {
    /// Message-scoped numeric ID.
    pub id: Option<ComponentId>,
    /// Buttons and menus in display order.
    pub components: Vec<RowAction>,
}
impl MixedRow {
    /// Preserves the order and IDs of all buttons already added to a row.
    pub fn new(row: ButtonRow, menu: impl Into<OverflowMenu>) -> Self {
        let mut components = Vec::with_capacity(row.buttons.len().saturating_add(1));
        components.extend(row.buttons.into_iter().map(RowAction::Button));
        components.push(RowAction::OverflowMenu(menu.into()));
        Self {
            id: row.id,
            components,
        }
    }
    pub(super) fn check<'a>(
        &'a self,
        path: &str,
        tally: &mut Tally<'a>,
    ) -> Result<(), DiscordError> {
        tally.component(self.id, path)?;
        check_count(
            path,
            "action row components",
            self.components.len(),
            1,
            limits::MAX_ACTION_ROW_COMPONENTS,
        )?;
        let mut has_menu = false;
        for (index, action) in self.components.iter().enumerate() {
            let child = child_path(path, "components", index);
            match action {
                RowAction::Button(b) => b.check(&child, tally)?,
                RowAction::OverflowMenu(menu) => {
                    has_menu = true;
                    menu.check(&child, tally)?;
                }
            }
        }
        if !has_menu {
            return Err(at(
                path,
                "use a button row when there are no menus".to_owned(),
            ));
        }
        Ok(())
    }
}

// The group wrappers carry no wire type; only their enclosing component does.
macro_rules! serialize_list {
    ($ty:ty, $tag:ident, $field:ident) => {
        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("type", &ComponentType::$tag)?;
                entry_some(&mut map, "id", &self.id)?;
                map.serialize_entry(stringify!($field), &self.$field)?;
                map.end()
            }
        }
    };
}
serialize_list!(MixedRow, ACTION_ROW, components);
serialize_list!(OverflowMenu, OVERFLOW_MENU, groups);
serialize_list!(Collapsible, COLLAPSIBLE, items);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builders::{
        ActionRowBuilder, CollapsibleBuilder, CollapsibleItemBuilder, ComponentsV2Message,
        ContainerBuilder, CustomButtonBuilder, FileBuilder, LinkButtonBuilder, MediaGalleryBuilder,
        MenuActionItemBuilder, OverflowMenuBuilder, OverflowMenuGroupBuilder, SectionBuilder,
        SeparatorBuilder, TextDisplayBuilder, ThumbnailBuilder,
    };
    use crate::model::ThumbnailSize;
    use crate::request::{
        check_message_components, Component, ComponentEmbed, ComponentEmbedError, ComponentsMode,
        ContainerComponent,
    };
    use crate::types::MediaGalleryItem;
    use serde_json::{json, to_value};

    fn text_item() -> CollapsibleItemBuilder {
        CollapsibleItemBuilder::new("Details").add_text_display(TextDisplayBuilder::new("Content"))
    }
    fn menu(id: &str) -> OverflowMenuBuilder {
        OverflowMenuBuilder::new().add_group(
            OverflowMenuGroupBuilder::new().add_item(MenuActionItemBuilder::new(id, "Details")),
        )
    }

    #[test]
    fn request_models_and_builders_use_the_same_validation() {
        use crate::request::{LinkButton, UserSelect};
        let group = OverflowMenuGroup::new().add_item(MenuActionItemBuilder::new("action", "Run"));
        let menu = OverflowMenu::new().add_group(group);
        let mut mixed = MixedRow::new(ButtonRow::new(), menu);
        mixed.components.push(RowAction::Button(
            LinkButtonBuilder::new("https://example.com")
                .label("Docs")
                .into(),
        ));
        let mut link = LinkButton::new("https://example.com");
        link.label = Some("Docs".into());
        let item = CollapsibleItem::new("Actions")
            .add_component(ButtonRow::new().add_button(link))
            .add_component(mixed.clone())
            .add_component(SelectRow::new(UserSelect::new("pick")));
        let layout = Collapsible::new().add_item(item);
        layout.validate().unwrap();
        assert_eq!(layout.items[0].components.len(), 3);
        mixed.components.remove(0);
        assert!(mixed
            .validate()
            .unwrap_err()
            .to_string()
            .contains("button row"));

        let item = MenuActionItemBuilder::link("https://example.com", "Link")
            .try_build()
            .unwrap();
        let group = OverflowMenuGroupBuilder::new()
            .add_item(item)
            .try_build()
            .unwrap();
        let menu = OverflowMenuBuilder::new()
            .add_group(group)
            .try_build()
            .unwrap();
        let section = Section::new(menu);
        assert!(matches!(
            section.accessory,
            crate::request::SectionAccessory::OverflowMenu(_)
        ));
        let item = text_item().try_build().unwrap();
        CollapsibleBuilder::new()
            .add_item(item)
            .try_build()
            .unwrap();
    }

    #[test]
    fn mixed_rows_preserve_wire_order_targets_and_ids() {
        let menu = OverflowMenuBuilder::new()
            .id(ComponentId::new(2))
            .add_group(
                OverflowMenuGroupBuilder::new()
                    .label("관리")
                    .add_item(
                        MenuActionItemBuilder::new("edit", "수정")
                            .emoji_unicode("🎨")
                            .description("색상 선택")
                            .id(ComponentId::new(3)),
                    )
                    .add_item(MenuActionItemBuilder::danger("delete", "삭제").disabled(true)),
            )
            .add_group(
                OverflowMenuGroupBuilder::new()
                    .add_item(MenuActionItemBuilder::link("https://example.com", "도움말")),
            );
        let row = ActionRowBuilder::new()
            .id(ComponentId::new(1))
            .add_button(CustomButtonBuilder::new("open").label("Open"))
            .add_overflow_menu(menu)
            .add_button(LinkButtonBuilder::new("https://example.com").label("Docs"))
            .try_build()
            .unwrap();
        let wire = to_value(&row).unwrap();
        assert_eq!(wire["id"], 1);
        assert_eq!(wire["components"][0]["custom_id"], "open");
        assert_eq!(wire["components"][2]["style"], 5);
        assert_eq!(
            wire["components"][1],
            json!({
                "type":25,"id":2,"groups":[
                    {"label":"관리","components":[
                        {"type":26,"id":3,"label":"수정","style":1,"description":"색상 선택","emoji":{"name":"🎨"},"custom_id":"edit"},
                        {"type":26,"label":"삭제","style":2,"disabled":true,"custom_id":"delete"}
                    ]},
                    {"components":[{"type":26,"label":"도움말","style":3,"url":"https://example.com"}]}
                ]
            })
        );
        let components = [Component::ActionRow(row)];
        assert!(check_message_components(&components, ComponentsMode::Legacy).is_err());
        check_message_components(&components, ComponentsMode::V2).unwrap();
        check_message_components(&components, ComponentsMode::Unknown).unwrap();
    }

    #[test]
    fn collapsible_accepts_all_six_positions_inside_or_outside_container() {
        let item = CollapsibleItemBuilder::new("열기")
            .expanded(true)
            .description("서버 안내")
            .add_text_display(TextDisplayBuilder::new("Hello"))
            .add_section(
                SectionBuilder::new()
                    .add_text_display(TextDisplayBuilder::new("More"))
                    .set_overflow_menu_accessory(menu("nested")),
            )
            .add_media_gallery(
                MediaGalleryBuilder::new()
                    .add_item(MediaGalleryItem::new("https://example.com/a.png")),
            )
            .add_file(FileBuilder::new("attachment://details.txt"))
            .add_separator(SeparatorBuilder::new())
            .add_action_row(ActionRowBuilder::new().add_overflow_menu(menu("more")));
        let layout = CollapsibleBuilder::new()
            .id(ComponentId::new(20))
            .add_item(item);
        let root = ComponentsV2Message::new()
            .add_collapsible(layout.clone())
            .try_build()
            .unwrap();
        let nested = ContainerBuilder::new()
            .add_collapsible(layout)
            .try_build()
            .unwrap();
        let wire = to_value(&root[0]).unwrap();
        assert_eq!(wire["type"], 24);
        assert_eq!(wire["id"], 20);
        assert_eq!(wire["items"][0]["expanded"], true);
        assert_eq!(wire["items"][0]["components"][1]["accessory"]["type"], 25);
        assert_eq!(wire, to_value(&nested.components[0]).unwrap());
        let child = ContainerComponent::try_from(root[0].clone()).unwrap();
        assert_eq!(Component::from(child), root[0]);
        assert!(check_message_components(&root, ComponentsMode::Legacy).is_err());
    }

    #[test]
    fn hidden_ids_share_the_message_namespace() {
        let layout = CollapsibleBuilder::new().add_item(
            text_item()
                .expanded(false)
                .add_action_row(ActionRowBuilder::new().add_overflow_menu(menu("shared"))),
        );
        let err = ComponentsV2Message::new()
            .add_action_row(
                ActionRowBuilder::new()
                    .add_button(CustomButtonBuilder::new("shared").label("Same")),
            )
            .add_collapsible(layout)
            .validate()
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "components[1].items[0].components[1].components[0].groups[0].components[0]"
            ),
            "{err}"
        );
        let row = ActionRowBuilder::new()
            .add_overflow_menu(menu("id").id(ComponentId::new(7)))
            .id(ComponentId::new(7));
        assert!(row.validate().is_err());
        assert!(ActionRowBuilder::new()
            .add_overflow_menu(menu("a"))
            .add_overflow_menu(menu("a"))
            .validate()
            .is_err());
    }

    #[test]
    fn count_includes_menu_and_actions_but_neither_item_nor_group_wrappers() {
        // 1 collapsible + 9 * (row + menu + action + text) + 3 text displays = 40.
        let mut layout = CollapsibleBuilder::new();
        for index in 0..9 {
            layout = layout.add_item(text_item().add_action_row(
                ActionRowBuilder::new().add_overflow_menu(menu(&index.to_string())),
            ));
        }
        layout = layout.add_item(
            text_item()
                .add_text_display(TextDisplayBuilder::new("x"))
                .add_text_display(TextDisplayBuilder::new("y")),
        );
        layout.validate().unwrap();
        let over = ContainerBuilder::new().add_collapsible(layout);
        let err = over.validate().unwrap_err().to_string();
        assert!(err.contains("41"), "{err}");
    }

    #[test]
    fn limits_are_checked_on_group_boundaries_and_across_groups() {
        assert!(OverflowMenuBuilder::new().validate().is_err());
        assert!(OverflowMenuGroupBuilder::new().validate().is_err());
        let group = || {
            OverflowMenuGroupBuilder::new()
                .add_item(MenuActionItemBuilder::link("https://example.com", "Link"))
        };
        let mut layout = OverflowMenuBuilder::new();
        for _ in 0..8 {
            layout = layout.add_group(group());
        }
        layout.validate().unwrap();
        assert!(layout.add_group(group()).validate().is_err());
        let full = (0..8).fold(OverflowMenuGroupBuilder::new(), |g, i| {
            g.add_item(MenuActionItemBuilder::new(i.to_string(), "A"))
        });
        assert!(OverflowMenuBuilder::new()
            .add_group(full.clone())
            .add_group(group())
            .validate()
            .is_err());
        assert!(full
            .add_item(MenuActionItemBuilder::new("ninth", "Ninth"))
            .validate()
            .is_err());
        assert!(group().label("").validate().is_err());
        assert!(group().label("나".repeat(81)).validate().is_err());
        let row = (0..5).fold(ActionRowBuilder::new(), |r, i| {
            r.add_overflow_menu(menu(&i.to_string()))
        });
        row.validate().unwrap();
        assert!(row
            .add_button(CustomButtonBuilder::new("b").label("Button"))
            .validate()
            .is_err());
        assert!(CollapsibleBuilder::new().validate().is_err());
        let many = (0..11).fold(CollapsibleBuilder::new(), |c, _| c.add_item(text_item()));
        assert!(many.validate().is_err());
        assert!(CollapsibleItemBuilder::new("Heading").validate().is_err());
        assert!(text_item().description("").validate().is_err());
        assert!(text_item()
            .description("가".repeat(101))
            .validate()
            .is_err());
        assert!(CollapsibleItemBuilder::new("나".repeat(101))
            .add_text_display(TextDisplayBuilder::new("Test"))
            .validate()
            .is_err());
    }

    #[test]
    fn action_lengths_count_characters_including_non_ascii() {
        MenuActionItemBuilder::danger("한".repeat(100), "한".repeat(80))
            .description("한".repeat(100))
            .try_build()
            .unwrap();
        for invalid in [
            MenuActionItemBuilder::new("", "ok"),
            MenuActionItemBuilder::new("ok", ""),
            MenuActionItemBuilder::danger("n".repeat(101), "ok"),
            MenuActionItemBuilder::new("id", "한".repeat(81)),
            MenuActionItemBuilder::link("", "ok"),
            MenuActionItemBuilder::link("n".repeat(513), "ok"),
            MenuActionItemBuilder::new("id", "ok").description(""),
            MenuActionItemBuilder::new("id", "ok").description("x".repeat(101)),
        ] {
            assert!(invalid.try_build().is_err());
        }
    }

    #[test]
    fn website_previews_preserve_size_and_refuse_interactions() {
        let thumbnail = || ThumbnailBuilder::new("https://example.com/image.jpg");
        assert!(to_value(thumbnail().build()).unwrap().get("size").is_none());
        for n in 0..=4 {
            let section = SectionBuilder::new()
                .add_text_display(TextDisplayBuilder::new("text"))
                .set_thumbnail_accessory(thumbnail().size(ThumbnailSize::new(n)));
            let container = ContainerBuilder::new().add_section(section);
            let embed = ComponentEmbed::try_from(container.clone()).unwrap();
            let value = json!({"component":container.try_build().unwrap()});
            assert_eq!(value["component"]["components"][0]["accessory"]["size"], n);
            assert_eq!(to_value(&embed).unwrap(), value);
            let read = ComponentEmbed::try_from(&value).unwrap();
            read.validate().unwrap();
            assert_eq!(to_value(read).unwrap(), value);
        }
        assert!(thumbnail().size(ThumbnailSize::new(5)).validate().is_err());
        for unsupported in [
            ContainerBuilder::new()
                .add_collapsible(CollapsibleBuilder::new().add_item(text_item())),
            ContainerBuilder::new()
                .add_action_row(ActionRowBuilder::new().add_overflow_menu(menu("test"))),
            ContainerBuilder::new().add_section(
                SectionBuilder::new()
                    .add_text_display(TextDisplayBuilder::new("X"))
                    .set_overflow_menu_accessory(menu("action")),
            ),
        ] {
            assert!(matches!(
                ComponentEmbed::try_from(unsupported),
                Err(ComponentEmbedError::UnsupportedComponent { .. })
            ));
        }
    }
}
