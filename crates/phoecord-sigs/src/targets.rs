//! The in-process transport's hook targets on one Desktop Phoenix image, found structurally:
//! the HTTP transport (`send`, the response future's vtable, the request and response layouts),
//! the host allocator shims, the gateway's inflater, per-frame handler, encoder and `send_text`,
//! and the two functions a next-frame callback is asked for with.
//!
//! Every address is an RVA (relative to the image base), so a result found in one process, or in
//! the exe on disk, is reused in another at a different base. Each target is located on its own:
//! a miss turns off only what needs it. [`Targets`] serializes, for the loader's per-build cache,
//! which trusts an entry only when [`crate::SOURCE`] (the locators' source hash) matches.

use crate::{
    Found,
    index::{Index, Isa},
    locate::{
        CodePatch,
        autocomplete::Autocomplete,
        calls::CallButtons,
        channel::SidebarWidths,
        chat::PaneCommands,
        composer_draft::ComposerDraft,
        ctrl_enter::CtrlEnter,
        edit_last::EditLast,
        elements::{ElementIds, ElementLayout, ElementRules},
        folder_icon::FolderGrid,
        frames::WindowRefresh,
        friends_page::{FriendsPage, TabLabel},
        home_nav::{NavSlot, Row},
        http::{RequestLayout, ResponseLayout},
        loading_tip::LoadingTip,
        mana_theme::ManaTheme,
        media_viewer::AvatarViewer,
        member_header::MemberHeader,
        mention_avatars::MentionAvatars,
        message::UpdateParse,
        mosaic::Mosaic,
        panel_height::PanelHeight,
        quick_switcher::QuickSwitcher,
        reactions::{BurstPicker, BurstToggle},
        settings_menu::SettingsMenu,
        settings_page::SettingsPageFns,
        sounds::SoundCommands,
        system_badge::TrayIcon,
        text_selection::TextSelection,
        transport,
        voice_join::VoiceJoin,
        voice_name_view::VoiceNameView,
        voice_user_row::VoiceUserRow,
    },
};

/// `send` and what it reads and returns.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Http {
    /// Entry of `ReqwestTransport::send`.
    pub send: usize,
    /// The response future's vtable; `poll` is its slot `+0x18`.
    pub poll_vtable: usize,
    /// The `poll` function that slot holds.
    pub poll: usize,
    /// Where `send`'s request keeps its body, URL and method.
    pub request: RequestLayout,
    /// How `poll` hands back an answer, or why it was not decoded.
    pub response: Found<ResponseLayout>,
}

/// The host's `__rust_alloc` and `__rust_dealloc`, both or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Allocator {
    pub alloc: usize,
    pub dealloc: usize,
}

/// The client's overlay render, `Workspace::render_overlays`: a function the UI thread runs while
/// it draws the main window, with the window and its `&mut Context` as its last two arguments.
/// The theme hook applies a theme there, where the client's `&mut App` is at hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OverlayRender {
    pub render: usize,
    /// How many arguments it takes counting the return slot first: five, four from build 2383.
    pub args: usize,
}

/// The names [`Targets::report`] prints, the signature names of `signatures/*.toml` where one
/// exists, in its order.
pub const NAMES: &[&str] = &[
    "http_send",
    "http_poll",
    "http request layout",
    "http response layout",
    "rust_alloc",
    "rust_dealloc",
    "gateway_inflate",
    "gateway_frame",
    "gateway_send",
    "gateway_send_text",
    "frame_schedule",
    "app_notify",
    "bytes_static_vtable",
    "client_state",
    "mana_theme",
    "overlay_render",
    "message update parse",
];

/// Every target, each located on its own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Targets {
    pub http: Found<Http>,
    pub allocator: Found<Allocator>,
    pub gateway_frames: Found<transport::GatewayFrames>,
    pub gateway_send: Found<usize>,
    pub gateway_send_text: Found<usize>,
    /// `schedule`, `closure_vtable` and `notify` are RVAs; `callbacks` is a field offset.
    pub frames: Found<transport::FrameRequests>,
    /// `bytes`'s static `Bytes` vtable, for replacing a request body.
    pub bytes_static: Found<usize>,
    /// The `ClientState` serializer `IDENTIFY` carries (the `full_ready` hook).
    pub client_state: Found<transport::ClientStateSerializer>,
    /// The client's theme global: every function is an RVA, `size`, `colors_size` and `layout`
    /// are sizes and offsets read from its code.
    pub mana_theme: Found<ManaTheme>,
    /// Where the theme hook applies a theme on the UI thread.
    pub overlay_render: Found<OverlayRender>,
    /// The client behaviour switches of the 2.4.23 plugins, each on its own.
    pub tweaks: Tweaks,
    /// The DM header's call buttons function ([`CallButtons`]), `func`'s RVA; NoAccidentalCalls
    /// (2.4.23) replaces the whole function. Kept apart from [`Targets::report`] like `tweaks`:
    /// a plugin's miss is not a failed build check.
    pub calls: Found<CallButtons>,
    /// `ChannelSidebar::column`'s RVA (`locate::channel::channel_sidebar`); CollapseChannels
    /// (2.4.23) replaces the whole function. Kept apart from [`Targets::report`] like `tweaks`.
    pub collapse_channels: Found<usize>,
    /// What sizes the server rail and the channel column (`locate::channel::sidebar_widths`), as
    /// RVAs; CollapsibleUI answers for a hidden list in them. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    #[serde(default = "sidebar_widths_not_run")]
    pub sidebar_widths: Found<SidebarWidths>,
    /// The sender of the app sounds' commands and their layout (`locate::sounds`), `send` as an
    /// RVA; NotificationVolume (P.103) turns the volume down in them. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    #[serde(default = "sounds_not_run")]
    pub sounds: Found<SoundCommands>,
    /// What gives the connecting screen its tip (`locate::loading_tip`), `pick` as an RVA;
    /// LoadingQuotes (P.78) answers in its place. Kept apart from [`Targets::report`] like
    /// `tweaks`.
    #[serde(default = "loading_tip_not_run")]
    pub loading_tip: Found<LoadingTip>,
    /// The picker's GIF send (`locate::gif_send`), which GifPaste takes. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    pub gif_send: Found<usize>,
    /// The reaction picker's Super Reaction toggle (`locate::reactions::burst_toggle`), `model`
    /// and a `New` picker constructor as RVAs; SuperReactionTweaks (P.45) turns it on. Kept apart from [`Targets::report`]
    /// like `tweaks`.
    #[serde(default = "burst_toggle_not_run")]
    pub burst_toggle: Found<BurstToggle>,
    /// The chat autocomplete's emoji collect step and its match layout (`locate::autocomplete`),
    /// `build` and `collect` as RVAs; NoServerEmojis (P.39) takes custom emoji out of the matches
    /// before the step collects them. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "autocomplete_not_run")]
    pub autocomplete: Found<Autocomplete>,
    /// The quick switcher's search and how its rows are laid out (`locate::quick_switcher`),
    /// `search` and `drop_row` as RVAs; QuickSwitcherFilter (P.108) moves other people's rows
    /// down, or takes them out, as it returns. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "quick_switcher_not_run")]
    pub quick_switcher: Found<QuickSwitcher>,
    /// The Friends page's list, its rows and its tabs' texts (`locate::friends_page`), `list`,
    /// `gather` and `label.text` as RVAs; BetterFriendList orders the rows as they are gathered.
    /// Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "friends_page_not_run")]
    pub friends_page: Found<FriendsPage>,
    /// The check the Up arrow asks of each message (`locate::edit_last`), `check` as an RVA;
    /// MessageLogger answers no for a message it keeps after its deletion. macOS only. Kept apart
    /// from [`Targets::report`] like `tweaks`.
    #[serde(default = "edit_last_not_run")]
    pub edit_last: Found<EditLast>,
    /// The join functions a sidebar voice channel click reaches (`locate::voice_join`), as RVAs;
    /// VoiceChatDoubleClick (P.74) skips a single click. Kept apart from [`Targets::report`] like
    /// `tweaks`.
    pub voice_join: Found<VoiceJoin>,
    /// The "switch voice channel?" check (`locate::voice_switch`), as an RVA; VoiceChatDoubleClick
    /// answers no to it so the first click of a double click is not taken by the confirmation.
    #[serde(default = "voice_switch_not_run")]
    pub voice_switch: Found<crate::locate::voice_switch::SwitchConfirm>,
    /// The handler every keybind key reaches (`locate::global_key`, Windows), as an RVA; the
    /// loader lets a mouse button press heard by the OS-wide listener through while the client's
    /// window is in front, which the fullscreen stream viewer needs for push-to-talk.
    #[serde(default = "global_key_not_run")]
    pub global_key: Found<usize>,
    /// The dispatcher, focus observer, message box render and `Div::id` CtrlEnterSend (P.87) hooks
    /// (`locate::ctrl_enter`), as RVAs; the layouts are offsets. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    pub ctrl_enter: Found<CtrlEnter>,
    /// Where a rich-text editor keeps its selection (`locate::text_selection`), offsets in its
    /// state; ComposerSelect (P.88) reads the caret there. Kept apart from [`Targets::report`]
    /// like `tweaks`.
    #[serde(default = "text_selection_not_run")]
    pub text_selection: Found<TextSelection>,
    /// Discord's parse of a `MESSAGE_UPDATE` (`locate::message::update_parse`, an RVA) and where
    /// its `Message` keeps its id, channel and edit time; HideMedia's stickers (`message_whole`).
    /// x86-64 only. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "update_parse_not_run")]
    pub message_update_parse: Found<UpdateParse>,
    /// Where the message box's draft is on macOS arm64 (`locate::composer_draft`), offsets only;
    /// CharacterCounter reads it there. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "composer_draft_not_run")]
    pub composer_draft: Found<ComposerDraft>,
    /// GPUI's `TextSystem::resolve_font` RVA (`locate::resolve_font`); FontChanger (2.4.27)
    /// rewrites the family it is given. Kept apart from [`Targets::report`] like `tweaks`.
    pub resolve_font: Found<usize>,
    /// The chat pane's reply and edit commands (`locate::chat::pane_commands`), as RVAs;
    /// MessageClickActions (2.4.18) runs them on a double click. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    pub pane_commands: Found<PaneCommands>,
    /// The builder of the menu on a person (`locate::menu::user_menu_builder`), an RVA: it takes the
    /// person's id in its first argument after the return slot and the server's in the third; the
    /// user context menu hook reads them there. Kept apart from [`Targets::report`] like `tweaks`.
    pub user_menu: Found<usize>,
    /// The server list's entry function and render (`locate::rail`); the plugin buttons under
    /// Home (2.4.24). Kept apart from [`Targets::report`] like `tweaks`.
    pub rail: Found<Rail>,
    /// The server list in a row (HorizontalServerList).
    pub server_row: Found<ServerRow>,
    /// Its render and its open folder's area where they give UI nodes back, as RVAs: `server_row`
    /// misses there, and nothing hooks these yet (#1646).
    #[serde(default = "server_row_nodes_not_run")]
    pub server_row_nodes: Found<crate::locate::server_row::RailNodes>,
    /// What opens and closes a server folder, and where a server keeps its id
    /// (`locate::folder_switch`): BetterFolders' settings that open and close folders.
    #[serde(default = "folder_switch_not_run")]
    pub folder_switch: Found<crate::locate::folder_switch::FolderSwitch>,
    /// What gives the server list's entries their tooltips, with the argument their side is.
    pub rail_tooltips: Found<Vec<crate::locate::server_row::Tooltip>>,
    /// The server that is open, as the server list keeps it (`locate::rail::open_server`): the
    /// entry function, which reads it, as an RVA, and where `Rail` keeps it. The member list's
    /// marks (ForceOwnerCrown, ShowHiddenThings) read the server from it. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    #[serde(default = "open_server_not_run")]
    pub open_server: Found<OpenServer>,
    /// What draws a server's tooltip in the server list (`locate::server_tooltip`): the render's RVA
    /// and where its `self` keeps the server's id. MemberCount's counts (P.81) are put under the
    /// tooltip's line. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "server_tooltip_not_run")]
    pub server_tooltip: Found<ServerTooltip>,
    /// The message's media mosaic (`locate::mosaic::mosaic`), `func` and `child` as RVAs;
    /// NoMosaic (2.4.15) detours `func`. Kept apart from [`Targets::report`] like `tweaks`.
    pub mosaic: Found<Mosaic>,
    /// The grid a collapsed server folder draws its servers' icons in (`locate::folder_icon`),
    /// checked for the arguments a Win64 hook takes, its functions as RVAs; PlainFolderIcon (P.67)
    /// detours `grid`. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "folder_grid_not_run")]
    pub folder_grid: Found<FolderGrid>,
    /// The chat model's markup walk, its text run push, its inline item push and the custom emoji
    /// URL (`locate::mention_avatars`), as RVAs; MentionAvatars (P.36) detours `run_push` and
    /// `emoji_url`. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "mention_avatars_not_run")]
    pub mention_avatars: Found<MentionAvatars>,
    /// The drawing of a frame on Windows (`locate::frame_draw`), as an RVA; `Err` elsewhere.
    pub frame_draw: Found<usize>,
    /// The wrapper of `ITaskbarList3::SetOverlayIcon` (`locate::system_badge`), as an RVA;
    /// NoSystemBadge (P.64) detours it so the taskbar button gets no unread overlay. Kept apart
    /// from [`Targets::report`] like `tweaks`.
    #[serde(default = "not_run")]
    pub taskbar_overlay: Found<usize>,
    /// The tray icon's picture picker (`locate::system_badge`), as an RVA, and its unread and plain
    /// states; NoSystemBadge (P.64) detours it so the tray keeps its plain picture. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    #[serde(default = "tray_icon_not_run")]
    pub tray_icon: Found<TrayIcon>,
    /// The member list's role group header builder and the item builder calling it
    /// (`locate::member_header`), as RVAs; RoleColorEverywhere's `memberList` (P.57) detours
    /// `builder`. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "member_header_not_run")]
    pub member_header: Found<MemberHeader>,
    /// The channel list's voice user row builder, its theme lookup and the name colour's palette
    /// offset (`locate::voice_user_row`), as RVAs; RoleColorEverywhere's `voiceUsers` (P.97)
    /// detours `builder`. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "voice_user_row_not_run")]
    pub voice_user_row: Found<VoiceUserRow>,
    /// The render of a voice user's name in the new channel list (`locate::voice_name_view`), its
    /// theme lookup and the name colour's palette offset, as RVAs; `voiceUsers` (P.97) detours
    /// `render`. A build without the new list has none. Kept apart from [`Targets::report`] like
    /// `tweaks`.
    #[serde(default = "voice_name_view_not_run")]
    pub voice_name_view: Found<VoiceNameView>,
    /// The message hover bar's builder, wrapper, native button builder and append
    /// (`locate::hover_bar::hover_bar`) with the node calls that add to it, as RVAs;
    /// Translate's button in the native hover bar (P.96) detours `build` and `wrap`. Kept apart
    /// from [`Targets::report`] like `tweaks`.
    #[serde(default = "hover_bar_not_run")]
    pub hover_bar: Found<crate::locate::hover_bar::HoverBar>,
    /// The builder of the media viewer's start for an avatar (`locate::media_viewer`), `build` as
    /// an RVA, and where its flags sit; ViewIcons (P.1) turns copy and save on once it returns.
    /// Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "avatar_viewer_not_run")]
    pub avatar_viewer: Found<AvatarViewer>,
    /// The settings cog's right-click menu (`locate::settings_menu`), its functions as RVAs;
    /// BetterSettings' `organizeMenu` (P.76) points `finish_call` at its own function. Kept apart
    /// from [`Targets::report`] like `tweaks`.
    #[serde(default = "settings_menu_not_run")]
    pub settings_menu: Found<SettingsMenu>,
    /// The image element's `into_any_element` (`locate::image::image_into_any`, #438) as an RVA,
    /// and the element's size: the loader's `element_image_into_any` in place of a per-build
    /// signature, taken only when the size is the one the loader builds.
    pub image_into_any: Found<(usize, usize)>,
    /// Each view render of [`crate::locate::views::VIEW_TYPES`] by its loader name, as an RVA
    /// (2.4.30): the loader's `*_render` targets in place of per-build signatures.
    #[serde(default)]
    pub view_renders: Vec<(String, Found<usize>)>,
    /// The names of the signature table that a structural locator also finds
    /// ([`crate::table`]), for builds without a table of their own.
    #[serde(default)]
    pub table: Vec<(String, Found<usize>)>,
    /// The struct layouts the hooks read ([`crate::table::Layouts`]).
    pub layouts: crate::table::Layouts,
    /// What PhoeCord's settings page hooks and calls, as RVAs
    /// ([`crate::locate::settings_page`]), where the loader's own AOBs miss (Discord 2.0.x).
    #[serde(default = "settings_page_not_run")]
    pub settings_page: Found<SettingsPageFns>,
    /// The `ClientAccessGate` read (`locate::access_gate`), an RVA: the loader patches it to
    /// [`crate::locate::NO_GATE`] so Phoenix's sign-in path always sees "no gate" (P.89, the macOS
    /// access screen; Windows has its own early hook, `hooks::access_gate`). Kept apart from
    /// [`Targets::report`] like `tweaks`: a miss turns this one feature off, it is not a failed
    /// build check.
    #[serde(default = "access_gate_not_run")]
    pub access_gate: Found<usize>,
    /// `client_access::enforced` (`locate::access_enforced`), an RVA: while it answers true the
    /// client drops every message alert. On macOS the loader patches it to
    /// [`crate::locate::RETURN_FALSE`] so a gated account, once past the access screen, still gets
    /// its alerts. Kept apart from [`Targets::report`] like `access_gate`.
    #[serde(default = "access_gate_not_run")]
    pub access_enforced: Found<usize>,
    /// The access module's "are message alerts held?" (`locate::alert_hold`), an RVA: on Windows,
    /// Linux and macOS the loader answers it with "no", so an account past the access screen still gets
    /// its alerts (#1096). Kept apart from [`Targets::report`] like `access_gate`.
    #[serde(default = "access_gate_not_run")]
    pub alert_hold: Found<usize>,
    /// The inlined copies of `client_access::enforced` when it has no function of its own
    /// (arm64 2.0.101652, `locate::access_enforced_inlined`), as the RVAs of the `ldrb` of the
    /// flag in each: the loader rewrites each with [`crate::locate::flag_set`].
    #[serde(default = "access_inlined_not_run")]
    pub access_enforced_inlined: Found<Vec<usize>>,
    /// Discord's build-expiry state (`locate::build_expiry`), as RVAs: `state` is where `tail`'s
    /// `len` bytes ("not expiring") are written when `[phoenix] no_expiry` is on. Kept apart from
    /// [`Targets::report`] like `access_gate`.
    #[serde(default = "build_expiry_not_run")]
    pub build_expiry: Found<crate::locate::build_expiry::BuildExpiry>,
    /// GPUI's container layout and the window's element ID stack (`locate::elements`, from
    /// The reference mod's element rules): `layout.div_layout` and `layout.children_layout` as RVAs, the
    /// rest offsets. The element ID recorder (`hooks::element_ids`) hooks `div_layout` while it
    /// records. Kept apart from [`Targets::report`] like `tweaks`.
    #[serde(default = "element_ids_not_run")]
    pub element_ids: Found<ElementIds>,
    /// Everything the element rules engine hooks and writes (`locate::elements::element_rules`,
    /// from the reference mod's element rules): its code addresses ([`ElementRules::code`]) as RVAs, the
    /// rest offsets; `svg`, `nodes` and `paints` each may miss alone. Kept apart from
    /// [`Targets::report`] like `element_ids`.
    #[serde(default = "element_rules_not_run")]
    pub element_rules: Found<ElementRules>,
    /// GPUI's `TextSystem::add_fonts` RVA (`locate::add_fonts`): a theme's `@font-face` files are
    /// handed to it. Kept apart from [`Targets::report`] like `element_ids`.
    #[serde(default = "not_run")]
    pub add_fonts: Found<usize>,
    /// What picks a display name's font (`locate::name_font`): Discord keeps the widths of names by
    /// the family it names, so a theme's `@font-face` family goes there too. Kept apart from
    /// [`Targets::report`] like `element_ids`.
    #[serde(default = "not_run")]
    pub name_font: Found<usize>,
    /// GPUI's inlined `Window::refresh` (`locate::frames::window_refresh`): `set_dirty` as an RVA,
    /// the window's `invalidator` and `refreshing` offsets. The element rules engine refreshes the
    /// window when its rules change, so views GPUI caches render with them at once. Kept apart from
    /// [`Targets::report`] like `element_ids`.
    #[serde(default = "window_refresh_not_run")]
    pub window_refresh: Found<WindowRefresh>,
    /// The user panel's height the sidebar's lists leave room for
    /// (`locate::panel_height::panel_height`, Windows and Linux): `scale` and `scale_key` as RVAs,
    /// the rest offsets. SpotifyControls' card adds its own height there. Kept apart from
    /// [`Targets::report`] like `element_ids`.
    #[serde(default = "panel_height_not_run")]
    pub panel_height: Found<PanelHeight>,
    /// GPUI's `TaffyLayoutEngine::layout_bounds` RVA (`locate::elements::layout_bounds`): the
    /// element ID recorder reads each container's laid-out bounds from what it returns. Kept apart
    /// from [`Targets::report`] like `element_ids`.
    #[serde(default = "not_run")]
    pub layout_bounds: Found<usize>,
    /// GPUI's `App::read_from_primary` RVA (`locate::middle_paste::read_from_primary`): with
    /// NoMiddleClickPaste (P.38) on and `pasteScope = "always"`, the Linux loader overwrites it with
    /// [`crate::locate::middle_paste::X86_NO_PRIMARY`], so no middle click pastes. Kept apart from
    /// [`Targets::report`] like `access_gate`.
    #[serde(default = "not_run")]
    pub read_from_primary: Found<usize>,
    /// The rich-text field's middle press (`locate::middle_paste::middle_press`): `press` as an
    /// RVA, the rest offsets. NoMiddleClickPaste's `pasteScope = "focus"` hooks it. Kept apart
    /// like `read_from_primary`.
    #[serde(default = "middle_press_not_run")]
    pub middle_press: Found<crate::locate::middle_paste::MiddlePress>,
    /// The client's text area of several lines (`locate::fields::text_area`): the Quick CSS
    /// editor. Its functions as RVAs. Kept apart from [`Targets::report`] like `element_ids`.
    #[serde(default = "text_area_not_run")]
    pub text_area: Found<crate::locate::fields::TextArea>,
    /// Where a bundled icon is asked for and read (`locate::svg::bundled_icons`), as RVAs: an icon
    /// pack answers there. Kept apart from [`Targets::report`] like `element_ids`.
    #[serde(default = "bundled_icons_not_run")]
    pub bundled_icons: Found<crate::locate::svg::BundledIcons>,
    /// Where a standard emoji's picture is read, its names and the picker's sheets
    /// (`locate::emoji_art`), as RVAs: EmojiSet answers there. Kept apart from
    /// [`Targets::report`] like `element_ids`.
    #[serde(default = "emoji_art_not_run")]
    pub emoji_art: Found<crate::locate::emoji_art::EmojiArt>,
}

fn emoji_art_not_run() -> Found<crate::locate::emoji_art::EmojiArt> {
    Err("not located by this locator code".to_owned())
}

fn text_area_not_run() -> Found<crate::locate::fields::TextArea> {
    Err("not located by this locator code".to_owned())
}

fn bundled_icons_not_run() -> Found<crate::locate::svg::BundledIcons> {
    Err("not located by this locator code".to_owned())
}

fn voice_switch_not_run() -> Found<crate::locate::voice_switch::SwitchConfirm> {
    Err("not located by this locator code".to_owned())
}

fn global_key_not_run() -> Found<usize> {
    Err("not located by this locator code".to_owned())
}

fn middle_press_not_run() -> Found<crate::locate::middle_paste::MiddlePress> {
    Err("not located by this locator code".to_owned())
}

fn panel_height_not_run() -> Found<PanelHeight> {
    Err("not located by this locator code".to_owned())
}

fn window_refresh_not_run() -> Found<WindowRefresh> {
    Err("not located by this locator code".to_owned())
}

fn element_rules_not_run() -> Found<ElementRules> {
    Err("not located by this locator code".to_owned())
}

fn element_ids_not_run() -> Found<ElementIds> {
    Err("not located by this locator code".to_owned())
}

fn text_selection_not_run() -> Found<TextSelection> {
    Err("not located by this locator code".to_owned())
}

fn update_parse_not_run() -> Found<UpdateParse> {
    Err("not located by this locator code".to_owned())
}

fn composer_draft_not_run() -> Found<ComposerDraft> {
    Err("not located by this locator code".to_owned())
}

fn burst_toggle_not_run() -> Found<BurstToggle> {
    Err("not located by this locator code".to_owned())
}

fn sidebar_widths_not_run() -> Found<SidebarWidths> {
    Err("not located by this locator code".to_owned())
}

fn loading_tip_not_run() -> Found<LoadingTip> {
    Err("not located by this locator code".to_owned())
}

fn sounds_not_run() -> Found<SoundCommands> {
    Err("not located by this locator code".to_owned())
}

fn autocomplete_not_run() -> Found<Autocomplete> {
    Err("not located by this locator code".to_owned())
}

fn quick_switcher_not_run() -> Found<QuickSwitcher> {
    Err("not located by this locator code".to_owned())
}

fn friends_page_not_run() -> Found<FriendsPage> {
    Err("not located by this locator code".to_owned())
}

fn edit_last_not_run() -> Found<EditLast> {
    Err("not located by this locator code".to_owned())
}

fn access_gate_not_run() -> Found<usize> {
    Err("not located by this locator code".to_owned())
}

fn access_inlined_not_run() -> Found<Vec<usize>> {
    Err("not located by this locator code".to_owned())
}

fn build_expiry_not_run() -> Found<crate::locate::build_expiry::BuildExpiry> {
    Err("not located by this locator code".to_owned())
}

fn settings_page_not_run() -> Found<SettingsPageFns> {
    Err("not located by this locator code".to_owned())
}

fn muted_badge_not_run() -> Found<Patch> {
    Err("not run on this cached result".into())
}

fn message_buttons_not_run() -> Found<Patch> {
    Err("not run on this cached result".into())
}

fn phone_mark_not_run() -> Found<Patch> {
    Err("not run on this cached result".into())
}

fn phone_marks_not_run() -> Found<Vec<Patch>> {
    Err("not run on this cached result".into())
}

fn on_mobile_not_run() -> Found<usize> {
    Err("not run on this cached result".into())
}

fn stream_gates_not_run() -> Found<Vec<Patch>> {
    Err("not run on this cached result".into())
}

fn stream_hd_not_run() -> Found<Patch> {
    Err("not run on this cached result".into())
}

fn animate_not_run() -> Found<Patch> {
    Err("not run on this cached result".into())
}

fn settings_fade_not_run() -> Found<[Patch; 3]> {
    Err("not run on this cached result".into())
}

fn settings_menu_not_run() -> Found<SettingsMenu> {
    Err("not located by this locator code".to_owned())
}

fn avatar_viewer_not_run() -> Found<AvatarViewer> {
    Err("not located by this locator code".to_owned())
}

fn member_header_not_run() -> Found<MemberHeader> {
    Err("not located by this locator code".to_owned())
}

fn voice_user_row_not_run() -> Found<VoiceUserRow> {
    Err("not located by this locator code".to_owned())
}

fn voice_name_view_not_run() -> Found<VoiceNameView> {
    Err("not located by this locator code".to_owned())
}

fn hover_bar_not_run() -> Found<crate::locate::hover_bar::HoverBar> {
    Err("not located by this locator code".to_owned())
}

fn mention_avatars_not_run() -> Found<MentionAvatars> {
    Err("not located by this locator code".to_owned())
}

fn not_run() -> Found<usize> {
    Err("not located by this locator code".to_owned())
}

fn tray_icon_not_run() -> Found<TrayIcon> {
    Err("not located by this locator code".to_owned())
}

fn folder_grid_not_run() -> Found<FolderGrid> {
    Err("not located by this locator code".to_owned())
}

fn folder_parts_not_run() -> Found<crate::locate::server_row::FolderParts> {
    Err("not run".into())
}

fn entry_parts_not_run() -> Found<crate::locate::server_row::EntryParts> {
    Err("not run".into())
}

fn server_row_nodes_not_run() -> Found<crate::locate::server_row::RailNodes> {
    Err("not located by this locator code".to_owned())
}

fn folder_switch_not_run() -> Found<crate::locate::folder_switch::FolderSwitch> {
    Err("not located by this locator code".to_owned())
}

fn open_server_not_run() -> Found<OpenServer> {
    Err("not located by this locator code".to_owned())
}

fn server_tooltip_not_run() -> Found<ServerTooltip> {
    Err("not located by this locator code".to_owned())
}

/// The server list's tooltip ([`crate::locate::server_tooltip::tooltip`]): `render` (an RVA) is
/// `fn(out: &mut Option<AnyElement>, &self, window, cx) -> out`, and `self` keeps the server's id
/// (a `u64`) at `guild`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerTooltip {
    pub render: usize,
    pub guild: isize,
}

/// Where the server list keeps the server that is open ([`crate::locate::rail::open_server`]):
/// an `Option<GuildId>` in `Rail`, its tag (1 when a server is open) a whole word at `field` and
/// the server's id at `field + 8`, read by the entry function `item` (an RVA), whose second
/// argument is the `Rail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OpenServer {
    pub item: usize,
    pub field: isize,
}

/// The server list's entry function and render, with where its list state sits (RVAs and field
/// offsets, [`crate::locate::rail`]): the buttons under Home (2.4.24) draw in the entry function
/// and make the list measure its entries anew from the render.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rail {
    /// `fn(out, &Rail, index, u32, bool, window, cx) -> out`, which draws entry `index`.
    pub item: usize,
    /// `fn(out, &Rail, window, cx) -> out`, the list's render.
    pub render: usize,
    /// Where `Rail` keeps its `ListState` (a pointer to the box of an `Rc<RefCell<_>>`).
    pub field: isize,
    /// Where that box keeps the `RefCell`'s borrow count.
    pub borrow: isize,
    /// `ListState::remeasure(&self)`.
    pub remeasure: usize,
}

/// What the server list in a row needs besides [`Rail`] ([`crate::locate::server_row`]), code as
/// RVAs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerRow {
    pub folders: crate::locate::server_row::Folders,
    /// The closure that sizes an open folder's servers.
    pub area: usize,
    /// Whether [`ServerRow::area`] is `fn(node, &captures) -> node` (Canary 2.0.102272 and later)
    /// and not `fn(out, div, &captures) -> out`.
    #[serde(default)]
    pub area_node: bool,
    /// The calls that put an open folder together, where it is made of nodes.
    #[serde(default = "folder_parts_not_run")]
    pub parts: Found<crate::locate::server_row::FolderParts>,
    /// The calls that make elements of the list's line and entries, where they are nodes.
    #[serde(default = "entry_parts_not_run")]
    pub entries: Found<crate::locate::server_row::EntryParts>,
    /// The folder's open transition.
    pub transition: usize,
    pub width: crate::locate::server_row::RailWidth,
}

/// A one-instruction rewrite of the client's code ([`CodePatch`] with its site as an RVA): `len`
/// bytes at `site`, `shipped` as the build has them and `patched` as the plugin wants them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Patch {
    pub site: usize,
    pub len: usize,
    pub shipped: [u8; 8],
    pub patched: [u8; 8],
}

impl Patch {
    fn of(found: CodePatch, rva: impl Fn(usize) -> usize) -> Patch {
        Patch {
            site: rva(found.site),
            len: found.len,
            shipped: found.shipped,
            patched: found.patched,
        }
    }

    /// The bytes the build has at `site`.
    pub fn shipped(&self) -> &[u8] {
        &self.shipped[..self.len.min(8)]
    }

    /// The bytes that replace them.
    pub fn patched(&self) -> &[u8] {
        &self.patched[..self.len.min(8)]
    }
}

/// What the 2.4.23 plugins that change the client's behaviour patch or replace, each located on
/// its own: a miss turns off only the plugin (or the switch) that needs it. RVAs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tweaks {
    /// SpotifyTweaks `keepPlayingInVoice`: the entry of the function that pauses Spotify after
    /// 30 s of talking in voice, made to return at once.
    pub spotify_auto_pause: Found<Patch>,
    /// SpotifyTweaks `keepActivityWhenIdle`: the presence builder's idle test, made to keep the
    /// Spotify activity.
    pub spotify_idle_activity: Found<Patch>,
    /// MoreQuickReactions: the RVA of the message hover bar's quick reaction count (the `3` of its
    /// `take(3)`) and the four code bytes that hold it — an `imm32` on x86-64, a `movz` on arm64.
    /// The count is set from config, so the loader rewrites these bytes rather than sigs building a
    /// finished patch.
    pub quick_reactions: Found<(usize, [u8; 4])>,
    /// SendAndForget: the entry of the function the forward dialog calls to open the one
    /// destination's channel, made to return at once.
    pub stay_after_forward: Found<Patch>,
    /// HideComposerButtons `gift`: the branch that leaves the chat bar's Nitro gift button out,
    /// made unconditional.
    pub composer_gift: Found<Patch>,
    /// AlwaysExpandRoles: the two patches that draw every role of a profile popout and leave
    /// out the "View All Roles" button (`locate::profile_roles`), in the order to write them.
    pub expand_roles: Found<[Patch; 2]>,
    /// DisableCallIdle `dmCall`: the entry of the solo DM call timer's `poll`, made to end its
    /// future at once.
    pub call_idle_dm: Found<Patch>,
    /// DisableCallIdle `guildAfk`: the entries of the server AFK move and disconnect timers'
    /// `poll`s, made to end their futures at once, in that order.
    pub call_idle_afk: Found<[Patch; 2]>,
    /// NoPendingCount `hideFriendRequestsCount`: the friend requests count made to answer 0, at
    /// its entry on x86-64, and on macOS arm64 at the end of it and of the Home count's and badge's
    /// copies of it (`locate::counts::friend_requests_patches`), in that order.
    pub no_friend_count: Found<Vec<Patch>>,
    /// NoAnimations `messageFade`: the two calls to Mana's instant-motion check in the message
    /// arrival and deleted row renders, made to answer true, in that order.
    pub no_message_fade: Found<[Patch; 2]>,
    /// NoOnboardingDelay: the two 3-second waits of a server's onboarding page, made zero
    /// (`locate::onboarding`), in address order.
    pub onboarding_delay: Found<[Patch; 2]>,
    /// ColorSighted: what shapes a status mark made to see every status as online
    /// (`locate::color_sighted`): on x86-64 the hole of a mark at rest, then the two patches of
    /// its animation; on arm64 the animation's two only.
    pub status_shape: Found<Vec<Patch>>,
    /// DontRoundMyTimestamps: relative timestamps rounded down (`locate::relative_time`), the
    /// six rounds of `relativeTime` (on Linux their one load of `round`) and the next-change one
    /// made `floor`, then its `0.5` read at a `1.0`, in that order.
    pub round_down: Found<Vec<Patch>>,
    /// MutedServersActivityBadge: the server activity summary made to treat a muted server as any
    /// other (`locate::muted_media`).
    #[serde(default = "muted_badge_not_run")]
    pub muted_badge: Found<Patch>,
    /// ShowAllMessageButtons: the message hover bar's extra buttons without Shift
    /// (`locate::message_buttons`).
    #[serde(default = "message_buttons_not_run")]
    pub message_buttons: Found<Patch>,
    /// PlatformIndicators: an avatar's phone mark in every status (`locate::phone_mark`), one
    /// patch per avatar body.
    #[serde(default = "phone_marks_not_run")]
    pub phone_mark: Found<Vec<Patch>>,
    /// The same on the client's second avatar (`locate::phone_mark::any_status_view`).
    #[serde(default = "phone_mark_not_run")]
    pub phone_mark_view: Found<Patch>,
    /// The function drawing the second avatar's mark while it changes
    /// (`locate::phone_mark::mark_shape`), as an RVA. Not a patch.
    #[serde(default = "on_mobile_not_run")]
    pub mark_shape: Found<usize>,
    /// The one drawing it the rest of the time (`locate::phone_mark::mark_at_rest`), as an RVA.
    /// Not a patch.
    #[serde(default = "on_mobile_not_run")]
    pub mark_at_rest: Found<usize>,
    /// PlatformIndicators: the client's own `is_on_mobile(state, user)` (`locate::phone_mark`), as
    /// an RVA. Not a patch.
    #[serde(default = "on_mobile_not_run")]
    pub on_mobile: Found<usize>,
    /// StreamerModeOnStream: the client's own `set_streamer_mode(enabled, automatic, cx)`
    /// (`locate::streamer_mode`), which `Host::set_streamer_mode` calls. Not a patch.
    pub streamer_mode: Found<usize>,
    /// InstantScreenshare: the client's own Go Live start and stop (`locate::go_live`), as RVAs.
    /// Not a patch; here so a miss is no failed build check.
    #[serde(default = "go_live_not_run")]
    pub go_live: Found<crate::locate::go_live::GoLive>,
    /// InstantScreenshare's `source` = a camera: the client's list of devices and the choice of
    /// one (`locate::go_live::cameras`), as RVAs. Not a patch.
    #[serde(default = "go_live_cameras_not_run")]
    pub go_live_cameras: Found<crate::locate::go_live::Cameras>,
    /// InstantScreenshare `autoMute` and `autoDeafen`: the client's own mute and deafen of
    /// yourself (`locate::self_mute`), as RVAs. Not a patch.
    #[serde(default = "self_mute_not_run")]
    pub self_mute: Found<crate::locate::self_mute::SelfMute>,
    /// FakeNitro `enableStreamQualityBypass`: one 4-byte patch per gated row of Phoenix's static
    /// `ApplicationStreamSettingRequirements` tables (`locate::stream::requirement_gates`), each
    /// opening the row's premium gates, in address order.
    #[serde(default = "stream_gates_not_run")]
    pub stream_gates: Found<Vec<Patch>>,
    /// FakeNitro `enableStreamQualityBypass`, the viewer tile's "HD" button: the premium check
    /// `can_use_hd_stream` answering true (`locate::stream::hd_gate_patch`), which the tile's
    /// quality state reads besides the tables above.
    #[serde(default = "stream_hd_not_run")]
    pub stream_hd: Found<Patch>,
    /// AlwaysAnimate: the `animate_emoji` setting's getter answering true
    /// (`locate::animate::emoji_patch`).
    #[serde(default = "animate_not_run")]
    pub animate_emoji: Found<Patch>,
    /// AlwaysAnimate: the `gif_auto_play` setting's getter answering true
    /// (`locate::animate::gif_patch`).
    #[serde(default = "animate_not_run")]
    pub animate_gifs: Found<Patch>,
    /// AlwaysAnimate: the `animate_stickers` setting's getter answering "always animate"
    /// (`locate::animate::sticker_patch`).
    #[serde(default = "animate_not_run")]
    pub animate_stickers: Found<Patch>,
    /// AlwaysAnimate: the profile banner's hover gate made to ask the media policy also for the
    /// DM's user profile panel (`locate::animate::hover_patch`, #1010).
    #[serde(default = "animate_not_run")]
    pub animate_hover: Found<Patch>,
    /// BetterSettings `disableFade`: the layer host's open, close and sidebar fade branches
    /// rewritten so the settings layers show and go at once (`locate::settings_fade`), in that
    /// order.
    #[serde(default = "settings_fade_not_run")]
    pub settings_fade: Found<[Patch; 3]>,
    /// MediaPlaybackSpeed: the video speed slider made to go from 0.25 to 3
    /// (`locate::playback_speed::video`).
    #[serde(default = "playback_speed_not_run")]
    pub video_speed: Found<Vec<Patch>>,
    /// MediaPlaybackSpeed: the voice message button made to go through eight speeds from 0.25 to
    /// 3 (`locate::playback_speed::voice`).
    #[serde(default = "playback_speed_not_run")]
    pub voice_speed: Found<Vec<Patch>>,
    /// The `Svg` element builders, as RVAs: what draws PhoeCord's icon buttons with the client's
    /// bundled icons (`locate::svg`). Not a patch; here so a miss is no failed build check.
    pub svg: Found<crate::locate::svg::SvgBuilders>,
    /// GPUI's `Img` builders (`locate::image`), as RVAs: `img(&str)` makes a picture from a URL
    /// the client's HTTP client loads, which the theme's background picture is drawn with where
    /// the client's own image element is not located (arm64). Not a patch; here so a miss is no
    /// failed build check.
    #[serde(default = "img_not_run")]
    pub img: Found<crate::locate::image::ImgBuilders>,
    /// HideNitroClutter: the Nitro Home row's slot above the DM list
    /// (`locate::home_nav`), its address and its `visible` function as RVAs (0 for none).
    #[serde(default = "nav_not_run")]
    pub nav_nitro: Found<NavSlot>,
    /// HideNitroClutter: the Shop row's slot.
    #[serde(default = "nav_not_run")]
    pub nav_shop: Found<NavSlot>,
    /// HideNitroClutter: the Quests row's slot.
    #[serde(default = "nav_not_run")]
    pub nav_quests: Found<NavSlot>,
    /// HideNitroClutter: the "In case you missed it" row's slot.
    #[serde(default = "nav_not_run")]
    pub nav_icymi: Found<NavSlot>,
}

fn playback_speed_not_run() -> Found<Vec<Patch>> {
    Err("not run on this cached result".into())
}

fn nav_not_run() -> Found<NavSlot> {
    Err("not run on this cached result".into())
}

fn go_live_not_run() -> Found<crate::locate::go_live::GoLive> {
    Err("not run on this cached result".into())
}

fn go_live_cameras_not_run() -> Found<crate::locate::go_live::Cameras> {
    Err("not run on this cached result".into())
}

fn self_mute_not_run() -> Found<crate::locate::self_mute::SelfMute> {
    Err("not run on this cached result".into())
}

fn img_not_run() -> Found<crate::locate::image::ImgBuilders> {
    Err("not run on this cached result".into())
}

/// The names [`Tweaks::report`] prints, in its order.
pub const TWEAK_NAMES: &[&str] = &[
    "spotify_auto_pause",
    "spotify_idle_activity",
    "quick_reactions",
    "stay_after_forward",
    "composer_gift",
    "expand_roles",
    "call_idle_dm",
    "call_idle_afk",
    "no_friend_count",
    "no_message_fade",
    "onboarding_delay",
    "status_shape",
    "round_down",
    "muted_badge",
    "message_buttons",
    "phone_mark",
    "phone_mark_view",
    "mark_shape",
    "mark_at_rest",
    "on_mobile",
    "streamer_mode",
    "go_live",
    "go_live_cameras",
    "self_mute",
    "stream_gates",
    "stream_hd",
    "animate_emoji",
    "animate_gifs",
    "animate_stickers",
    "animate_hover",
    "settings_fade",
    "video_speed",
    "voice_speed",
    "svg",
    "img",
    "nav_nitro",
    "nav_shop",
    "nav_quests",
    "nav_icymi",
];

impl Tweaks {
    /// Every tweak missed for the same reason.
    pub fn missed(why: &str) -> Tweaks {
        Tweaks {
            spotify_auto_pause: Err(why.to_owned()),
            spotify_idle_activity: Err(why.to_owned()),
            quick_reactions: Err(why.to_owned()),
            stay_after_forward: Err(why.to_owned()),
            composer_gift: Err(why.to_owned()),
            expand_roles: Err(why.to_owned()),
            call_idle_dm: Err(why.to_owned()),
            call_idle_afk: Err(why.to_owned()),
            no_friend_count: Err(why.to_owned()),
            no_message_fade: Err(why.to_owned()),
            onboarding_delay: Err(why.to_owned()),
            status_shape: Err(why.to_owned()),
            round_down: Err(why.to_owned()),
            muted_badge: Err(why.to_owned()),
            message_buttons: Err(why.to_owned()),
            phone_mark: Err(why.to_owned()),
            phone_mark_view: Err(why.to_owned()),
            mark_shape: Err(why.to_owned()),
            mark_at_rest: Err(why.to_owned()),
            on_mobile: Err(why.to_owned()),
            streamer_mode: Err(why.to_owned()),
            go_live: Err(why.to_owned()),
            go_live_cameras: Err(why.to_owned()),
            self_mute: Err(why.to_owned()),
            stream_gates: Err(why.to_owned()),
            stream_hd: Err(why.to_owned()),
            animate_emoji: Err(why.to_owned()),
            animate_gifs: Err(why.to_owned()),
            animate_stickers: Err(why.to_owned()),
            animate_hover: Err(why.to_owned()),
            settings_fade: Err(why.to_owned()),
            video_speed: Err(why.to_owned()),
            voice_speed: Err(why.to_owned()),
            svg: Err(why.to_owned()),
            img: Err(why.to_owned()),
            nav_nitro: Err(why.to_owned()),
            nav_shop: Err(why.to_owned()),
            nav_quests: Err(why.to_owned()),
            nav_icymi: Err(why.to_owned()),
        }
    }

    /// Runs every tweak's locator on `ix`; `rva` turns an address into an RVA.
    fn locate(ix: &Index<'_>, rva: impl Fn(usize) -> usize + Copy) -> Tweaks {
        use crate::locate::{
            animate, call_idle, color_sighted, composer, counts, forward, message_buttons,
            message_fade, muted_media, onboarding, phone_mark, playback_speed, profile_roles,
            reactions, relative_time, settings_fade, spotify, streamer_mode,
        };
        let go_live = crate::locate::go_live::go_live(ix);
        Tweaks {
            spotify_auto_pause: spotify::auto_pause(ix).map(|p| Patch::of(p, rva)),
            spotify_idle_activity: spotify::idle_activity(ix).map(|p| Patch::of(p, rva)),
            quick_reactions: reactions::quick_reaction_take(ix).and_then(|site| {
                let code: [u8; 4] = ix
                    .image
                    .read(site, 4)
                    .and_then(|b| b.try_into().ok())
                    .ok_or_else(|| format!("quick reaction count at {site:#x} unreadable"))?;
                Ok((rva(site), code))
            }),
            stay_after_forward: forward::stay_after_forward(ix).map(|p| Patch::of(p, rva)),
            composer_gift: composer::composer_gift(ix).map(|p| Patch::of(p, rva)),
            expand_roles: profile_roles::expand_roles(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            call_idle_dm: call_idle::dm_idle_patch(ix).map(|p| Patch::of(p, rva)),
            call_idle_afk: call_idle::guild_afk_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            no_friend_count: counts::friend_requests_patches(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            no_message_fade: message_fade::fade_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            onboarding_delay: onboarding::delay_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            status_shape: color_sighted::shape_patches(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            round_down: relative_time::floor_patches(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            muted_badge: muted_media::muted_patch(ix).map(|p| Patch::of(p, rva)),
            message_buttons: message_buttons::expanded_patch(ix).map(|p| Patch::of(p, rva)),
            phone_mark: phone_mark::any_status(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            phone_mark_view: phone_mark::any_status_view(ix).map(|p| Patch::of(p, rva)),
            mark_shape: phone_mark::mark_shape(ix).map(rva),
            mark_at_rest: phone_mark::mark_at_rest(ix).map(rva),
            on_mobile: phone_mark::on_mobile(ix).map(rva),
            streamer_mode: streamer_mode::set_streamer_mode(ix).map(rva),
            go_live_cameras: go_live
                .clone()
                .and_then(|go| crate::locate::go_live::cameras(ix, &go))
                .map(|c| c.map(rva)),
            go_live: go_live.map(|g| g.map(rva)),
            self_mute: crate::locate::self_mute::self_mute(ix).map(|m| m.map(rva)),
            stream_gates: crate::locate::stream::requirement_gates(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            stream_hd: crate::locate::stream::hd_gate_patch(ix).map(|p| Patch::of(p, rva)),
            animate_emoji: animate::emoji_patch(ix).map(|p| Patch::of(p, rva)),
            animate_gifs: animate::gif_patch(ix).map(|p| Patch::of(p, rva)),
            animate_stickers: animate::sticker_patch(ix).map(|p| Patch::of(p, rva)),
            animate_hover: animate::hover_patch(ix).map(|p| Patch::of(p, rva)),
            settings_fade: settings_fade::fade_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            video_speed: playback_speed::video(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            voice_speed: playback_speed::voice(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            svg: crate::locate::svg::svg_builders(ix).map(|s| crate::locate::svg::SvgBuilders {
                new: rva(s.new),
                path: rva(s.path),
                into_any: rva(s.into_any),
                ..s
            }),
            img: crate::locate::gpui::gpui(ix)
                .and_then(|gpui| crate::locate::gpui_layout::gpui_layouts(ix, &gpui))
                .and_then(|layouts| {
                    crate::locate::image::img_builders(ix, layouts.div.interactivity_size)
                })
                .map(|i| crate::locate::image::ImgBuilders {
                    new: rva(i.new),
                    into_any: rva(i.into_any),
                    inline_media: i.inline_media.map(rva),
                    inline_prepaint: i.inline_prepaint.map(rva),
                    ..i
                }),
            nav_nitro: nav(ix, Row::Nitro, rva),
            nav_shop: nav(ix, Row::Shop, rva),
            nav_quests: nav(ix, Row::Quests, rva),
            nav_icymi: nav(ix, Row::Icymi, rva),
        }
    }

    /// One line per tweak, `(name, Ok(RVA) or Err(why))`, in [`TWEAK_NAMES`]' order. Kept apart
    /// from [`Targets::report`]: a plugin's miss is not a failed build check.
    pub fn report(&self) -> Vec<(&'static str, Result<String, String>)> {
        let patch = |p: &Found<Patch>| {
            p.as_ref()
                .map(|p| {
                    format!(
                        "{:#010x} {:02x?} -> {:02x?}",
                        p.site,
                        p.shipped(),
                        p.patched()
                    )
                })
                .map_err(Clone::clone)
        };
        let pair = |p: &Found<[Patch; 2]>| {
            p.as_ref()
                .map(|[a, b]| {
                    let one = |p: &Patch| {
                        format!(
                            "{:#010x} {:02x?} -> {:02x?}",
                            p.site,
                            p.shipped(),
                            p.patched()
                        )
                    };
                    format!("{}; {}", one(a), one(b))
                })
                .map_err(Clone::clone)
        };
        // The first site and how many: most of a speed list's patches are its numbers.
        let sites = |p: &Found<Vec<Patch>>| {
            p.as_ref()
                .map(|all| {
                    let first = all.first().map_or(0, |p| p.site);
                    format!("{first:#010x} and {} more", all.len().saturating_sub(1))
                })
                .map_err(Clone::clone)
        };
        vec![
            ("spotify_auto_pause", patch(&self.spotify_auto_pause)),
            ("spotify_idle_activity", patch(&self.spotify_idle_activity)),
            (
                "quick_reactions",
                self.quick_reactions
                    .as_ref()
                    .map(|(site, code)| format!("{site:#010x} {code:02x?}"))
                    .map_err(Clone::clone),
            ),
            ("stay_after_forward", patch(&self.stay_after_forward)),
            ("composer_gift", patch(&self.composer_gift)),
            ("expand_roles", pair(&self.expand_roles)),
            ("call_idle_dm", patch(&self.call_idle_dm)),
            ("call_idle_afk", pair(&self.call_idle_afk)),
            (
                "no_friend_count",
                self.no_friend_count
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| format!("{:#010x}", p.site))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .map_err(Clone::clone),
            ),
            ("no_message_fade", pair(&self.no_message_fade)),
            ("onboarding_delay", pair(&self.onboarding_delay)),
            (
                "status_shape",
                self.status_shape
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| {
                                format!(
                                    "{:#010x} {:02x?} -> {:02x?}",
                                    p.site,
                                    p.shipped(),
                                    p.patched()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .map_err(Clone::clone),
            ),
            (
                "round_down",
                self.round_down
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| {
                                format!(
                                    "{:#010x} {:02x?} -> {:02x?}",
                                    p.site,
                                    p.shipped(),
                                    p.patched()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .map_err(Clone::clone),
            ),
            ("muted_badge", patch(&self.muted_badge)),
            ("message_buttons", patch(&self.message_buttons)),
            (
                "phone_mark",
                self.phone_mark
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| {
                                format!(
                                    "{:#010x} {:02x?} -> {:02x?}",
                                    p.site,
                                    p.shipped(),
                                    p.patched()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .map_err(Clone::clone),
            ),
            ("phone_mark_view", patch(&self.phone_mark_view)),
            (
                "mark_shape",
                self.mark_shape
                    .as_ref()
                    .map(|v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "mark_at_rest",
                self.mark_at_rest
                    .as_ref()
                    .map(|v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "on_mobile",
                self.on_mobile
                    .as_ref()
                    .map(|v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "streamer_mode",
                self.streamer_mode
                    .as_ref()
                    .map(|v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "go_live",
                self.go_live
                    .as_ref()
                    .map(|found| format!("{found:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "go_live_cameras",
                self.go_live_cameras
                    .as_ref()
                    .map(|found| format!("{found:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "self_mute",
                self.self_mute
                    .as_ref()
                    .map(|found| format!("{found:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "stream_gates",
                self.stream_gates
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| format!("{:#010x}", p.site))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .map_err(Clone::clone),
            ),
            (
                "stream_hd",
                self.stream_hd
                    .as_ref()
                    .map(|p| format!("{:#010x}", p.site))
                    .map_err(Clone::clone),
            ),
            ("animate_emoji", patch(&self.animate_emoji)),
            ("animate_gifs", patch(&self.animate_gifs)),
            ("animate_stickers", patch(&self.animate_stickers)),
            ("animate_hover", patch(&self.animate_hover)),
            (
                "settings_fade",
                self.settings_fade
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| {
                                format!(
                                    "{:#010x} {:02x?} -> {:02x?}",
                                    p.site,
                                    p.shipped(),
                                    p.patched()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .map_err(Clone::clone),
            ),
            ("video_speed", sites(&self.video_speed)),
            ("voice_speed", sites(&self.voice_speed)),
            (
                "svg",
                self.svg
                    .as_ref()
                    .map(|s| format!("{s:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "img",
                self.img
                    .as_ref()
                    .map(|i| format!("{i:x?}"))
                    .map_err(Clone::clone),
            ),
            ("nav_nitro", nav_line(&self.nav_nitro)),
            ("nav_shop", nav_line(&self.nav_shop)),
            ("nav_quests", nav_line(&self.nav_quests)),
            ("nav_icymi", nav_line(&self.nav_icymi)),
        ]
    }
}

/// A row's slot found by `locate::home_nav`, as RVAs (a null `visible` stays 0).
fn nav(ix: &Index<'_>, row: Row, rva: impl Fn(usize) -> usize) -> Found<NavSlot> {
    crate::locate::home_nav::nav_slot(ix, row).map(|n| NavSlot {
        slot: rva(n.slot),
        visible: if n.visible == 0 { 0 } else { rva(n.visible) },
    })
}

/// [`Tweaks::report`]'s line for a row's slot.
fn nav_line(n: &Found<NavSlot>) -> Result<String, String> {
    n.as_ref()
        .map(|n| format!("{:#010x} (visible {:#x})", n.slot, n.visible))
        .map_err(Clone::clone)
}

/// [`crate::locate::server_row::nodes`] as RVAs from `base`.
fn server_row_nodes(ix: &Index<'_>, base: usize) -> Found<crate::locate::server_row::RailNodes> {
    let rva = |addr: usize| addr.wrapping_sub(base);
    crate::locate::server_row::nodes(ix).map(|nodes| crate::locate::server_row::RailNodes {
        render: rva(nodes.render),
        into_any: rva(nodes.into_any),
        area: rva(nodes.area),
    })
}

/// [`ServerRow`] with its code as RVAs from `base`.
fn server_row(ix: &Index<'_>, base: usize) -> Found<ServerRow> {
    use crate::locate::server_row as row;
    let rva = |addr: usize| addr.wrapping_sub(base);
    let folders = row::folders(ix)?;
    let width = row::rail_width(ix)?;
    let (area, area_node) = match row::folder_area(ix) {
        Ok(area) => (area, false),
        Err(div) => row::nodes(ix)
            .map(|nodes| (nodes.area, true))
            .map_err(|node| format!("{div}; as nodes: {node}"))?,
    };
    let parts = if area_node {
        row::folder_parts(ix, area).map(|parts| row::FolderParts {
            child_node: rva(parts.child_node),
            backdrop: rva(parts.backdrop),
            tile: rva(parts.tile),
            servers: rva(parts.servers),
            list: rva(parts.list),
        })
    } else {
        Err("an open folder is no node on this build".into())
    };
    let entries = row::nodes(ix)
        .and_then(|nodes| row::entry_parts(ix, nodes.into_any))
        .map(|parts| row::EntryParts {
            into_any: rva(parts.into_any),
            line: rva(parts.line),
            entry: rva(parts.entry),
        });
    Ok(ServerRow {
        folders: row::Folders {
            contains: rva(folders.contains),
            ..folders
        },
        area: rva(area),
        area_node,
        parts,
        entries,
        transition: rva(row::folder_transition(ix)?),
        width: row::RailWidth {
            func: rva(width.func),
            beside: width.beside.into_iter().map(rva).collect(),
            boxes: rva(width.boxes),
            boxed: rva(width.boxed),
        },
    })
}

impl Targets {
    /// Whether everything a full start rests on was found: the transport (`send`, the allocator,
    /// the gateway's frames and `send_text`, the frame requests, `ClientState`) and the struct
    /// layouts the settings surface reads. A build where this holds starts with every hook
    /// (`[phoenix] gate_only = "auto"`), each of which still turns off alone when its own target
    /// misses.
    #[must_use]
    pub fn core_found(&self) -> bool {
        self.http.is_ok()
            && self.allocator.is_ok()
            && self.gateway_frames.is_ok()
            && self.gateway_send_text.is_ok()
            && self.frames.is_ok()
            && self.client_state.is_ok()
            && self.layouts.switch_row.is_ok()
            && self.layouts.settings_page_byte.is_ok()
    }

    /// Targets that all miss with `why`.
    fn missed_all(why: &str) -> Targets {
        let not_x86 = || why.to_owned();
        Targets {
            http: Err(not_x86()),
            allocator: Err(not_x86()),
            gateway_frames: Err(not_x86()),
            gateway_send: Err(not_x86()),
            gateway_send_text: Err(not_x86()),
            frames: Err(not_x86()),
            bytes_static: Err(not_x86()),
            client_state: Err(not_x86()),
            mana_theme: Err(not_x86()),
            overlay_render: Err(not_x86()),
            tweaks: Tweaks::missed(&not_x86()),
            calls: Err(not_x86()),
            collapse_channels: Err(not_x86()),
            sidebar_widths: Err(not_x86()),
            sounds: Err(not_x86()),
            loading_tip: Err(not_x86()),
            gif_send: Err(not_x86()),
            burst_toggle: Err(not_x86()),
            autocomplete: Err(not_x86()),
            quick_switcher: Err(not_x86()),
            friends_page: Err(not_x86()),
            edit_last: Err(not_x86()),
            voice_join: Err(not_x86()),
            voice_switch: Err(not_x86()),
            global_key: Err(not_x86()),
            ctrl_enter: Err(not_x86()),
            text_selection: Err(not_x86()),
            message_update_parse: Err(not_x86()),
            composer_draft: Err(not_x86()),
            resolve_font: Err(not_x86()),
            pane_commands: Err(not_x86()),
            user_menu: Err(not_x86()),
            rail: Err(not_x86()),
            server_row: Err(not_x86()),
            server_row_nodes: Err(not_x86()),
            folder_switch: Err(not_x86()),
            rail_tooltips: Err(not_x86()),
            open_server: Err(not_x86()),
            server_tooltip: Err(not_x86()),
            mosaic: Err(not_x86()),
            folder_grid: Err(not_x86()),
            frame_draw: Err(not_x86()),
            taskbar_overlay: Err(not_x86()),
            tray_icon: Err(not_x86()),
            avatar_viewer: Err(not_x86()),
            settings_menu: Err(not_x86()),
            mention_avatars: Err(not_x86()),
            member_header: Err(not_x86()),
            voice_user_row: Err(not_x86()),
            voice_name_view: Err(not_x86()),
            hover_bar: Err(not_x86()),
            image_into_any: Err(not_x86()),
            view_renders: Vec::new(),
            table: Vec::new(),
            layouts: crate::table::Layouts::missed(&not_x86()),
            settings_page: Err(not_x86()),
            access_gate: Err(not_x86()),
            access_enforced: Err(not_x86()),
            alert_hold: Err(not_x86()),
            access_enforced_inlined: Err(not_x86()),
            build_expiry: Err(not_x86()),
            element_ids: Err(not_x86()),
            element_rules: Err(not_x86()),
            add_fonts: Err(not_x86()),
            name_font: Err(not_x86()),
            window_refresh: Err(not_x86()),
            panel_height: Err(not_x86()),
            layout_bounds: Err(not_x86()),
            read_from_primary: Err(not_x86()),
            middle_press: Err(not_x86()),
            text_area: Err(not_x86()),
            bundled_icons: Err(not_x86()),
            emoji_art: Err(not_x86()),
        }
    }

    /// Runs every target's locator on `ix`: an x86-64 Windows image whose function table carries
    /// its image base, or an x86-64 Linux ELF (System V), a PIE linked at 0, whose RVAs are its
    /// link addresses (task 3.4.2).
    pub fn locate(ix: &Index<'_>) -> Targets {
        let base = match (ix.isa, ix.image.pdata) {
            (Isa::X86_64 { win64: true }, Some(pdata)) => pdata.image_base,
            (Isa::X86_64 { win64: false }, None)
                if ix.image.format == crate::image::Format::Elf =>
            {
                0
            }
            // macOS Phoenix (P.89): RVAs from `__TEXT`, where dyld puts the Mach header (the
            // base `LC_FUNCTION_STARTS` counts from; the image's segments are its sections).
            // Every locator runs; the ones that decode x86-64 code answer that they miss.
            (Isa::Aarch64, _) if ix.image.format == crate::image::Format::MachO => {
                match ix.image.function_starts.as_ref() {
                    Some(starts) => starts.text,
                    None => {
                        return Targets::missed_all("a Mach-O without LC_FUNCTION_STARTS");
                    }
                }
            }
            _ => return Targets::missed_all("not an x86-64 Windows or Linux image"),
        };
        let rva = |addr: usize| addr.wrapping_sub(base);
        // The costly groups run at once: each asks the index its own questions, and what they
        // share is worked out once (`Index::memo`).
        let (((tweaks, view_renders), (table, layouts)), (element_rules, window_refresh)) =
            crate::both(
                || {
                    crate::both(
                        || crate::both(|| Tweaks::locate(ix, rva), || view_renders(ix, rva)),
                        || {
                            crate::both(
                                || crate::table::locate(ix, &rva),
                                || crate::table::Layouts::locate(ix, &rva),
                            )
                        },
                    )
                },
                || {
                    crate::both(
                        || crate::locate::elements::element_rules(ix),
                        || crate::locate::frames::window_refresh(ix),
                    )
                },
            );
        let http = crate::locate::http::http_transport(ix);
        let allocator = match &http {
            Ok(found) => match (found.host_alloc, found.host_dealloc) {
                (Some(alloc), Some(dealloc)) => Ok(Allocator { alloc, dealloc }),
                _ => Err("the host allocator was not found from send".to_owned()),
            },
            Err(_) => Err("needs the http transport".to_owned()),
        };
        let frames = allocator
            .as_ref()
            .map_err(|_| "needs the host allocator".to_owned())
            .and_then(|a| transport::frame_requests(ix, a.alloc))
            .map(|f| transport::FrameRequests {
                schedule: rva(f.schedule),
                callbacks: f.callbacks,
                closure_vtable: rva(f.closure_vtable),
                notify: rva(f.notify),
            });
        let voice_user_row = crate::locate::voice_user_row::voice_user_row(ix);
        Targets {
            http: http.map(|h| Http {
                send: rva(h.send_fn),
                poll_vtable: rva(h.poll_vtable),
                poll: rva(h.poll_fn),
                request: h.request,
                response: h.response,
            }),
            allocator: allocator.map(|a| Allocator {
                alloc: rva(a.alloc),
                dealloc: rva(a.dealloc),
            }),
            gateway_frames: transport::gateway_frames(ix).map(|g| transport::GatewayFrames {
                inflate: rva(g.inflate),
                frame: rva(g.frame),
            }),
            gateway_send: transport::gateway_send(ix).map(rva),
            gateway_send_text: transport::gateway_send_text(ix).map(rva),
            frames,
            bytes_static: transport::bytes_static(ix).map(rva),
            client_state: transport::client_state(ix).map(|c| transport::ClientStateSerializer {
                func: rva(c.func),
                ..c
            }),
            mana_theme: crate::locate::mana_theme::mana_theme(ix).map(|t| ManaTheme {
                set_global: rva(t.set_global),
                global: rva(t.global),
                sync_pool: rva(t.sync_pool),
                sync_theme: rva(t.sync_theme),
                drop_in_place: rva(t.drop_in_place),
                get_mut: rva(t.get_mut),
                ..t
            }),
            overlay_render: overlay_render(ix).map(|o| OverlayRender {
                render: rva(o.render),
                ..o
            }),
            tweaks,
            calls: crate::locate::calls::call_buttons(ix).map(|c| CallButtons {
                func: rva(c.func),
                video: c.video,
            }),
            collapse_channels: crate::locate::channel::channel_sidebar(ix).map(|cs| rva(cs.column)),
            sidebar_widths: crate::locate::channel::sidebar_widths(ix).map(|w| SidebarWidths {
                width: rva(w.width),
                save: rva(w.save),
                rail: rva(w.rail),
            }),
            loading_tip: crate::locate::loading_tip::loading_tip(ix).map(|t| LoadingTip {
                pick: rva(t.pick),
                ..t
            }),
            sounds: crate::locate::sounds::sound_commands(ix).map(|s| SoundCommands {
                send: rva(s.send),
                ..s
            }),
            gif_send: crate::locate::gif_send::send(ix).map(rva),
            burst_toggle: crate::locate::reactions::burst_toggle(ix).map(|t| BurstToggle {
                model: rva(t.model),
                picker: match t.picker {
                    BurstPicker::New(new) => BurstPicker::New(rva(new)),
                    id @ BurstPicker::Id(_) => id,
                },
                ..t
            }),
            autocomplete: crate::locate::autocomplete::autocomplete(ix).map(|a| Autocomplete {
                build: rva(a.build),
                collect: rva(a.collect),
                ..a
            }),
            quick_switcher: crate::locate::quick_switcher::quick_switcher(ix).map(|q| {
                QuickSwitcher {
                    search: rva(q.search),
                    drop_row: rva(q.drop_row),
                    ..q
                }
            }),
            friends_page: crate::locate::friends_page::friends_page(ix).map(|f| FriendsPage {
                list: rva(f.list),
                gather: rva(f.gather),
                label: f.label.map(|l| TabLabel {
                    text: rva(l.text),
                    ..l
                }),
                ..f
            }),
            edit_last: crate::locate::edit_last::edit_last(ix).map(|e| EditLast {
                check: rva(e.check),
                ..e
            }),
            voice_join: crate::locate::voice_join::voice_join(ix).map(|v| VoiceJoin {
                joins: v.joins.into_iter().map(rva).collect(),
                ..v
            }),
            voice_switch: crate::locate::voice_switch::switch_confirm(ix).map(|v| match v {
                crate::locate::voice_switch::SwitchConfirm::Check(at) => {
                    crate::locate::voice_switch::SwitchConfirm::Check(rva(at))
                }
                before => before,
            }),
            global_key: if ix.image.format == crate::image::Format::Pe {
                crate::locate::global_key::global_key(ix).map(rva)
            } else {
                Err("not a Windows build".to_owned())
            },
            ctrl_enter: crate::locate::ctrl_enter::ctrl_enter(ix).map(|c| CtrlEnter {
                dispatch: rva(c.dispatch),
                drop_event: rva(c.drop_event),
                observer: rva(c.observer),
                render: rva(c.render),
                div_id: rva(c.div_id),
                ..c
            }),
            text_selection: crate::locate::text_selection::text_selection(ix.image),
            message_update_parse: ix.registry().and_then(|registry| {
                let id = registry
                    .id("MESSAGE_UPDATE")
                    .ok_or("the registry has no MESSAGE_UPDATE")?;
                crate::locate::message::update_parse(ix, registry.entry(id).handler).map(|p| {
                    UpdateParse {
                        func: rva(p.func),
                        ..p
                    }
                })
            }),
            composer_draft: crate::locate::composer_draft::composer_draft(ix),
            resolve_font: crate::locate::resolve_font(ix).map(|f| rva(f.start)),
            pane_commands: crate::locate::chat::pane_commands(ix).map(|p| PaneCommands {
                reply: rva(p.reply),
                edit: rva(p.edit),
                selection_down: p.selection_down.map(rva),
                ..p
            }),
            user_menu: crate::locate::menu::user_menu_builder(ix).map(rva),
            rail: crate::locate::rail::item(ix).and_then(|item| {
                let list = crate::locate::rail::list(ix)?;
                Ok(Rail {
                    item: rva(item),
                    render: rva(list.render),
                    field: list.field,
                    borrow: list.borrow,
                    remeasure: rva(list.remeasure),
                })
            }),
            server_row: server_row(ix, base),
            server_row_nodes: server_row_nodes(ix, base),
            folder_switch: crate::locate::folder_switch::folder_switch(ix).map(|f| {
                crate::locate::folder_switch::FolderSwitch {
                    toggle: rva(f.toggle),
                    ..f
                }
            }),
            rail_tooltips: crate::locate::server_row::tooltips(ix).map(|found| {
                found
                    .into_iter()
                    .map(|t| crate::locate::server_row::Tooltip {
                        entry: rva(t.entry),
                        ..t
                    })
                    .collect()
            }),
            open_server: crate::locate::rail::open_server(ix).map(|o| OpenServer {
                item: rva(o.item),
                field: o.field,
            }),
            server_tooltip: crate::locate::server_tooltip::tooltip(ix).map(|t| ServerTooltip {
                render: rva(t.render),
                guild: t.guild,
            }),
            mosaic: crate::locate::mosaic::mosaic(ix).map(|m| Mosaic {
                func: rva(m.func),
                child: rva(m.child),
                ..m
            }),
            folder_grid: crate::locate::folder_icon::checked(ix).map(|g| FolderGrid {
                grid: rva(g.grid),
                layer: rva(g.layer),
                source: rva(g.source),
                folder_id: rva(g.folder_id),
                drop_source: g.drop_source.map(rva),
                icon_source: g.icon_source.map(rva),
                glyph: g.glyph.map(|g| crate::locate::folder_icon::GlyphCall {
                    glyph: rva(g.glyph),
                    caller: (rva(g.caller.0), rva(g.caller.1)),
                    ..g
                }),
                ..g
            }),
            frame_draw: crate::locate::frame_draw::frame_draw(ix).map(rva),
            taskbar_overlay: crate::locate::system_badge::taskbar_overlay(ix).map(rva),
            tray_icon: crate::locate::system_badge::tray_icon(ix).map(|t| TrayIcon {
                picker: rva(t.picker),
                ..t
            }),
            mention_avatars: crate::locate::mention_avatars::mention_avatars(ix).map(|m| {
                MentionAvatars {
                    walk: rva(m.walk),
                    run_push: rva(m.run_push),
                    inline_push: rva(m.inline_push),
                    emoji_url: rva(m.emoji_url),
                    chat: m.chat.map(|mut chat| {
                        chat.render = rva(chat.render);
                        chat.source_vtable = rva(chat.source_vtable);
                        chat
                    }),
                    highlight: m.highlight.map(|mut h| {
                        h.prepaint = rva(h.prepaint);
                        h.collect = rva(h.collect);
                        h.image_prepaint = rva(h.image_prepaint);
                        h.wrapper.build = rva(h.wrapper.build);
                        h.wrapper.clickable = rva(h.wrapper.clickable);
                        h.wrapper.child = rva(h.wrapper.child);
                        h
                    }),
                    ..m
                }
            }),
            member_header: crate::locate::member_header::member_header(ix).map(|h| MemberHeader {
                items: rva(h.items),
                builder: rva(h.builder),
                theme: rva(h.theme),
                ..h
            }),
            voice_name_view: crate::locate::voice_name_view::voice_name_view(ix, &voice_user_row)
                .map(|v| VoiceNameView {
                    render: rva(v.render),
                    theme: rva(v.theme),
                    ..v
                }),
            voice_user_row: voice_user_row.map(|v| VoiceUserRow {
                builder: rva(v.builder),
                theme: rva(v.theme),
                ..v
            }),
            hover_bar: crate::locate::hover_bar::hover_bar(ix).map(|h| {
                crate::locate::hover_bar::HoverBar {
                    mount: h.mount.map(|m| m.map(rva)),
                    component: h.component.map(|c| c.map(rva)),
                    node_component: h.node_component.map(|c| c.map(rva)),
                    build: rva(h.build),
                    wrap: rva(h.wrap),
                    button: rva(h.button),
                    append: rva(h.append),
                }
            }),
            avatar_viewer: crate::locate::media_viewer::avatar_viewer(ix).map(|v| AvatarViewer {
                build: rva(v.build),
                open: v.open.map(rva),
                ..v
            }),
            settings_menu: crate::locate::settings_menu::settings_menu(ix).map(|m| SettingsMenu {
                builder: rva(m.builder),
                finish_call: rva(m.finish_call),
                menu_new: rva(m.menu_new),
                submenu: rva(m.submenu),
                row_new: rva(m.row_new),
                grow: rva(m.grow),
                ..m
            }),
            image_into_any: crate::locate::image::image_into_any(ix)
                .map(|(f, size)| (rva(f), size)),
            view_renders,
            table,
            settings_page: crate::locate::settings_page::settings_page(ix).map(|s| {
                SettingsPageFns {
                    render: rva(s.render),
                    switch_row: rva(s.switch_row),
                    switch_label: rva(s.switch_label),
                    switch_into_any: rva(s.switch_into_any),
                }
            }),
            access_gate: crate::locate::access_gate(ix)
                .map(|f| rva(f.start))
                .or_else(|_| crate::locate::access_gate_compare(ix).map(rva)),
            access_enforced: crate::locate::access_enforced(ix).map(|f| rva(f.start)),
            alert_hold: crate::locate::alert_hold::alert_hold(ix).map(rva),
            access_enforced_inlined: crate::locate::access_enforced_inlined(ix)
                .map(|sites| sites.into_iter().map(&rva).collect()),
            build_expiry: crate::locate::build_expiry::state(ix).map(|e| {
                crate::locate::build_expiry::BuildExpiry {
                    state: rva(e.state),
                    tail: rva(e.tail),
                    len: e.len,
                }
            }),
            element_ids: crate::locate::elements::element_ids(ix).map(|e| ElementIds {
                layout: ElementLayout {
                    div_layout: rva(e.layout.div_layout),
                    children_layout: rva(e.layout.children_layout),
                    ..e.layout
                },
                ..e
            }),
            element_rules: element_rules.map(|e| e.map_code(rva)),
            add_fonts: crate::locate::add_fonts(ix).map(rva),
            name_font: crate::locate::name_font(ix)
                .and_then(|func| crate::locate::hookable(ix, func).map(|_| rva(func))),
            window_refresh: window_refresh.map(|w| WindowRefresh {
                set_dirty: rva(w.set_dirty),
                ..w
            }),
            panel_height: crate::locate::user_panel::user_panels(ix)
                .and_then(|p| crate::locate::panel_height::panel_height(ix, p.render))
                .map(|p| PanelHeight {
                    scale: rva(p.scale),
                    scale_key: rva(p.scale_key),
                    ..p
                }),
            layout_bounds: crate::locate::elements::layout_bounds(ix).map(rva),
            read_from_primary: crate::locate::middle_paste::read_from_primary(ix).map(rva),
            middle_press: crate::locate::middle_paste::middle_press(ix.image).map(|p| {
                crate::locate::middle_paste::MiddlePress {
                    press: rva(p.press),
                    ..p
                }
            }),
            text_area: crate::locate::fields::text_area(ix).map(|a| {
                crate::locate::fields::TextArea {
                    new: rva(a.new),
                    area: rva(a.area),
                    into_any: rva(a.into_any),
                    ..a
                }
            }),
            bundled_icons: crate::locate::svg::bundled_icons(ix).map(|i| {
                crate::locate::svg::BundledIcons {
                    load: rva(i.load),
                    path: rva(i.path),
                }
            }),
            emoji_art: crate::locate::emoji_art::locate(ix)
                .and_then(|art| crate::locate::hookable(ix, art.func).map(|_| art))
                .map(|art| art.moved(rva)),
            layouts,
        }
    }

    /// `call_buttons`, `channel_sidebar`'s column, `pane_commands`, `avatar_viewer`, `mosaic`,
    /// `folder_grid` and `mention_avatars`, apart from [`Targets::report`] like
    /// [`Tweaks::report`]: a plugin's miss is not a failed build check.
    pub fn calls_report(&self) -> Vec<(&'static str, Result<String, String>)> {
        vec![
            (
                "call_buttons",
                self.calls
                    .as_ref()
                    .map(|c| format!("{:#010x} (video +{:#x})", c.func, c.video))
                    .map_err(Clone::clone),
            ),
            (
                "resolve_font",
                self.resolve_font
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "loading_tip",
                self.loading_tip
                    .as_ref()
                    .map(|t| format!("pick {:#010x}, {} tips", t.pick, t.count))
                    .map_err(Clone::clone),
            ),
            (
                "sounds",
                self.sounds
                    .as_ref()
                    .map(|s| {
                        format!(
                            "send {:#010x}, play {:#x} (name +{:#x}, volume +{:#x}), ring {:#x} (name +{:#x}, volume +{:#x}), secret tones {}",
                            s.send,
                            s.play.tag,
                            s.play.name,
                            s.play.volume,
                            s.ring.tag,
                            s.ring.name,
                            s.ring.volume,
                            s.secret_tones
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "ctrl_enter",
                self.ctrl_enter
                    .as_ref()
                    .map(|c| {
                        format!(
                            "dispatch {:#010x}, observer {:#010x} ({:?}), {} {:#010x} (editor +{:#x}), Div::id {:#010x}",
                            c.dispatch,
                            c.observer,
                            c.observer_args,
                            if c.bar { "button row" } else { "field render" },
                            c.render,
                            c.editor,
                            c.div_id
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "composer_draft",
                self.composer_draft
                    .as_ref()
                    .map(|d| format!("{d:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "gif_send",
                self.gif_send
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "burst_toggle",
                self.burst_toggle
                    .as_ref()
                    .map(|t| format!("{t:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "autocomplete",
                self.autocomplete
                    .as_ref()
                    .map(|a| format!("{a:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "quick_switcher",
                self.quick_switcher
                    .as_ref()
                    .map(|q| format!("{q:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "friends_page",
                self.friends_page
                    .as_ref()
                    .map(|f| format!("{f:x?}"))
                    .map_err(Clone::clone),
            ),
            // The rows are ordered without it, so its miss has a line of its own.
            (
                "friends_tabs",
                self.friends_page
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|f| f.label.as_ref().map_err(Clone::clone))
                    .map(|l| format!("{l:x?}")),
            ),
            (
                "edit_last",
                self.edit_last
                    .as_ref()
                    .map(|e| format!("{e:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "voice_join",
                self.voice_join
                    .as_ref()
                    .map(|v| {
                        let joins: Vec<String> =
                            v.joins.iter().map(|j| format!("{j:#010x}")).collect();
                        format!("{} (channel at arg {})", joins.join(", "), v.channel_arg)
                    })
                    .map_err(Clone::clone),
            ),
            (
                "voice_switch",
                self.voice_switch
                    .as_ref()
                    .map(|v| match v {
                        crate::locate::voice_switch::SwitchConfirm::Check(at) => {
                            format!("{at:#010x}")
                        }
                        before => format!("{before:?}"),
                    })
                    .map_err(Clone::clone),
            ),
            (
                "global_key",
                self.global_key
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "channel_sidebar_column",
                self.collapse_channels
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "sidebar_widths",
                self.sidebar_widths
                    .as_ref()
                    .map(|w| {
                        format!(
                            "width {:#010x}, save {:#010x}, rail {:#010x}",
                            w.width, w.save, w.rail
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "server_list",
                self.rail
                    .as_ref()
                    .map(|r| {
                        format!(
                            "entries {:#010x}, render {:#010x}, remeasure {:#010x} (list +{:#x}, borrow +{:#x})",
                            r.item, r.render, r.remeasure, r.field, r.borrow
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "server_row",
                self.server_row
                    .as_ref()
                    .map(|r| {
                        format!(
                            "list width {:#010x} ({} calls beside the list), box {:#010x}, folder area {:#010x}{}{}{}, transition {:#010x}, open folders +{:#x}",
                            r.width.func,
                            r.width.beside.len(),
                            r.width.boxed,
                            r.area,
                            if r.area_node { " (a node)" } else { "" },
                            match &r.parts {
                                Ok(p) => format!(
                                    ", put together at {:#010x}, {:#010x}, {:#010x}, {:#010x}",
                                    p.backdrop, p.tile, p.servers, p.list
                                ),
                                Err(e) if r.area_node => format!(", its parts not found: {e}"),
                                Err(_) => String::new(),
                            },
                            match &r.entries {
                                Ok(p) => {
                                    format!(", line at {:#010x}, entries at {:#010x}", p.line, p.entry)
                                }
                                Err(e) if r.area_node => format!(", its entries not found: {e}"),
                                Err(_) => String::new(),
                            },
                            r.transition,
                            r.folders.open
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "folder_switch",
                self.folder_switch
                    .as_ref()
                    .map(|f| format!("click {:#010x}, server id at +{:#x}", f.toggle, f.server_id))
                    .map_err(Clone::clone),
            ),
            (
                "rail_tooltips",
                self.rail_tooltips
                    .as_ref()
                    .map(|found| {
                        let found: Vec<String> = found
                            .iter()
                            .map(|t| match t.field {
                                None => format!("{:#010x} (side at arg {})", t.entry, t.placement),
                                Some(field) => format!(
                                    "call {:#010x} (side at arg {} +{field:#x})",
                                    t.entry, t.placement
                                ),
                            })
                            .collect();
                        found.join(", ")
                    })
                    .map_err(Clone::clone),
            ),
            (
                "open_server",
                self.open_server
                    .as_ref()
                    .map(|o| format!("entries {:#010x}, open server at +{:#x}", o.item, o.field))
                    .map_err(Clone::clone),
            ),
            (
                "server_tooltip",
                self.server_tooltip
                    .as_ref()
                    .map(|t| format!("render {:#010x}, server id at +{:#x}", t.render, t.guild))
                    .map_err(Clone::clone),
            ),
            (
                "pane_commands",
                self.pane_commands
                    .as_ref()
                    .map(|p| format!("reply {:#010x}, edit {:#010x}", p.reply, p.edit))
                    .map_err(Clone::clone),
            ),
            (
                "settings_menu",
                self.settings_menu
                    .as_ref()
                    .map(|m| {
                        format!(
                            "{:#010x}, finish call {:#010x}, Menu::new {:#010x} ({:#x}), submenu {:#010x}, Row::new {:#010x}, grow {:#010x} ({:#x}), separator {}, heading {} (+{:#x})",
                            m.builder,
                            m.finish_call,
                            m.menu_new,
                            m.menu_size,
                            m.submenu,
                            m.row_new,
                            m.grow,
                            m.entry_size,
                            m.separator,
                            m.heading,
                            m.title
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "avatar_viewer",
                self.avatar_viewer
                    .as_ref()
                    .map(|v| {
                        format!(
                            "{:#010x}, items +{:#x}, hide options +{:#x}, copy +{:#x}, save +{:#x}, open {:x?}, size {:x?}",
                            v.build, v.items, v.hide_options, v.copy, v.save, v.open, v.size
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "mosaic",
                self.mosaic
                    .as_ref()
                    .map(|m| {
                        format!(
                            "{:#010x}, child {:#010x}, items +{:#x}/+{:#x}, stride {:#x}",
                            m.func, m.child, m.items_ptr, m.items_len, m.stride
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "taskbar_overlay",
                self.taskbar_overlay
                    .as_ref()
                    .map(|f| format!("{f:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "tray_icon",
                self.tray_icon
                    .as_ref()
                    .map(|t| format!("{:#010x} (unread {}, plain {})", t.picker, t.unread, t.plain))
                    .map_err(Clone::clone),
            ),
            (
                "folder_grid",
                self.folder_grid
                    .as_ref()
                    .map(|g| {
                        format!(
                            "{:#010x} ({:?} args{}), layer {:#010x} (mask {:#x}), source {:#010x}, \
                             {:x?}",
                            g.grid,
                            g.args,
                            if g.takes_name { ", with the name" } else { "" },
                            g.layer,
                            g.mask_size,
                            g.source,
                            g.layout
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "mention_avatars",
                self.mention_avatars
                    .as_ref()
                    .map(|m| {
                        format!(
                            "walk {:#010x}, run push {:#010x} ({} user runs), inline push \
                             {:#010x}, emoji URL {:#010x}",
                            m.walk, m.run_push, m.user_runs, m.inline_push, m.emoji_url
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "voice_user_row",
                self.voice_user_row
                    .as_ref()
                    .map(|v| {
                        format!(
                            "voice user row builder {:#010x} ({} args, theme lookup {:#010x}), name colour at palette +{:#x}",
                            v.builder, v.args, v.theme, v.name_at
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "voice_name_view",
                self.voice_name_view
                    .as_ref()
                    .map(|v| {
                        format!(
                            "voice name view {:#010x} (theme lookup {:#010x}), name colour at palette +{:#x}",
                            v.render, v.theme, v.name_at
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "member_header",
                self.member_header
                    .as_ref()
                    .map(|h| {
                        format!(
                            "header builder {:#010x} ({} args, theme lookup {:#010x}), item builder {:#010x}",
                            h.builder, h.args, h.theme, h.items
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "hover_bar",
                self.hover_bar
                    .as_ref()
                    .map(|h| {
                        format!(
                            "build {:#010x}, wrap {:#010x}, button {:#010x}, append {:#010x}, node ABI {}",
                            h.build,
                            h.wrap,
                            h.button,
                            h.append,
                            if h.component.is_some() || h.node_component.is_some() {
                                "found"
                            } else {
                                "missed"
                            }
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "read_from_primary",
                self.read_from_primary
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "middle_press",
                self.middle_press
                    .as_ref()
                    .map(|p| {
                        format!(
                            "{:#010x}, window in captures +{:#x}, focus handle +{:#x}, armed \
                             +{:#x}, window focus +{:#x}",
                            p.press, p.captures_window, p.focus_handle, p.armed, p.window_focus
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "text_area",
                self.text_area
                    .as_ref()
                    .map(|a| {
                        format!(
                            "new {:#010x}, area {:#010x}, into any {:#010x}, {:#x} bytes, rows \
                             {:x?}, placeholder +{:#x}",
                            a.new, a.area, a.into_any, a.size, a.rows, a.placeholder
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "bundled_icons",
                self.bundled_icons
                    .as_ref()
                    .map(|i| format!("load {:#010x}, path {:#010x}", i.load, i.path))
                    .map_err(Clone::clone),
            ),
            (
                "emoji_art",
                self.emoji_art
                    .as_ref()
                    .map(|a| {
                        format!(
                            "reader {:#010x}, {} names, {} sheets",
                            a.func,
                            a.count,
                            a.sheets.len()
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "access_gate",
                self.access_gate
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "build_expiry",
                self.build_expiry
                    .as_ref()
                    .map(|e| format!("state {:#010x}, tail {:#010x}, {} bytes", e.state, e.tail, e.len))
                    .map_err(Clone::clone),
            ),
            (
                "access_enforced",
                self.access_enforced
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "alert_hold",
                self.alert_hold
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "element_ids",
                self.element_ids
                    .as_ref()
                    .map(|e| {
                        format!(
                            "div layout {:#010x}, children {:#010x}, element id +{:#x}, \
                             interactivity +{:#x}, ID stack {:x?}, names {:x?}",
                            e.layout.div_layout,
                            e.layout.children_layout,
                            e.layout.element_id,
                            e.interactivity,
                            e.layout.id_stack,
                            e.layout.names
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "element_rules",
                self.element_rules
                    .as_ref()
                    .map(|e| {
                        let code = e
                            .code()
                            .iter()
                            .map(|(what, at)| format!("{what} {at:#010x}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let miss = |part: &str, why: Option<&String>| {
                            why.map(|why| format!("; no {part} ({why})"))
                                .unwrap_or_default()
                        };
                        let scale = e
                            .paints
                            .as_ref()
                            .ok()
                            .and_then(|paints| paints.scale)
                            .map(|at| format!("; window scale +{at:#x}"))
                            .unwrap_or_default();
                        let scene = e
                            .effects
                            .as_ref()
                            .map(|effects| format!("; scene +{:#x}", effects.scene))
                            .unwrap_or_default();
                        format!(
                            "{code}; styles {:x?}{scale}{scene}{}{}{}{}",
                            e.styles,
                            miss("svg layout", e.svg.as_ref().err()),
                            miss("layout request", e.nodes.as_ref().err()),
                            miss("paints", e.paints.as_ref().err()),
                            miss("effect layers", e.effects.as_ref().err()),
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "add_fonts",
                self.add_fonts
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "name_font",
                self.name_font
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "window_refresh",
                self.window_refresh
                    .as_ref()
                    .map(|w| {
                        format!(
                            "set_dirty {:#010x}{}, invalidator +{:#x}, refreshing +{:#x}",
                            w.set_dirty,
                            if w.by_ref { " (by reference)" } else { "" },
                            w.invalidator,
                            w.refreshing
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "panel_height",
                self.panel_height
                    .as_ref()
                    .map(|p| {
                        format!(
                            "state argument {}, extra +{:#x}, height +{:#x} (shared +{:#x}), scale {:#010x} ({:#010x})",
                            p.state_arg, p.extra, p.height, p.shared, p.scale, p.scale_key
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "layout_bounds",
                self.layout_bounds
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
        ]
    }

    /// One line per target, `(name, Ok(RVAs) or Err(why))`, in a fixed order: what `phoecord sigs`
    /// and `phoecord check` print.
    pub fn report(&self) -> Vec<(&'static str, Result<String, String>)> {
        let hex = |v: usize| format!("{v:#010x}");
        let http = self.http.as_ref().map_err(Clone::clone);
        vec![
            ("http_send", http.clone().map(|h| hex(h.send))),
            (
                "http_poll",
                http.clone()
                    .map(|h| format!("vtable {} (poll {})", hex(h.poll_vtable), hex(h.poll))),
            ),
            (
                "http request layout",
                http.clone().map(|h| {
                    format!(
                        "body {:#x} url {:#x} method {:#x} size {:#x}",
                        h.request.body, h.request.url, h.request.method, h.request.size
                    )
                }),
            ),
            (
                "http response layout",
                http.and_then(|h| h.response.clone().map(|r| format!("{r:x?}"))),
            ),
            (
                "rust_alloc",
                self.allocator
                    .as_ref()
                    .map(|a| hex(a.alloc))
                    .map_err(Clone::clone),
            ),
            (
                "rust_dealloc",
                self.allocator
                    .as_ref()
                    .map(|a| hex(a.dealloc))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_inflate",
                self.gateway_frames
                    .as_ref()
                    .map(|g| hex(g.inflate))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_frame",
                self.gateway_frames
                    .as_ref()
                    .map(|g| hex(g.frame))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_send",
                self.gateway_send
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_send_text",
                self.gateway_send_text
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "frame_schedule",
                self.frames
                    .as_ref()
                    .map(|f| format!("{} (callbacks +{:#x})", hex(f.schedule), f.callbacks))
                    .map_err(Clone::clone),
            ),
            (
                "app_notify",
                self.frames
                    .as_ref()
                    .map(|f| hex(f.notify))
                    .map_err(Clone::clone),
            ),
            (
                "bytes_static_vtable",
                self.bytes_static
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "client_state",
                self.client_state
                    .as_ref()
                    .map(|c| {
                        format!(
                            "{} (state arg {}, guild_versions +{:#x})",
                            hex(c.func),
                            c.state_arg,
                            c.guild_versions
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "overlay_render",
                self.overlay_render
                    .as_ref()
                    .map(|o| format!("{} ({} args)", hex(o.render), o.args))
                    .map_err(Clone::clone),
            ),
            (
                "mana_theme",
                self.mana_theme
                    .as_ref()
                    .map(|t| {
                        format!(
                            "set_global {} global {} sync {} pool {} drop {} get_mut {} \
                             size {:#x} colors {:#x} {:x?}",
                            hex(t.set_global),
                            hex(t.global),
                            hex(t.sync_theme),
                            hex(t.sync_pool),
                            hex(t.drop_in_place),
                            hex(t.get_mut),
                            t.size,
                            t.colors_size,
                            t.layout
                        )
                    })
                    .map_err(Clone::clone),
            ),
        ]
    }
}

/// `Workspace::render_overlays`, found through the GPUI builders and layouts the native modal's
/// locator needs; addresses, not RVAs.
fn overlay_render(ix: &Index<'_>) -> Found<OverlayRender> {
    let gpui = crate::locate::gpui::gpui(ix).map_err(|e| format!("needs the builders ({e})"))?;
    let layouts = crate::locate::gpui_layout::gpui_layouts(ix, &gpui)
        .map_err(|e| format!("needs the layouts ({e})"))?;
    let modal = crate::locate::modal::modal(ix, gpui.div_into_any, &layouts.div)?;
    Ok(OverlayRender {
        render: modal.overlay_render,
        args: modal.overlay_args,
    })
}
/// [`Targets::view_renders`]: every view of `VIEW_TYPES` found from its type name, given
/// `Div::into_any_element` from the GPUI builders; nothing when the builders miss.
fn view_renders(ix: &Index<'_>, rva: impl Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let Ok(gpui) = crate::locate::gpui::gpui(ix) else {
        return Vec::new();
    };
    crate::locate::views::VIEW_TYPES
        .iter()
        .map(|&(name, type_name)| {
            let found =
                crate::locate::views::view_render(ix, type_name.as_bytes(), gpui.div_into_any)
                    .map(&rva);
            // The root view's render closure is not reached by its type name on arm64: it is found
            // by what it draws.
            let found = match found {
                Err(_) if name == "app_render" && ix.isa == crate::index::Isa::Aarch64 => {
                    crate::locate::app::app_render(ix, gpui.div_into_any).map(&rva)
                }
                // 2.0.101652+: the video player is a component, no view; its own render has the
                // shape of a view's (#1154).
                Err(view) if name == "video_player_render" => {
                    crate::locate::video_player::video_player_render(ix)
                        .map(&rva)
                        .map_err(|element| format!("{view}; as a component: {element}"))
                }
                found => found,
            };
            (name.to_owned(), found)
        })
        .collect()
}
