//! Offline example: the same expandable notice can be sent via REST or an
//! interaction reply. Authorize both the menu click and modal submit in the
//! application before making changes. Expanding an item needs no callback.
use discordrs::{
    ActionRowBuilder, CollapsibleBuilder, CollapsibleItemBuilder, ColorPickerBuilder,
    ComponentsV2Message, ContainerBuilder, CustomButtonBuilder, MenuActionItemBuilder,
    MessageBuilder, ModalBuilder, OverflowMenuBuilder, OverflowMenuGroupBuilder, SectionBuilder,
    TextDisplayBuilder, ThumbnailBuilder, ThumbnailSize,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let accent = 0x58_65_F2;
    let details = CollapsibleBuilder::new()
        .add_item(
            CollapsibleItemBuilder::new("작업 내역")
                .expanded(true)
                .description("완료한 작업을 확인하세요.")
                .add_text_display(TextDisplayBuilder::new("데이터베이스 점검 완료")),
        )
        .add_item(
            CollapsibleItemBuilder::new("문의").add_action_row(
                ActionRowBuilder::new()
                    .add_button(CustomButtonBuilder::new("notice:contact").label("문의하기")),
            ),
        );
    let menu = OverflowMenuBuilder::new()
        .add_group(
            OverflowMenuGroupBuilder::new().label("관리").add_item(
                MenuActionItemBuilder::new("notice:color", "색상 변경")
                    .emoji_unicode("🎨")
                    .description("공지의 강조 색상을 선택합니다."),
            ),
        )
        .add_group(
            OverflowMenuGroupBuilder::new()
                .add_item(MenuActionItemBuilder::link(
                    "https://example.org/status",
                    "상태 페이지",
                ))
                .add_item(MenuActionItemBuilder::danger("notice:delete", "공지 삭제")),
        );
    let notice = ContainerBuilder::new()
        .accent_color(accent)
        .add_section(
            SectionBuilder::new()
                .add_text_display(TextDisplayBuilder::new("### 정기 점검 완료"))
                .set_thumbnail_accessory(
                    ThumbnailBuilder::new("https://example.org/notice.png")
                        .size(ThumbnailSize::MEDIUM_RESPONSIVE),
                ),
        )
        .add_collapsible(details)
        .add_action_row(
            ActionRowBuilder::new()
                .add_button(CustomButtonBuilder::new("notice:refresh").label("새로고침"))
                .add_overflow_menu(menu),
        );
    let message = MessageBuilder::new()
        .components_v2(ComponentsV2Message::new().add_container(notice))
        .try_build()?;
    let modal = ModalBuilder::new("notice:color_modal", "공지 색상 변경")
        .add_color_picker(
            "강조 색상",
            None,
            ColorPickerBuilder::new("accent").default_color(accent),
        )
        .try_build()?;
    println!("{}", serde_json::to_string_pretty(&message)?);
    println!("{}", serde_json::to_string_pretty(&modal)?);
    Ok(())
}
