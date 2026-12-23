# Migrating to discordrs 4.0

Use the Git build while 4.0.0 is unreleased on crates.io. Cargo.lock records the exact revision. For a production bot, replace the branch with a reviewed `rev` and vendor the locked source for offline builds.

```toml
discordrs = { git = "https://github.com/Ingwannu/discord.rs", branch = "main", version = "4.0.0", features = ["gateway"] }
```

## Source changes

- Replace `gallery.items[0].media` with `gallery.gallery_items().next().map(|i| &i.media)`. The `items` field now holds `MessageComponentItem` values. `collapsible_items()` returns labels, descriptions, expansion state and children. `iter()` also visits initially hidden controls and menu actions.
- Replace direct checkbox `component.default` reads with `default_checked()`. For pickers use `default_color()` and `value_color()`. Exhaustive matches on `V2ModalComponent` need a `ColorPicker` arm. Use `submission.get_color_value("accent")` to distinguish no such picker, a cleared optional picker, and a selected RGB value including zero.
- Update literal constructors for the new optional fields on messages, updates, embeds and media. Prefer `MessageComponent::new(kind)` and `MessageUpdate::new` for partial objects. `Message.actor` identifies who added the bot, separately from its author. `Embed.audio.as_deref()` exposes the audio metadata.
- `ActionRow::Mixed` carries ordered buttons and menus. `MenuActionItemStyle::DANGER` has wire value 2, different from a danger button. Check the component type before interpreting style codes.

## Components

Run `cargo run --locked --example component_notice` in the repository. Build a notice from `CollapsibleBuilder` and `CollapsibleItemBuilder`. One layout holds 1–10 items. Expansion happens on the viewer's client. Put a menu in a section accessory or a row with up to five controls. Each menu accepts up to eight actions across all groups. Only the menu and its actions count against the 40-component budget, along with normal components and the collapsible itself. Use `MessageBuilder::components_v2` for both layouts.

Menu actions arrive as component interactions with type 26 and a custom ID. Link actions have no callback. Recheck permissions when processing the action and when saving the modal. A picker occupies one label slot and supports RGB 0 through 16777215. `ThumbnailBuilder::size` takes one of five sizes. Omitting the size preserves responsive large thumbnails.

## Permissions and verification

`RestClient::get_guild_member_permissions` and `get_guild_role_permissions` accept a guild ID and the target ID. The channel equivalents take a channel ID, the target ID and `Option<bool>` for implicit masking. Read the `permissions` bitfield on the result. The API comparison covers 238/238 documented REST routes and 79/79 gateway dispatch names against discord-api-docs 5d4d536. It does not measure source lines. See the [testing guide](#/docs/guide/testing-and-coverage).
