//! Typed locators: `Found<T>` for the hook targets of the in-process transport.
//!
//! A locator resolves one named entry of the `signatures/*.toml` table of the running build
//! (format: `signatures/README.md`) and tags the address with what it is. The "unique or off" rule
//! of [`crate::signatures`] applies: zero matches, several matches and an address outside the
//! module are all failures, and each failure disables only the hook that needed the locator.
//!
//! Entry names this module asks for:
//!
//! | Name | Target | Used by |
//! |:---|:---|:---|
//! | `http_send` | entry of `ReqwestTransport::send` (inline hook) | REST requests |
//! | `http_poll` | the response future's vtable (through `rip`: the one instruction that loads it); `poll` is its slot at [`POLL_SLOT`] | REST responses |
//! | `bytes_static_vtable` | `bytes`'s static `Bytes` vtable (no-op drop, never unique), through `rip` | replacing a request body |
//! | `rust_alloc`, `rust_dealloc` | the host's allocator shims | replacing a body |
//! | `gateway_registry` | the build/insert function the first static pass took for the event registry; live it is not on the dispatch path (2.2.3), kept for 2.2.5 | none |
//! | `gateway_inflate` | the function that inflates one gateway frame into its JSON text (`zstd-stream`), entry for an inline hook | Gateway dispatch |
//! | `gateway_send` | entry of the outgoing frame encoder (`gateway_send_encode` in the recon notes) | Gateway send (fallback when `gateway_send_text` is missing) |
//! | `gateway_send_text` | entry of the connection loop's `send_text`, which every outgoing text frame ends in (inline hook, installed from `DllMain` in an in-process launch) | Gateway send: every frame, `IDENTIFY` / resume / heartbeat too, and dropping a frame |
//! | `gateway_frame` | entry of the per-frame handler the inflate wrapper calls with each frame's text (inline hook) | queued server → client payloads |
//! | `client_state` | entry of the `ClientState` serializer `IDENTIFY`'s builder calls (inline hook, installed from `DllMain`) | `full_ready` (2.2.7) |
//! | `message_menu_push` | entry of the helper that appends one entry record to the message menu's `Vec` (inline hook) | message menu (2.3.5) |
//! | `message_menu_after_anchor` | the instruction right after the call that appends the native "Copy Message Link" entry (a return address) | message menu |
//! | `user_menu_push`, `channel_menu_push`, `server_menu_push` | entry of that menu's entry-append helper (inline hook; menus may share one) | context menus (2.3.11) |
//! | `user_menu_after_anchor`, `channel_menu_after_anchor`, `server_menu_after_anchor` | the instruction after the call that appends the menu's anchor entry ("Block", "Copy Link", "Mark As Read") | context menus |
//! | `server_menu_dispatch`, `server_menu_submenu` | Discord 2.0.x's server menu: the id dispatcher a click goes to by element id, and the builder that fills a submenu by its opening record's id (PhoeCord's entries are one submenu there, 2.4.33); structural only | context menus |
//! | `user_menu_rows`, `channel_menu_rows` | where the menu builders inline `Vec<MenuItem>::push` (Stable 2.0.101652): the pass each builder hands its finished `Vec<MenuItem>` to, detoured so PhoeCord's records go in before it copies the Vec (the push names are then the client's `RawVec<MenuItem>::grow_one`, task 2.4.34); structural only | context menus |
//! | `channel_menu_anchor` | the vtable of the channel menu's "Copy Link" click handler: that record has no element id, so the grow-mode hook tells it by its handler; structural only | context menus |
//! | `server_menu_records` | Discord 2.0.x's server menu: the record-to-item pass its builder's records are handed to; where the builder has no push helper (2.0.101441) PhoeCord's record goes into the Vec there, through `rust_alloc`/`rust_dealloc`; structural only | context menus |
//! | `link_website_trusted`, `link_protocol_trusted` | entry of the link classifier's "is this website / app protocol trusted" check (inline hook) | AlwaysTrust (2.3.20) |
//! | `link_suspicious_download` | entry of the suspicious-download detector the classifier calls (inline hook) | AlwaysTrust |
//! | `jump_rejection` | entry of the check that refuses jumping to a blocked, ignored or likely spamming author's message (inline hook) | NoUnblockToJump (2.3.20) |
//! | `modifier_update` | entry of the per-event keyboard/modifier-state writer: `GetKeyState(VK_SHIFT)` (among the other modifiers) into the platform window's "last reported" cache, which only the writer itself compares with | nothing now: ShowAllMessageButtons forced that cache until 1.4.4, which changed no button (its place is `phoecord_sigs::locate::message_buttons`) |
//! | `last_editable_pick` | entry of the predicate the "last editable message of a channel" scan (the Up arrow's `chat::EditLastMessage`) calls on each message, newest first (inline hook) | MessageLogger's edit-last patch (2.4.11) |
//! | `reaction_add` | entry of the call that builds and sends `PUT /channels/{c}/messages/{m}/reactions/{e}/@me`: `(out, channel, message, emoji, …)` (inline hook, calls through) | MessageLogger's `+:emoji:` patch (2.4.11) |
//! | `reaction_command_step` | entry of a step of the composer command's future that adds a `+:emoji:` reaction; a reaction from a click on a reaction never goes through it (inline hook, calls through; live probe, ken, 2026-12-03). On 2.0.x the poll of the future the chat pane's submit spawns for the reaction (`chat/pane_submit.rs`, `(out, future)`, no twin; static, 2.4.34) | MessageLogger's `+:emoji:` patch (2.4.11) |
//! | `rail_items_clone` | entry of the `to_vec` the rail's sync makes of the shared rail items, `(out, ptr, len)` (inline hook, calls through with a reordered copy; live probe, `re-2-3-19-list-ids-2026-12-05.md`) | rail order (2.3.19) |
//! | `member_row_build` | entry of the builder of a member list row (inline hook, sets the row's "is owner" flag, calls through; 0.1.0.2498) | ForceOwnerCrown |
//! | `voice_user_row` | entry of the builder of a voice user's row under a voice channel (inline hook, calls through, then draws over the element in `out`; static on 0.1.0.2498) | CallTimer's hover card (P.25) |
//! | `user_panel_render`, `user_panel_wrap` | entry of the user area's panel stack render (`user-panels-host`), and of the function its last call wraps the finished stack `Div` with (inline hooks: the render only marks its return slot, the wrapper pins the call time onto the stack when called with that slot, then calls through; structural only, Discord 2.0.x Windows) | CallTimer's time in the panel stack |
//! | `dm_list_ids` | entry of the function that returns the DM list's channel ids as a `&[u64]` (inline hook, calls through and may return a reordered copy) | DM list order (2.3.19) |
//! | `dm_list_sync` | entry of the DM list section's sync step (inline hook: sets its `force` byte, the fifth argument, once after PinDMs' categories changed, then jumps on; structural only, Discord 2.0.x) | PinDMs' order on the next frame (P.84) |
//! | `dm_list_row_height` | entry of the function that gives a DM list row's height, `(row, state, rows) -> f32` (inline hook, calls through and adds the header line's room; structural only, Windows 2.0.x) | PinDMs' header line above a category's first DM (#1526) |
//! | `dm_list_row` | entry of the function that draws one row of the DM list, `(out, state, section, row, section state, window, cx) -> out` (inline hook, calls through, then puts the header line above the element in `out`; structural only, Windows 2.0.x) | the same |
//! | `window_view_stack` | offset in a `Window` of its stack of views being drawn (pointer, then length); its last one while a DM row is drawn is the view that holds the list's rows | the same |
//! | `dm_list_scroll_to` | entry of the function that gives the DM list's offset showing the DM just selected, `(f64, f64, bool, dm, above) -> f64` (inline hook, calls through with the header lines above that DM; structural only, Windows 2.0.x) | the same |
//! | `<view>_render` ([`View`]) | entry of a view's `Render::render` (no hook yet) | UI surfaces 2.3.4, 2.3.14, 2.3.15, 2.3.17–2.3.19, 2.3.21, 2.3.23 |
//! | `volume_*` ([`VolumeSite`]) | the instructions that use the 200 % volume ceiling: clamps and sliders, [`VolumeSite::offset`] bytes into the match (per build), the menu slider's [`VolumeSite::in_callee`] bytes into the function called there (operand patch) | VolumeBooster (2.3.16) |
//! | `picture_url_*`, `picture_size_*`, `picture_attachment_url` ([`PictureUrl`]) | entry of a media library function that builds or sizes a picture URL (the user banner and decoration ones are hooked, `cdn`; the attachment one, `attachment_size`) | CDN pictures (2.3.8, 2.3.9) |
//! | `element_div`, `element_push_child`, `element_into_any` (through `rip`: one call of it) | GPUI's `div()`, the push of a child onto a `Div` and `Div`'s `into_any_element` ([`ElementBuilders`], all or none) | adding to a view's element (2.3.14) |
//! | `element_layout` | the whole of `StyleRefinement::default()`, the function `element_style_default` leads to ([`ElementLayout`]) | the layout and colours of PhoeCord's own divs (2.3.24) |
//! | `element_click`, `element_id` | where paint takes a `Div`'s click listeners and where layout reads its element id ([`ElementClicks`], with `element_group` and `rust_alloc`) | clicks on PhoeCord's own divs (2.3.24) |
//! | `element_input_new`, `_read`, `_value`, `_bar`, `_into_any` (the first three through `rip`: one call each) | the client's text field ([`ElementInput`], with `rust_alloc` and `rust_dealloc`) | text fields on PhoeCord's pages (2.3.24) |
//! | `element_image`, `element_image_source` (through `rip`: one call of it), `element_image_into_any` | the client's image element constructor (whole; its `call` of `StyleRefinement::default` must lead to `element_layout`), `ImageSource` from a `&str` and the element's `into_any_element` ([`ElementImage`], all or none) | pictures from an `https` URL (2.4.12) |
//! | `element_text` | entry of `<SharedString as IntoElement>::into_any_element` ([`ElementText`]; the function behind its thunk) | text in a view's element |
//! | `element_style`, `element_group` (through `rip`: its call), `element_style_default` (through `rip`: one call of it) | a `Div`'s base style, its interactivity (read from its `.group()` setter) and `StyleRefinement::default`; with the allocator shims ([`ElementStyling`], all or none) | strike-through and show-on-hover (2.3.4) |
//! | `settings_header`, `settings_title` | the settings pane's header (entry, inline hook) and the function that gives a page's title ([`SettingsTitle`], both or none) | the title of PhoeCord's pages (2.3.24) |
//! | `settings_sidebar_list` | entry of the function the settings sidebar's render hands its finished list of items to (inline hook; [`SettingsSidebar`], all six or none) | PhoeCord's settings section (2.3.24) |
//! | `settings_sidebar_row`, `settings_sidebar_row_vtable` (through `rip`: the builder's load of it) | the sidebar's page row builder and the vtable it gives a row's click | the settings section |
//! | `settings_sidebar_push` (through `rip`: one call of it, the divider's), `settings_sidebar_clone_context`, `settings_sidebar_clone_weak` | `Vec<Item>::push` (it has identical twins) and the two copies a row's click is made of | the settings section |
//! | `message_menu_build_call` | the `call` (E8 rel32) of the menu build function in its live caller; its target is the build function | message menu |
//! | (from `message_menu_push`, [`MENU_ITEM_DROP_TAIL`]) | the entry record's drop glue: the call in the cleanup the compiler puts right after the append helper, which drops the record when growing the `Vec` fails ([`MenuItemDrop`]) | a deleted message's menu entries (2.4.11) |

use crate::signatures::{ResolveError, Signature};
use std::fmt;

pub const HTTP_SEND: &str = "http_send";
pub const HTTP_POLL: &str = "http_poll";
pub const BYTES_STATIC: &str = "bytes_static_vtable";
/// Offset of `poll` in a Rust trait-object vtable for `dyn Future`: drop, size, align, then `poll`.
pub const POLL_SLOT: u32 = 0x18;
pub const RUST_ALLOC: &str = "rust_alloc";
pub const RUST_DEALLOC: &str = "rust_dealloc";
pub const GATEWAY_REGISTRY: &str = "gateway_registry";
pub const GATEWAY_SEND: &str = "gateway_send";
pub const GATEWAY_SEND_TEXT: &str = "gateway_send_text";
pub const GATEWAY_INFLATE: &str = "gateway_inflate";
pub const GATEWAY_FRAME: &str = "gateway_frame";
pub const CLIENT_STATE: &str = "client_state";
pub const MENU_PUSH: &str = "message_menu_push";
pub const MENU_AFTER_ANCHOR: &str = "message_menu_after_anchor";
pub const MENU_BUILD_CALL: &str = "message_menu_build_call";
pub const USER_PUSH: &str = "user_menu_push";
/// The builder of the menu on a person, found by `phoecord-sigs` only (it takes the user's id in
/// `rdx` and the server's in `r9`).
pub const USER_BUILDER: &str = "user_menu_builder";
pub const USER_AFTER: &str = "user_menu_after_anchor";
pub const CHANNEL_PUSH: &str = "channel_menu_push";
pub const CHANNEL_AFTER: &str = "channel_menu_after_anchor";
pub const SERVER_PUSH: &str = "server_menu_push";
pub const SERVER_AFTER: &str = "server_menu_after_anchor";
pub const LINK_WEBSITE_TRUSTED: &str = "link_website_trusted";
pub const LINK_PROTOCOL_TRUSTED: &str = "link_protocol_trusted";
pub const LINK_SUSPICIOUS_DOWNLOAD: &str = "link_suspicious_download";
pub const JUMP_REJECTION: &str = "jump_rejection";
pub const MODIFIER_UPDATE: &str = "modifier_update";
pub const LAST_EDITABLE_PICK: &str = "last_editable_pick";
pub const REACTION_ADD: &str = "reaction_add";
pub const REACTION_COMMAND_STEP: &str = "reaction_command_step";
pub const REACTION_COMMAND_STEP_TWIN: &str = "reaction_command_step_twin";
pub const RAIL_ITEMS_CLONE: &str = "rail_items_clone";
pub const DM_LIST_IDS: &str = "dm_list_ids";
pub const DM_LIST_SYNC: &str = "dm_list_sync";
pub const DM_LIST_ROW_HEIGHT: &str = "dm_list_row_height";
pub const DM_LIST_ROW: &str = "dm_list_row";
pub const WINDOW_VIEW_STACK: &str = "window_view_stack";
pub const DM_LIST_SCROLL_TO: &str = "dm_list_scroll_to";
pub const VOICE_USER_ROW: &str = "voice_user_row";
/// The user panel render and the wrapper its last call reaches (CallTimer's panel stack).
pub const USER_PANEL_RENDER: &str = "user_panel_render";
pub const USER_PANEL_WRAP: &str = "user_panel_wrap";
pub const MEMBER_ROW_BUILD: &str = "member_row_build";
/// Not a signature: the name [`Scan::menu_item_drop`] reports its misses under.
pub const MENU_ITEM_DROP: &str = "message_menu_item_drop";

/// The message menu's append helper from `+0x3b`, `None` a masked byte: the tail of the copy and
/// return (`mov ecx, 0x1f8` .. `ret`; the record size, bytes 1 to 4, is the build's own, 0x210 on
/// 0.1.0.2498, and replaces these), then the helper's cleanup (`mov [rsp+0x10], rdx` .. `mov rcx,
/// [rbp-0x10]`) and its `call rel32` of the record's drop glue (the last five bytes). Every copy
/// of the helper in 0.1.0.2208 has this tail with the drop glue of its own record type.
pub const MENU_ITEM_DROP_TAIL: (u32, &[Option<u8>]) = {
    const B: &[Option<u8>] = &[
        Some(0xB9),
        Some(0xF8),
        Some(0x01),
        Some(0x00),
        Some(0x00), // mov ecx, 0x1f8
        Some(0x48),
        Some(0x8B),
        Some(0x75),
        Some(0xF0), // mov rsi, [rbp-0x10]
        Some(0xF3),
        Some(0xA4), // rep movsb
        Some(0x49),
        Some(0xFF),
        Some(0xC6), // inc r14
        Some(0x4C),
        Some(0x89),
        Some(0x73),
        Some(0x10), // mov [rbx+0x10], r14
        Some(0x48),
        Some(0x83),
        Some(0xC4),
        Some(0x30), // add rsp, 0x30
        Some(0x5B),
        Some(0x5F),
        Some(0x5E),
        Some(0x41),
        Some(0x5E),
        Some(0x5D),
        Some(0xC3),
        Some(0x48),
        Some(0x89),
        Some(0x54),
        Some(0x24),
        Some(0x10), // mov [rsp+0x10], rdx
        Some(0x55),
        Some(0x41),
        Some(0x56),
        Some(0x56),
        Some(0x57),
        Some(0x53),
        Some(0x48),
        Some(0x83),
        Some(0xEC),
        Some(0x20), // sub rsp, 0x20
        Some(0x48),
        Some(0x8D),
        Some(0x6A),
        Some(0x30), // lea rbp, [rdx+0x30]
        Some(0x48),
        Some(0x8B),
        Some(0x4D),
        Some(0xF0), // mov rcx, [rbp-0x10]
        Some(0xE8),
        None,
        None,
        None,
        None, // call drop
    ];
    (0x3b, B)
};
pub const ELEMENT_DIV: &str = "element_div";
pub const ELEMENT_PUSH_CHILD: &str = "element_push_child";
pub const ELEMENT_INTO_ANY: &str = "element_into_any";
pub const ELEMENT_TEXT: &str = "element_text";
pub const ELEMENT_IMAGE: &str = "element_image";
pub const ELEMENT_IMAGE_SOURCE: &str = "element_image_source";
pub const ELEMENT_IMAGE_INTO_ANY: &str = "element_image_into_any";
/// Where, in the image element's constructor (the `element_image` signature's bytes), it calls
/// `StyleRefinement::default`.
pub const IMAGE_STYLE_CALL: u32 = 0x4b;
pub const ELEMENT_STYLE: &str = "element_style";
pub const ELEMENT_GROUP: &str = "element_group";
pub const ELEMENT_STYLE_DEFAULT: &str = "element_style_default";
pub const SETTINGS_HEADER: &str = "settings_header";
pub const SETTINGS_TITLE: &str = "settings_title";
pub const SIDEBAR_LIST: &str = "settings_sidebar_list";
pub const SIDEBAR_ROW: &str = "settings_sidebar_row";
pub const SIDEBAR_ROW_VTABLE: &str = "settings_sidebar_row_vtable";
pub const SIDEBAR_PUSH: &str = "settings_sidebar_push";
pub const SIDEBAR_CLONE_CONTEXT: &str = "settings_sidebar_clone_context";
pub const SIDEBAR_CLONE_WEAK: &str = "settings_sidebar_clone_weak";
pub const ELEMENT_LAYOUT: &str = "element_layout";
pub const ELEMENT_CLICK: &str = "element_click";
pub const ELEMENT_ID: &str = "element_id";
pub const PROFILE_POPOUT_OPEN: &str = "profile_popout_open";
pub const PROFILE_POPOUT_WORKSPACE_TYPE: &str = "profile_popout_workspace_type";
pub const PRESS_HITBOX_IS_HOVERED: &str = "press_hitbox_is_hovered";
pub const PRESS_MOUSE_DOWN_LISTENERS: &str = "press_mouse_down_listeners";
pub const PRESS_PROPAGATE_EVENT: &str = "press_propagate_event";
pub const DISMISS_BUILD: &str = "dismiss_build";
pub const DISMISS_REGISTER: &str = "dismiss_register";
pub const ELEMENT_INPUT_NEW: &str = "element_input_new";
pub const ELEMENT_INPUT_READ: &str = "element_input_read";
pub const ELEMENT_INPUT_VALUE: &str = "element_input_value";
pub const ELEMENT_INPUT_BAR: &str = "element_input_bar";
pub const ELEMENT_INPUT_INTO_ANY: &str = "element_input_into_any";
pub const FRAME_SCHEDULE: &str = "frame_schedule";
pub const APP_NOTIFY: &str = "app_notify";

/// Why a locator found nothing usable.
#[derive(Debug, PartialEq, Eq)]
pub enum LocatorError {
    /// The signature table of this build has no entry of that name.
    Missing(&'static str),
    /// The entry exists but did not resolve to exactly one place.
    Unresolved(&'static str, ResolveError),
    /// It resolved to an address outside the module image.
    OutOfImage(&'static str, u32),
    /// A `call` was expected at the address and something else is there.
    NotACall(&'static str, u32),
    /// It resolved, but not to the function another entry of the same thing leads to.
    Disagrees(&'static str, u32),
    /// The structural locator missed and the signature table has no entry either.
    Structural(&'static str, String),
    /// The target was found, but a field offset it holds could not be read from its code.
    NoOffset(&'static str, u32),
    /// The function was found, but this build is not known to lay out what PhoeCord writes into
    /// what it makes as PhoeCord does.
    Layout(&'static str, String),
}

impl fmt::Display for LocatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LocatorError::Missing(n) => write!(f, "{n}: no signature for this build"),
            LocatorError::Unresolved(n, e) => write!(f, "{n}: {e}"),
            LocatorError::OutOfImage(n, rva) => write!(f, "{n}: rva {rva:#x} is outside the image"),
            LocatorError::NotACall(n, rva) => write!(f, "{n}: no call at rva {rva:#x}"),
            LocatorError::Structural(n, why) => {
                write!(f, "{n}: {why}; no signature for this build")
            }
            LocatorError::NoOffset(n, rva) => {
                write!(f, "{n}: no field offset read from the code at rva {rva:#x}")
            }
            LocatorError::Layout(n, why) => {
                write!(f, "{n}: not used on this build: {why}")
            }
            LocatorError::Disagrees(n, rva) => {
                write!(
                    f,
                    "{n}: rva {rva:#x} is not where the other signature leads"
                )
            }
        }
    }
}

impl std::error::Error for LocatorError {}

/// A located address (an RVA) tagged with what it points at.
#[derive(Debug, PartialEq, Eq)]
pub struct Found<T> {
    pub rva: u32,
    pub target: T,
}

/// Entry of the transport's `send` function.
#[derive(Debug, PartialEq, Eq)]
pub struct HttpSend;
/// The response future's vtable; its `poll` slot is at [`POLL_SLOT`].
#[derive(Debug, PartialEq, Eq)]
pub struct HttpPoll;
/// `bytes`'s static vtable: a `Bytes` with it never frees its buffer.
#[derive(Debug, PartialEq, Eq)]
pub struct BytesStatic;
/// The host's `__rust_alloc` and `__rust_dealloc` (the second is `dealloc_rva`).
#[derive(Debug, PartialEq, Eq)]
pub struct Allocator {
    pub dealloc_rva: u32,
}
/// The gateway event registry.
#[derive(Debug, PartialEq, Eq)]
pub struct GatewayRegistry;
/// The function that inflates one incoming gateway frame into its JSON text (2.2.3).
#[derive(Debug, PartialEq, Eq)]
pub struct GatewayInflate;
/// The encoder of outgoing gateway frames (2.2.4): takes a typed command, not JSON.
#[derive(Debug, PartialEq, Eq)]
pub struct GatewaySend;

/// The connection loop's `send_text`: every outgoing text frame ends in it (2.2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GatewaySendText;
/// The client's per-frame gateway handler (2.2.3): delivers queued payloads.
#[derive(Debug, PartialEq, Eq)]
pub struct GatewayFrame;
/// Offset of `guild_versions` (a `BTreeMap`: root pointer, height, length) in `ClientState` on the
/// builds a signature table covers; elsewhere the locator reads it.
pub const GUILD_VERSIONS: usize = 0x88;
/// The serializer of the gateway session's `ClientState`, which `IDENTIFY` carries (2.2.7).
#[derive(Debug, PartialEq, Eq)]
pub struct ClientState {
    /// Which argument the state is, counting from 0.
    pub state_arg: u8,
    /// Byte offset in the state of `guild_versions`.
    pub guild_versions: usize,
}
/// The link classifier's check that a website is trusted (2.3.20).
#[derive(Debug, PartialEq, Eq)]
pub struct LinkWebsiteTrusted;
/// The same check for an app protocol (`steam://`, `ms-settings:`).
#[derive(Debug, PartialEq, Eq)]
pub struct LinkProtocolTrusted;
/// The detector of download links the client warns about.
#[derive(Debug, PartialEq, Eq)]
pub struct LinkSuspiciousDownload;
/// The check that refuses a jump to a message of a blocked, ignored or likely spamming author.
#[derive(Debug, PartialEq, Eq)]
pub struct JumpRejection;
/// The per-event writer of the window input state's modifier bytes (ctrl `+0xe6f`, alt `+0xe70`,
/// shift `+0xe71`, win `+0xe72`; live probe, `re-2-3-20-shift-probe-2026-12-01.md`).
#[derive(Debug, PartialEq, Eq)]
pub struct ModifierUpdate;
/// The predicate the "last editable message of a channel" scan calls on each message: the
/// message when it is the user's and editable, else null (2.4.11).
#[derive(Debug, PartialEq, Eq)]
pub struct LastEditablePick;
/// The `to_vec` the rail's sync makes of the shared rail items, `(out, ptr, len)` with 0x48-byte
/// items, before it builds the rail's rows from them (2.3.19).
#[derive(Debug, PartialEq, Eq)]
pub struct RailItemsClone;
/// The DM list's channel ids, `(state, cx) -> &[u64]` (a 16-byte return in `rax:rdx`); the list
/// gives its rows these ids in this order (2.3.19).
#[derive(Debug, PartialEq, Eq)]
pub struct DmListIds;
/// The DM list section's sync step, `(out, section, at, visible, force: u8, window, cx)`: with
/// `force` set it syncs the list and hands the virtual list its rows again (P.84).
#[derive(Debug, PartialEq, Eq)]
pub struct DmListSync;
/// `(row, section state, rows) -> f32`: the height the DM list's sync gives a row, before the
/// zoom (#1526).
#[derive(Debug, PartialEq, Eq)]
pub struct DmListRowHeight;
/// `(out, state, section, row, section state, window, cx) -> out`: draws one row of the DM list
/// and leaves its `AnyElement` in `out` (#1526).
#[derive(Debug, PartialEq, Eq)]
pub struct DmListRow;
/// `(offset: f64, view: f64, some, dm, rows above) -> f64`: the DM list's offset that shows the
/// DM just selected (#1526).
#[derive(Debug, PartialEq, Eq)]
pub struct DmListScrollTo;

/// The builder of a voice user's row in the channel list (P.25).
#[derive(Debug, PartialEq, Eq)]
pub struct VoiceUserRow;
/// The user area's panel stack: the wrapper function (`Found::rva` is the render's), or `None`
/// when the render returns the stack `Div` itself (Windows Canary 2.0.101917).
#[derive(Debug, PartialEq, Eq)]
pub struct UserPanel {
    pub wrap_rva: Option<u32>,
}
/// The builder of a member list row (ForceOwnerCrown).
#[derive(Debug, PartialEq, Eq)]
pub struct MemberRowBuild;
/// The `+:emoji:` patch's two functions (2.4.11): the reaction call and the command's step that
/// leads to it.
#[derive(Debug, PartialEq, Eq)]
pub struct EmojiCommand {
    pub command_step_rva: u32,
    /// A byte-identical second copy of the step, when the build has one (0.1.0.2498): which of
    /// the two `+:emoji:` runs through is not known, so both are hooked.
    pub twin_step_rva: Option<u32>,
}
/// The drop glue of the message menu's entry record, `drop_in_place(record)`: what the client
/// runs on a record it no longer keeps (2.4.11).
#[derive(Debug, PartialEq, Eq)]
pub struct MenuItemDrop;
/// A function of the client's media library that builds a picture's URL (2.3.8, 2.3.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureUrl {
    /// A user's avatar.
    Avatar,
    /// A user's profile banner.
    UserBanner,
    /// A server's banner.
    GuildBanner,
    /// A channel's icon (group chats).
    ChannelIcon,
    /// A server's icon.
    GuildIcon,
    /// An avatar decoration preset.
    DecorationPreset,
    /// A shop product, by its number (Discord 2.0.x: an avatar decoration too).
    Product,
    /// One of the two functions that append `size=`.
    SizeFirst,
    /// The other one.
    SizeSecond,
    /// The formatter that adds `width`, `height` and the rest to an attachment's URL (2.3.9).
    AttachmentUrl,
}

impl PictureUrl {
    pub const ALL: [PictureUrl; 10] = [
        PictureUrl::Avatar,
        PictureUrl::UserBanner,
        PictureUrl::GuildBanner,
        PictureUrl::ChannelIcon,
        PictureUrl::GuildIcon,
        PictureUrl::DecorationPreset,
        PictureUrl::Product,
        PictureUrl::SizeFirst,
        PictureUrl::SizeSecond,
        PictureUrl::AttachmentUrl,
    ];

    /// The name of the signature that finds this function.
    pub fn signature(self) -> &'static str {
        match self {
            PictureUrl::Avatar => "picture_url_avatar",
            PictureUrl::UserBanner => "picture_url_user_banner",
            PictureUrl::GuildBanner => "picture_url_guild_banner",
            PictureUrl::ChannelIcon => "picture_url_channel_icon",
            PictureUrl::GuildIcon => "picture_url_guild_icon",
            PictureUrl::DecorationPreset => "picture_url_decoration",
            PictureUrl::Product => "picture_url_product",
            PictureUrl::SizeFirst => "picture_size_first",
            PictureUrl::SizeSecond => "picture_size_second",
            PictureUrl::AttachmentUrl => "picture_attachment_url",
        }
    }
}

/// Entry of one [`PictureUrl`] function. The calling conventions of the two that are hooked are in
/// `cdn`.
#[derive(Debug, PartialEq, Eq)]
pub struct PictureUrlBuilder {
    pub builds: PictureUrl,
}

/// A place where Phoenix uses the 200 % volume ceiling (VolumeBooster, 2.3.16). Each is one
/// instruction with a `[rip+disp32]` operand that reads the shared `200.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeSite {
    /// The clamp of a user's volume before the client stores it.
    UserClamp,
    /// The same clamp of a stream's volume.
    StreamClamp,
    /// The voice driver's clamp of a volume on its way to the audio side.
    EngineClamp,
    /// The maximum of the volume slider in the menus ("User Volume", "Stream Volume").
    MenuSliderMax,
    /// The stream volume button's slider: dragged position times the maximum.
    StreamDrag,
    /// The same slider's filled part: value divided by the maximum.
    StreamFill,
    /// The same slider's step up: not above the maximum.
    StreamKeys,
}

impl VolumeSite {
    pub const ALL: [VolumeSite; 7] = [
        VolumeSite::UserClamp,
        VolumeSite::StreamClamp,
        VolumeSite::EngineClamp,
        VolumeSite::MenuSliderMax,
        VolumeSite::StreamDrag,
        VolumeSite::StreamFill,
        VolumeSite::StreamKeys,
    ];

    /// The name of the signature that finds this place.
    pub fn signature(self) -> &'static str {
        match self {
            VolumeSite::UserClamp => "volume_user_ceiling",
            VolumeSite::StreamClamp => "volume_stream_ceiling",
            VolumeSite::EngineClamp => "volume_engine_ceiling",
            VolumeSite::MenuSliderMax => "volume_menu_slider_call",
            VolumeSite::StreamDrag => "volume_stream_slider_drag",
            VolumeSite::StreamFill => "volume_stream_slider_fill",
            VolumeSite::StreamKeys => "volume_stream_slider_keys",
        }
    }

    /// How far into the signature table's match the instruction starts on `build` (a structural
    /// result is the instruction itself, [`Scan::volume_load`]); for a site with
    /// [`VolumeSite::in_callee`], how far in the `call` to its function starts. Only the stream
    /// slider's fill differs: 0.1.0.2498's pattern has a `mov [rbp+disp32]` between the compare
    /// and the divide (read from both builds with the loader's own opcode check, 2.4.21).
    pub fn offset(self, build: &str) -> u32 {
        match self {
            VolumeSite::UserClamp | VolumeSite::StreamClamp => 22,
            VolumeSite::MenuSliderMax => 19,
            VolumeSite::EngineClamp | VolumeSite::StreamDrag => 17,
            VolumeSite::StreamFill if build == "0.1.0.2498" => 20,
            VolumeSite::StreamFill | VolumeSite::StreamKeys => 16,
        }
    }

    /// For a site whose function cannot be told from its twins by its own code: how far into the
    /// function called at [`VolumeSite::offset`] the instruction starts on `build` (`0xDD` on
    /// 0.1.0.2208, `0xCE` on 0.1.0.2498: the callee is the same function, 548 and 498 bytes).
    pub fn in_callee(self, build: &str) -> Option<u32> {
        match self {
            VolumeSite::MenuSliderMax if build == "0.1.0.2498" => Some(0xCE),
            VolumeSite::MenuSliderMax => Some(0xDD),
            _ => None,
        }
    }

    /// The instruction's first four bytes; its `disp32` follows.
    pub fn opcode(self) -> [u8; 4] {
        let (operation, register) = match self {
            // movss xmm6 / xmm2, mulss xmm6, divss xmm0, minss xmm6
            VolumeSite::UserClamp | VolumeSite::StreamClamp | VolumeSite::EngineClamp => {
                (0x10, 0x35)
            }
            VolumeSite::MenuSliderMax => (0x10, 0x15),
            VolumeSite::StreamDrag => (0x59, 0x35),
            VolumeSite::StreamFill => (0x5E, 0x05),
            VolumeSite::StreamKeys => (0x5D, 0x35),
        };
        [0xF3, 0x0F, operation, register]
    }
}

/// The instruction at one [`VolumeSite`].
#[derive(Debug, PartialEq, Eq)]
pub struct VolumeLoad {
    pub site: VolumeSite,
}

/// The signature of the avatar crop window's zoom slider (UnlockedAvatarZoom, P.56): the end of
/// the code that builds the slider, up to its call of the generic range constructor.
pub const AVATAR_CROP_ZOOM: &str = "avatar_crop_zoom_slider_call";
/// How far into that match the maximum's load starts (`movss xmm2, [rip+disp32]`, eight bytes
/// before the call; the minimum's `movss xmm1` is the eight bytes before it).
pub const AVATAR_CROP_ZOOM_OFFSET: u32 = 40;

/// The load of the crop slider's maximum, the shared `2.0` (0.1.0.2498 only: phoecord-recon
/// `re-2-3-18-viewer-2498-2026-12-08.md` §7).
#[derive(Debug, PartialEq, Eq)]
pub struct AvatarCropZoom;

/// A view whose render function the UI surfaces of 2.3.15–2.3.23 hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// `chat::pane_parts::ComposerView` (2.3.15).
    Composer,
    /// `user_panel_view::PanelView` (2.3.17).
    AccountPanel,
    /// `media_viewer::view::Viewer` (2.3.18).
    MediaViewer,
    /// `media_viewer::video::VideoView` (2.3.18).
    Video,
    /// `ui::rail::view::RailView` (2.3.19).
    Rail,
    /// `ui::rail::tile_view::RailTileView` (2.3.19).
    RailTile,
    /// `ui::rail::tile_view::RailFolderView` (2.3.19).
    RailFolder,
    /// `ui::rail::tile_view::RailDmView` (2.3.19).
    RailDm,
    /// `ui::rail::tile_view::RailActionView` (2.3.19).
    RailAction,
    /// `ui::sidebar::channels::ChannelListView` (2.3.19).
    ChannelList,
    /// `ui::sidebar::channel_row_view::ChannelRowView` (2.3.19).
    ChannelRow,
    /// `ui::sidebar::dm_row_view::DmRowView` (2.3.19).
    DmRow,
    /// `ui::sidebar::banner::GuildHeaderView` (2.3.19).
    GuildHeader,
    /// `member_row_view::MemberRowView` (2.3.19).
    MemberRow,
    /// `workspace::ChromeView` (2.3.23).
    WindowChrome,
    /// `discord_desktop_profile::nav::profile::ProfileView` (2.3.14).
    Profile,
    /// `app::DiscordApp`, the root of the whole client (2.3.21, the overlay).
    App,
    /// `chat::row_view::RowView`, one row of the message list (2.3.4).
    MessageRow,
    /// `nav::overlays::LayerHost`, which draws the window's layer stack: modals and their scrim,
    /// settings, overlays (2.3.12).
    LayerHost,
    /// `mana_gpui::components::avatar::Avatar` (2.4.16): not a view but a component; its
    /// locator is the closure of GPUI's cached component path, which has a render's signature
    /// (`out`, the component's cell, window, cx) and writes an `AnyElement` to `out`.
    Avatar,
    /// A second copy of [`View::Avatar`]'s closure (Linux 2.0.101321 compiles two, 3.4.4).
    Avatar2,
    /// The closures that take [`View::Avatar`]'s component out of a plain `Option` cell (no
    /// `RefCell` flag): the popout's avatar on Linux 2.0.101321 (3.4.4).
    Avatar3,
    Avatar4,
    /// `features_ui::profile_banner::BaseUserProfileBanner`, a profile's or a popout's banner
    /// (P.1): a component like [`View::Avatar`], whose cell the closure gets through a pointer.
    /// The client compiles up to four copies of the closure (four on Linux 2.0.101652); each is a
    /// view of its own.
    Banner,
    Banner2,
    Banner3,
    Banner4,
    /// The builder of a profile's roles section, the one function loading "Collapse Roles"
    /// (P.1): no view render, but its first arguments are a render's (`out`, then the
    /// `ProfileView`), and it writes the section's element to `out`. Stable 2.0.101321's takes 13
    /// arguments, its window and context the last two; [`crate::hooks::view_wrap::RenderCall`]'s
    /// `window` and `cx` are then not them, and no hook of this view reads them.
    ProfileRoles,
    /// `chat::typing::TypingIndicator`, the "… is typing" line under the chat input (2.3.15).
    Typing,
    /// The chat input's button row (gift, GIF, stickers, emoji, apps): no view, the one function
    /// loading `gift-button.wrap`, `(out, pane, _, _, window, cx)`, which writes the row's
    /// element to `out` (`phoecord_sigs::locate::composer::composer_buttons`). Found
    /// structurally only: no build's table has a pattern for it.
    ComposerButtons,
    /// `discord_desktop_chat_editor_view::edit_field::EditField`, the box a message is edited in
    /// (`hooks::edit_box`): the component's own render, `(out, &mut field, window, app)`
    /// (`phoecord_sigs::locate::composer::edit_field`). It returns a `Div`, not an `AnyElement`:
    /// only what runs before it can add to the box. Found structurally only.
    EditField,
    /// What draws a server's tooltip in the server list (P.81): the render of what is under its
    /// line, `(out: &mut Option<AnyElement>, &self, window, cx)`, whose `self` keeps the
    /// server's id (`phoecord_sigs::locate::server_tooltip`). Found structurally only.
    ServerTooltip,
    /// `discord_desktop_profile::nav::profile::status_bubble::Hosted`, the custom status's
    /// thought bubble on a profile (P.85's probe, `hooks::status_bubble_probe`): a component like
    /// [`View::Avatar`], the closures of GPUI's component path that render it
    /// (`phoecord_sigs::table::elements::status_bubble_closures`).
    StatusBubble,
    StatusBubble2,
    /// The closures that render the message row's body on 2.0.x
    /// (`discord_desktop_message_row::chat::row_body::Lowered`, `phoecord_sigs::table::body`),
    /// `(out, env, window, cx)`: the message's content, made while GPUI lays the row out, after
    /// [`View::MessageRow`]'s render returned (`hooks::message_body`). Found structurally only.
    MessageBody,
    MessageBody2,
    MessageBody3,
    /// The GIF picker's render, `(out, picker, window, cx)`, which writes the whole picker's
    /// element to `out` (`phoecord_sigs::locate::gif_picker`, P.12). Found structurally only.
    GifPicker,
    /// `discord_desktop_chat::voice_messages::player::VoiceMessageView`, a voice message's player
    /// in the chat (P.16; media probe v11 on Development 2.0.100825). Found structurally only.
    VoiceMessage,
    /// `discord_desktop_features_ui::features_ui::discord_video_player::DiscordVideoPlayer`, the
    /// player of a video in the chat (P.83; media probe v11). Found structurally only: a view's
    /// render up to 2.0.100825, the component's own render `(out, player, window, cx)` from
    /// 2.0.101652 on (#1154, `phoecord_sigs::locate::video_player`).
    VideoPlayer,
    /// `discord_desktop_quests::nav::quest_bar::QuestBar`, the quest card above the account panel
    /// (HideNitroClutter). Found structurally only.
    QuestBar,
    /// `discord_desktop_quests::nav::quest_bar_bounty::QuestBarBountyView`, the other form of
    /// that card (HideNitroClutter). Found structurally only.
    QuestBarBounty,
}

impl View {
    pub const ALL: [View; 42] = [
        View::Composer,
        View::AccountPanel,
        View::MediaViewer,
        View::Video,
        View::Rail,
        View::RailTile,
        View::RailFolder,
        View::RailDm,
        View::RailAction,
        View::ChannelList,
        View::ChannelRow,
        View::DmRow,
        View::GuildHeader,
        View::MemberRow,
        View::WindowChrome,
        View::Profile,
        View::App,
        View::MessageRow,
        View::LayerHost,
        View::Avatar,
        View::Avatar2,
        View::Avatar3,
        View::Avatar4,
        View::Banner,
        View::Banner2,
        View::Banner3,
        View::Banner4,
        View::ProfileRoles,
        View::Typing,
        View::ComposerButtons,
        View::EditField,
        View::ServerTooltip,
        View::StatusBubble,
        View::StatusBubble2,
        View::MessageBody,
        View::MessageBody2,
        View::MessageBody3,
        View::GifPicker,
        View::VoiceMessage,
        View::VideoPlayer,
        View::QuestBar,
        View::QuestBarBounty,
    ];

    /// The name of the signature that finds this view's render function.
    pub fn signature(self) -> &'static str {
        match self {
            View::Composer => "composer_render",
            View::AccountPanel => "account_panel_render",
            View::MediaViewer => "media_viewer_render",
            View::Video => "video_view_render",
            View::Rail => "rail_view_render",
            View::RailTile => "rail_tile_render",
            View::RailFolder => "rail_folder_render",
            View::RailDm => "rail_dm_render",
            View::RailAction => "rail_action_render",
            View::ChannelList => "channel_list_render",
            View::ChannelRow => "channel_row_render",
            View::DmRow => "dm_row_render",
            View::GuildHeader => "guild_header_render",
            View::MemberRow => "member_row_render",
            View::WindowChrome => "window_chrome_render",
            View::Profile => "profile_render",
            View::App => "app_render",
            View::MessageRow => "message_row_render",
            View::LayerHost => "layer_host_render",
            View::Avatar => "avatar_render",
            View::Avatar2 => "avatar_render_2",
            View::Avatar3 => "avatar_render_3",
            View::Avatar4 => "avatar_render_4",
            View::Banner => "banner_render",
            View::Banner2 => "banner_render_2",
            View::Banner3 => "banner_render_3",
            View::Banner4 => "banner_render_4",
            View::ProfileRoles => "profile_roles_render",
            View::Typing => "typing_render",
            View::ComposerButtons => "composer_buttons_render",
            View::EditField => "edit_field_render",
            View::ServerTooltip => "server_tooltip_render",
            View::StatusBubble => "status_bubble_render",
            View::StatusBubble2 => "status_bubble_render_2",
            View::MessageBody => "message_body_render",
            View::MessageBody2 => "message_body_render_2",
            View::MessageBody3 => "message_body_render_3",
            View::GifPicker => "gif_picker_render",
            View::VoiceMessage => "voice_message_render",
            View::VideoPlayer => "video_player_render",
            View::QuestBar => "quest_bar_render",
            View::QuestBarBounty => "quest_bar_bounty_render",
        }
    }
}

/// Entry of a view's `Render::render`.
#[derive(Debug, PartialEq, Eq)]
pub struct ViewRender {
    pub view: View,
}

/// GPUI's `div()` (the `Found` RVA) with the two functions needed to give it children and hand
/// it back as an element (`crate::hooks::element`).
#[derive(Debug, PartialEq, Eq)]
pub struct ElementBuilders {
    /// Pushes an `AnyElement` onto a `Div`'s children.
    pub push_child_rva: u32,
    /// Turns a `Div` into an `AnyElement`.
    pub into_any_rva: u32,
}

/// What `crate::hooks::element::Styling` needs: `Styled::style` of a `Div` (the `Found` RVA)
/// and the three other functions.
#[derive(Debug, PartialEq, Eq)]
pub struct ElementStyling {
    /// A `Div`'s interactivity.
    pub interactivity_rva: u32,
    /// `StyleRefinement::default()`.
    pub default_style_rva: u32,
    /// `__rust_alloc`.
    pub alloc_rva: u32,
}

/// What `crate::hooks::settings_sidebar` hooks (the `Found` RVA: the function that takes the
/// sidebar's finished list) and builds with (2.3.24).
#[derive(Debug, PartialEq, Eq)]
pub struct SettingsSidebar {
    /// The page row builder.
    pub row_rva: u32,
    /// The vtable of a page row's click, in the read-only data.
    pub row_vtable_rva: u32,
    /// `Vec<Item>::push`, or only the growth of the list's buffer where `push_grows`.
    pub push_rva: u32,
    /// Whether the build's render copies and counts a pushed item itself (2.0.101652).
    pub push_grows: bool,
    /// The copies of a row's click: its context and its weak handle. No context clone where the
    /// render makes that copy itself (2.0.101652): PhoeCord then makes it too
    /// (`hooks::settings_sidebar::clone_counted`).
    pub clone_context_rva: Option<u32>,
    pub clone_weak_rva: u32,
    /// What the `Found` RVA is: the list's function, or the render's own call of the list's
    /// method where the build inlines that function (2.0.x).
    pub list: SidebarList,
}

/// What a build's sidebar render does in its own code instead of calling a function, as the
/// structural locators read it (`phoecord_sigs::table::settings::Captures`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarInlined {
    /// The clone of a row's context.
    pub context: bool,
    /// The copy and the count of a pushed item.
    pub push: bool,
}

/// Where the settings sidebar's finished list is caught.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarList {
    /// The entry of the function the render hands the list to (`settings_sidebar_list`, the list
    /// in `r9`): an inline hook (0.1.0.2208, 0.1.0.2498).
    Function,
    /// The render's `call qword ptr [rip + slot]` (Control Flow Guard's dispatch, the method in
    /// `rax`) that hands the list to its method, the list in the first stack argument: the call is
    /// redirected (2.0.x, found structurally as `sidebar_list_call`).
    Call,
    /// System V (Linux 2.0.x, 3.4.4): the render's `call reg` to the list's method, the list in
    /// `r8`; the instruction that loads the register is redirected
    /// (`hooks::settings_sidebar::redirect_dyn_call`). On arm64 (macOS, P.89) the render's
    /// `blr xN`, the list in `x3`: it and the instruction before it are redirected
    /// (`hooks::settings_sidebar::redirect_blr`).
    Register,
}

/// `call qword ptr [rip + disp32]`'s opcode, the list call 2.0.x makes.
pub const CALL_RIP_SLOT: [u8; 2] = [0xFF, 0x15];

/// What `crate::hooks::settings_title` hooks: the `Found` RVA is the settings pane's header, and
/// this is the function that gives a page's title (2.3.24).
#[derive(Debug, PartialEq, Eq)]
pub struct SettingsTitle {
    pub title_rva: u32,
}

/// The whole of `StyleRefinement::default()`, the `Found` RVA: it names the offset and the unset
/// tag of every field `crate::hooks::style` writes.
#[derive(Debug, PartialEq, Eq)]
pub struct ElementLayout;

/// What `crate::hooks::click::Clicks` needs. The `Found` RVA is where paint takes a `Div`'s
/// click listeners, which fixes their offset.
#[derive(Debug, PartialEq, Eq)]
pub struct ElementClicks {
    /// Where layout reads a `Div`'s element id, which fixes its offset.
    pub id_read_rva: u32,
    /// A `Div`'s interactivity.
    pub interactivity_rva: u32,
    /// `__rust_alloc`.
    pub alloc_rva: u32,
}

/// What `crate::hooks::frames::Frames` needs. The `Found` RVA is the function that puts a
/// callback on a window's next-frame list.
#[derive(Debug, PartialEq, Eq)]
pub struct FrameRequests {
    /// `App::notify` of one entity, its id in two halves.
    pub notify_rva: u32,
    /// Offset in a `Window` of its next-frame callbacks, from the function's own
    /// `mov r14, [rsi + disp32]` (`0x3070` on 0.1.0.2208, `0x3558` on 0.1.0.2498).
    pub callbacks: usize,
}

/// What `crate::hooks::input::Inputs` needs. The `Found` RVA is the constructor of an input
/// state that holds a value.
#[derive(Debug, PartialEq, Eq)]
pub struct ElementInput {
    /// The state behind its entity.
    pub read_rva: u32,
    /// A state's text.
    pub value_rva: u32,
    /// A search bar over a state.
    pub bar_rva: u32,
    /// The bar's `into_any_element`.
    pub into_any_rva: u32,
    /// `__rust_dealloc`.
    pub dealloc_rva: u32,
}

/// GPUI's text element: `into_any_element` of a `SharedString`.
#[derive(Debug, PartialEq, Eq)]
pub struct ElementText;

/// What `crate::hooks::image::Images` needs (2.4.12). The `Found` RVA is the client's image
/// element constructor.
#[derive(Debug, PartialEq, Eq)]
pub struct ElementImage {
    /// `ImageSource` from a `&str`.
    pub source_rva: u32,
    /// The element's `into_any_element`.
    pub into_any_rva: u32,
}

/// Another context menu's entry-append helper (the `Found` RVA) and its anchor.
#[derive(Debug, PartialEq, Eq)]
pub struct ContextMenu {
    pub after_anchor_rva: u32,
}

/// The message menu's entry-append helper (the `Found` RVA), with the two other places the hook
/// needs.
#[derive(Debug, PartialEq, Eq)]
pub struct MessageMenu {
    /// Return address of the call that appends the native "Copy Message Link" entry; `None` where
    /// it is not known (a build without a table whose entries share one push), and the entry is
    /// told by its element id instead ([`crate::ui::context_menu::MESSAGE_ANCHOR_ID`]).
    pub after_anchor_rva: Option<u32>,
    /// The `call` of the build function (E8 rel32) in its live caller.
    pub build_call_rva: u32,
}

/// What [`Scan::press_offsets`] finds: the fields a mouse-down listener on a `Div` uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressOffsets {
    pub hitbox_is_hovered: u32,
    pub mouse_down_listeners: u32,
    pub propagate_event: u32,
}

/// What [`Scan::profile_press`] finds: `open` and `hitbox_is_hovered` are functions,
/// `workspace_type` the address of 16 bytes of data, and the last two are offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfilePress {
    pub open: u32,
    pub workspace_type: u32,
    pub hitbox_is_hovered: u32,
    pub mouse_down_listeners: u32,
    pub propagate_event: u32,
}

/// What a locator scans: the signatures of the selected build and the client's `.text`, and what
/// the structural locators found on it (2.4.22), which comes first.
pub struct Scan<'a> {
    pub sigs: &'a [Signature],
    pub text: &'a [u8],
    pub text_rva: u32,
    /// `SizeOfImage`: every result must lie below it.
    pub image_len: u32,
    /// The structural targets of this build; a name they cover and find is taken from them, a
    /// miss falls back to the signature table.
    pub structural: Option<&'a crate::structural::Structural>,
    /// The key [`signatures::SignatureSet::select`] matched `sigs` on (`"<version>"` or
    /// `"<version>+<hash prefix>"`): [`Scan::http_layout`]'s AOB fallback is the layout of one
    /// build only, and must not run on another build's table just because its own `http_send`
    /// also happens to resolve (follow-up of PR #295, ruling 2026-12-05).
    pub build: &'a str,
}

/// The build [`crate::structural::HttpLayout::AOB_TABLE`] was written for: [`Scan::http_layout`]'s
/// fallback must not use it on any other build just because that build's own `http_send` also
/// happens to resolve (follow-up of PR #295, ruling 2026-12-05).
const AOB_TABLE_BUILD: &str = "0.1.0.2208";

/// `mov r14, [rsi + disp32]`: how `frame_schedule` reads the window's next-frame list.
const CALLBACKS_LOAD: [u8; 3] = [0x4C, 0x8B, 0xB6];
/// How far into `frame_schedule` that load is looked for.
const CALLBACKS_REACH: usize = 0x40;

impl Scan<'_> {
    /// [`Scan::rva`] for tests outside this module.
    #[cfg(test)]
    pub fn rva_of(&self, name: &'static str) -> Result<u32, LocatorError> {
        self.rva(name)
    }

    fn rva(&self, name: &'static str) -> Result<u32, LocatorError> {
        self.located(name).map(|(rva, _)| rva)
    }

    /// [`Scan::rva`], and whether a structural locator found it (`true`) rather than the
    /// signature table. Names whose table entry points before the place the hook needs
    /// ([`VolumeSite::offset`], [`AVATAR_CROP_ZOOM_OFFSET`]) are found structurally at the place
    /// itself, so their offset applies to a table match only.
    fn located(&self, name: &'static str) -> Result<(u32, bool), LocatorError> {
        let structural = match self.structural.and_then(|s| s.rva(name)) {
            Some(Ok(rva)) if rva >= self.image_len => {
                return Err(LocatorError::OutOfImage(name, rva));
            }
            Some(Ok(rva)) => return Ok((rva, true)),
            Some(Err(why)) => Some(why),
            None => None,
        };
        let Some(sig) = self.sigs.iter().find(|s| s.name == name) else {
            return Err(match structural {
                Some(why) => LocatorError::Structural(name, why),
                None => LocatorError::Missing(name),
            });
        };
        let rva = sig
            .resolve(self.text, self.text_rva)
            .map_err(|e| LocatorError::Unresolved(name, e))?;
        if rva >= self.image_len {
            return Err(LocatorError::OutOfImage(name, rva));
        }
        Ok((rva, false))
    }

    /// Where the `call rel32` at `rva` goes; `None` if there is none there.
    fn call_target(&self, rva: u32) -> Option<u32> {
        let at = rva.checked_sub(self.text_rva)? as usize;
        let [0xE8, a, b, c, d] = *self.text.get(at..at.checked_add(5)?)? else {
            return None;
        };
        rva.checked_add(5)?
            .checked_add_signed(i32::from_le_bytes([a, b, c, d]))
    }

    pub fn http_send(&self) -> Result<Found<HttpSend>, LocatorError> {
        Ok(Found {
            rva: self.rva(HTTP_SEND)?,
            target: HttpSend,
        })
    }

    pub fn http_poll(&self) -> Result<Found<HttpPoll>, LocatorError> {
        Ok(Found {
            rva: self.rva(HTTP_POLL)?,
            target: HttpPoll,
        })
    }

    pub fn bytes_static(&self) -> Result<Found<BytesStatic>, LocatorError> {
        Ok(Found {
            rva: self.rva(BYTES_STATIC)?,
            target: BytesStatic,
        })
    }

    /// Both shims or neither: a body allocated by one and freed by the wrong one corrupts the heap.
    pub fn allocator(&self) -> Result<Found<Allocator>, LocatorError> {
        let alloc = self.rva(RUST_ALLOC)?;
        let dealloc_rva = self.rva(RUST_DEALLOC)?;
        Ok(Found {
            rva: alloc,
            target: Allocator { dealloc_rva },
        })
    }

    pub fn gateway_registry(&self) -> Result<Found<GatewayRegistry>, LocatorError> {
        Ok(Found {
            rva: self.rva(GATEWAY_REGISTRY)?,
            target: GatewayRegistry,
        })
    }

    pub fn gateway_inflate(&self) -> Result<Found<GatewayInflate>, LocatorError> {
        Ok(Found {
            rva: self.rva(GATEWAY_INFLATE)?,
            target: GatewayInflate,
        })
    }

    /// The append helper and anchor of another context menu (`user`, `channel`, `server`): the
    /// `Found` RVA is the helper, the target the anchor's return address. Only with the `dll`
    /// feature: `MenuKind` comes from `phoecord-core`, which the CLI, installer and proxy do not link.
    #[cfg(feature = "dll")]
    pub fn context_menu(
        &self,
        kind: phoecord_core::MenuKind,
    ) -> Result<Found<ContextMenu>, LocatorError> {
        let (push, after) = match kind {
            phoecord_core::MenuKind::User => (USER_PUSH, USER_AFTER),
            phoecord_core::MenuKind::Channel => (CHANNEL_PUSH, CHANNEL_AFTER),
            phoecord_core::MenuKind::Server => (SERVER_PUSH, SERVER_AFTER),
            _ => return Err(LocatorError::Missing(MENU_PUSH)),
        };
        Ok(Found {
            rva: self.rva(push)?,
            target: ContextMenu {
                after_anchor_rva: self.rva(after)?,
            },
        })
    }

    /// The user menu's builder, which the user menu's ids are read from (2.4.21).
    pub fn user_menu_builder(&self) -> Result<u32, LocatorError> {
        self.rva(USER_BUILDER)
    }

    /// The message menu hook's push and build call, and its anchor's return address when known.
    pub fn message_menu(&self) -> Result<Found<MessageMenu>, LocatorError> {
        Ok(Found {
            rva: self.rva(MENU_PUSH)?,
            target: MessageMenu {
                after_anchor_rva: self.rva(MENU_AFTER_ANCHOR).ok(),
                build_call_rva: self.rva(MENU_BUILD_CALL)?,
            },
        })
    }

    pub fn link_website_trusted(&self) -> Result<Found<LinkWebsiteTrusted>, LocatorError> {
        Ok(Found {
            rva: self.rva(LINK_WEBSITE_TRUSTED)?,
            target: LinkWebsiteTrusted,
        })
    }

    pub fn link_protocol_trusted(&self) -> Result<Found<LinkProtocolTrusted>, LocatorError> {
        Ok(Found {
            rva: self.rva(LINK_PROTOCOL_TRUSTED)?,
            target: LinkProtocolTrusted,
        })
    }

    pub fn link_suspicious_download(&self) -> Result<Found<LinkSuspiciousDownload>, LocatorError> {
        Ok(Found {
            rva: self.rva(LINK_SUSPICIOUS_DOWNLOAD)?,
            target: LinkSuspiciousDownload,
        })
    }

    pub fn jump_rejection(&self) -> Result<Found<JumpRejection>, LocatorError> {
        Ok(Found {
            rva: self.rva(JUMP_REJECTION)?,
            target: JumpRejection,
        })
    }

    pub fn modifier_update(&self) -> Result<Found<ModifierUpdate>, LocatorError> {
        Ok(Found {
            rva: self.rva(MODIFIER_UPDATE)?,
            target: ModifierUpdate,
        })
    }

    /// The record's drop glue, from the message menu's append helper at `push_rva`: its tail
    /// must match [`MENU_ITEM_DROP_TAIL`], whose last instruction calls it.
    pub fn menu_item_drop(&self, push_rva: u32) -> Result<Found<MenuItemDrop>, LocatorError> {
        let (offset, pattern) = MENU_ITEM_DROP_TAIL;
        let at = push_rva.checked_add(offset);
        let tail = at.and_then(|at| {
            let i = at.checked_sub(self.text_rva)? as usize;
            self.text.get(i..i.checked_add(pattern.len())?)
        });
        // The record size is the pattern's `mov ecx, imm32`: the build's own.
        let size =
            crate::ui::context_menu::for_build(Some(self.build)).map_or(0x1f8, |l| l.item_size);
        let size = (size as u32).to_le_bytes();
        let matches = tail.is_some_and(|t| {
            t.iter()
                .zip(pattern)
                .enumerate()
                .all(|(i, (b, p))| match i {
                    1..=4 => *b == size[i - 1],
                    _ => p.is_none_or(|p| p == *b),
                })
        });
        let call = at.map_or(0, |at| at + pattern.len() as u32 - 5);
        let rva = matches
            .then(|| self.call_target(call))
            .flatten()
            .ok_or(LocatorError::NotACall(MENU_ITEM_DROP, call))?;
        if rva >= self.image_len {
            return Err(LocatorError::OutOfImage(MENU_ITEM_DROP, rva));
        }
        Ok(Found {
            rva,
            target: MenuItemDrop,
        })
    }

    /// `rva` is `reaction_add`'s.
    pub fn emoji_command(&self) -> Result<Found<EmojiCommand>, LocatorError> {
        Ok(Found {
            rva: self.rva(REACTION_ADD)?,
            target: EmojiCommand {
                command_step_rva: self.rva(REACTION_COMMAND_STEP)?,
                // Optional: a build without the entry, or whose entry misses, has one copy.
                twin_step_rva: self.rva(REACTION_COMMAND_STEP_TWIN).ok(),
            },
        })
    }

    pub fn last_editable_pick(&self) -> Result<Found<LastEditablePick>, LocatorError> {
        Ok(Found {
            rva: self.rva(LAST_EDITABLE_PICK)?,
            target: LastEditablePick,
        })
    }

    pub fn rail_items_clone(&self) -> Result<Found<RailItemsClone>, LocatorError> {
        Ok(Found {
            rva: self.rva(RAIL_ITEMS_CLONE)?,
            target: RailItemsClone,
        })
    }

    pub fn dm_list_ids(&self) -> Result<Found<DmListIds>, LocatorError> {
        Ok(Found {
            rva: self.rva(DM_LIST_IDS)?,
            target: DmListIds,
        })
    }

    pub fn dm_list_sync(&self) -> Result<Found<DmListSync>, LocatorError> {
        Ok(Found {
            rva: self.rva(DM_LIST_SYNC)?,
            target: DmListSync,
        })
    }

    pub fn dm_list_row_height(&self) -> Result<Found<DmListRowHeight>, LocatorError> {
        Ok(Found {
            rva: self.rva(DM_LIST_ROW_HEIGHT)?,
            target: DmListRowHeight,
        })
    }

    pub fn dm_list_row(&self) -> Result<Found<DmListRow>, LocatorError> {
        Ok(Found {
            rva: self.rva(DM_LIST_ROW)?,
            target: DmListRow,
        })
    }

    /// Offset in a `Window` of its stack of views being drawn (#1526): pointer, then length.
    pub fn window_view_stack(&self) -> Result<usize, LocatorError> {
        Ok(self.rva(WINDOW_VIEW_STACK)? as usize)
    }

    pub fn dm_list_scroll_to(&self) -> Result<Found<DmListScrollTo>, LocatorError> {
        Ok(Found {
            rva: self.rva(DM_LIST_SCROLL_TO)?,
            target: DmListScrollTo,
        })
    }

    pub fn member_row_build(&self) -> Result<Found<MemberRowBuild>, LocatorError> {
        Ok(Found {
            rva: self.rva(MEMBER_ROW_BUILD)?,
            target: MemberRowBuild,
        })
    }

    pub fn voice_user_row(&self) -> Result<Found<VoiceUserRow>, LocatorError> {
        Ok(Found {
            rva: self.rva(VOICE_USER_ROW)?,
            target: VoiceUserRow,
        })
    }

    /// The user panel render and the wrapper its last call reaches: the render marks its return
    /// slot, the wrapper pins the call time onto the finished stack. The render is named alone
    /// only when it returns the stack itself; any other miss takes both (`table::views`).
    pub fn user_panel(&self) -> Result<Found<UserPanel>, LocatorError> {
        Ok(Found {
            rva: self.rva(USER_PANEL_RENDER)?,
            target: UserPanel {
                wrap_rva: self.rva(USER_PANEL_WRAP).ok(),
            },
        })
    }

    /// The render function of one view; each is located on its own.
    pub fn view_render(&self, view: View) -> Result<Found<ViewRender>, LocatorError> {
        Ok(Found {
            rva: self.rva(view.signature())?,
            target: ViewRender { view },
        })
    }

    /// All three element functions, or none: a half of them cannot leave a valid element.
    pub fn element_builders(&self) -> Result<Found<ElementBuilders>, LocatorError> {
        let rva = self.rva(ELEMENT_DIV)?;
        // The `Div` is made in PhoeCord's own room and its children pushed at PhoeCord's offset.
        #[cfg(feature = "dll")]
        crate::div_layout::confirm(self.structural, self.build, |at| {
            crate::hooks::element::div_moved(&at.div)
        })
        .map_err(|e| LocatorError::Layout(ELEMENT_DIV, e))?;
        Ok(Found {
            rva,
            target: ElementBuilders {
                push_child_rva: self.rva(ELEMENT_PUSH_CHILD)?,
                into_any_rva: self.rva(ELEMENT_INTO_ANY)?,
            },
        })
    }

    /// The settings sidebar's functions and vtable, or none: a section built with some of them
    /// would hand the client half-made rows.
    ///
    /// The list is caught at its function's entry; on a build that inlines that function (2.0.x)
    /// at the render's call of the list's method, found structurally
    /// ([`crate::structural::layouts`]'s `sidebar_list_call`).
    pub fn settings_sidebar(&self) -> Result<Found<SettingsSidebar>, LocatorError> {
        let layouts = crate::structural::layouts();
        let inlined = layouts
            .and_then(|l| l.sidebar_captures.as_ref().ok())
            .map_or_else(SidebarInlined::default, |c| SidebarInlined {
                context: c.inlined,
                push: c.push_grows,
            });
        self.settings_sidebar_with(layouts.map(|l| l.sidebar_list_call.clone()), inlined)
    }

    /// [`Scan::settings_sidebar`] with the structural list call (an RVA, or why it missed) given,
    /// and what the render was read to do itself.
    fn settings_sidebar_with(
        &self,
        list_call: Option<Result<usize, String>>,
        inlined: SidebarInlined,
    ) -> Result<Found<SettingsSidebar>, LocatorError> {
        let clone_context_rva = match self.rva(SIDEBAR_CLONE_CONTEXT) {
            Ok(rva) => Some(rva),
            Err(_) if inlined.context => None,
            Err(missed) => return Err(missed),
        };
        let (rva, list) = match self.rva(SIDEBAR_LIST) {
            Ok(rva) => (rva, SidebarList::Function),
            Err(missed) => match list_call {
                Some(Ok(call)) => {
                    let call = u32::try_from(call)
                        .map_err(|_| LocatorError::OutOfImage(SIDEBAR_LIST, u32::MAX))?;
                    if self.calls_through_slot(call) {
                        (call, SidebarList::Call)
                    } else if self.calls_register(call) {
                        (call, SidebarList::Register)
                    } else {
                        return Err(LocatorError::NotACall(SIDEBAR_LIST, call));
                    }
                }
                _ => return Err(missed),
            },
        };
        Ok(Found {
            rva,
            target: SettingsSidebar {
                row_rva: self.rva(SIDEBAR_ROW)?,
                row_vtable_rva: self.rva(SIDEBAR_ROW_VTABLE)?,
                push_rva: self.rva(SIDEBAR_PUSH)?,
                push_grows: inlined.push,
                clone_context_rva,
                clone_weak_rva: self.rva(SIDEBAR_CLONE_WEAK)?,
                list,
            },
        })
    }

    /// Whether a `call qword ptr [rip + disp32]` is at `rva`, inside `.text`.
    /// Whether a `call r64` (`FF D0+r`, or `41 FF D0+r` for `r8`..`r15`) is at `rva`.
    fn calls_register(&self, rva: u32) -> bool {
        // arm64 (macOS, P.89): `blr xN`.
        if cfg!(target_arch = "aarch64") {
            return rva
                .checked_sub(self.text_rva)
                .map(|at| at as usize)
                .and_then(|at| self.text.get(at..at.checked_add(4)?))
                .is_some_and(|code| {
                    let word = u32::from_le_bytes([code[0], code[1], code[2], code[3]]);
                    word & 0xFFFF_FC1F == 0xD63F_0000
                });
        }
        rva.checked_sub(self.text_rva)
            .map(|at| at as usize)
            .and_then(|at| self.text.get(at..at.checked_add(3)?))
            .is_some_and(|code| match code {
                [0xFF, modrm, _] | [0x41, 0xFF, modrm] => modrm & 0xF8 == 0xD0,
                _ => false,
            })
    }

    fn calls_through_slot(&self, rva: u32) -> bool {
        rva.checked_sub(self.text_rva)
            .map(|at| at as usize)
            .and_then(|at| self.text.get(at..at.checked_add(6)?))
            .is_some_and(|code| code[..2] == CALL_RIP_SLOT)
    }

    /// The pane's header and the page title function, both or none.
    pub fn settings_title(&self) -> Result<Found<SettingsTitle>, LocatorError> {
        Ok(Found {
            rva: self.rva(SETTINGS_HEADER)?,
            target: SettingsTitle {
                title_rva: self.rva(SETTINGS_TITLE)?,
            },
        })
    }

    /// The text element, apart from [`Scan::element_builders`]: without it a surface can still
    /// wrap an element, only not write in it.
    pub fn element_text(&self) -> Result<Found<ElementText>, LocatorError> {
        Ok(Found {
            rva: self.rva(ELEMENT_TEXT)?,
            target: ElementText,
        })
    }

    /// The image element's functions, or none (2.4.12). The constructor writes a
    /// `StyleRefinement` PhoeCord then sizes, so its call of the default must be the very
    /// function [`Scan::element_layout`] takes: else the build is not the one read.
    pub fn element_image(&self) -> Result<Found<ElementImage>, LocatorError> {
        let (rva, structural) = self.located(ELEMENT_IMAGE)?;
        let layout = self.element_layout()?.rva;
        // The structural locator takes only a constructor whose one call is the style default
        // (`phoecord_sigs::table::elements::image_news`), whatever its encoding: on Linux it is
        // `call [rip + slot]` through the GOT. A table match is checked at its known place.
        if !structural {
            let call = rva + IMAGE_STYLE_CALL;
            match self.call_target(call) {
                None => return Err(LocatorError::NotACall(ELEMENT_IMAGE, call)),
                Some(to) if to != layout => {
                    return Err(LocatorError::Disagrees(ELEMENT_IMAGE, to));
                }
                Some(_) => {}
            }
        }
        Ok(Found {
            rva,
            target: ElementImage {
                source_rva: self.rva(ELEMENT_IMAGE_SOURCE)?,
                into_any_rva: self.rva(ELEMENT_IMAGE_INTO_ANY)?,
            },
        })
    }

    /// The style functions with the allocator, or none: a boxed style from the wrong allocator,
    /// or without its default, would corrupt the client's element.
    pub fn element_styling(&self) -> Result<Found<ElementStyling>, LocatorError> {
        self.style_confirmed()?;
        Ok(Found {
            rva: self.rva(ELEMENT_STYLE)?,
            target: ElementStyling {
                interactivity_rva: self.rva(ELEMENT_GROUP)?,
                default_style_rva: self.rva(ELEMENT_STYLE_DEFAULT)?,
                alloc_rva: self.allocator()?.rva,
            },
        })
    }

    /// The style layout `crate::hooks::style` writes. It must be the very function
    /// [`Scan::element_styling`] takes for the default, or the build is not the one read, and the
    /// style decoded from a new build's code must be laid out as PhoeCord writes it.
    pub fn element_layout(&self) -> Result<Found<ElementLayout>, LocatorError> {
        let rva = self.rva(ELEMENT_LAYOUT)?;
        if rva != self.rva(ELEMENT_STYLE_DEFAULT)? {
            return Err(LocatorError::Disagrees(ELEMENT_LAYOUT, rva));
        }
        self.style_confirmed()?;
        Ok(Found {
            rva,
            target: ElementLayout,
        })
    }

    /// The structural locator finds the style's default wherever its fields sit: whether this
    /// build has them where PhoeCord writes them.
    fn style_confirmed(&self) -> Result<(), LocatorError> {
        #[cfg(feature = "dll")]
        crate::div_layout::confirm(self.structural, self.build, |at| {
            crate::hooks::style::moved(&at.style)
        })
        .map_err(|e| LocatorError::Layout(ELEMENT_LAYOUT, e))?;
        Ok(())
    }

    /// Both offsets with the two functions, or none: a listener without an id is never called,
    /// and its list must come from the client's allocator. Where the structural locators ran, both
    /// offsets must be known for this build (`crate::div_layout`).
    pub fn element_clicks(&self) -> Result<Found<ElementClicks>, LocatorError> {
        if let Some(s) = self.structural {
            let layouts = &s.targets.layouts;
            let ids = s.targets.element_ids.as_ref().ok();
            crate::div_layout::click_listeners(layouts, self.build)
                .map_err(|e| LocatorError::Layout(ELEMENT_CLICK, e))?;
            crate::div_layout::element_id(layouts, ids.map(|i| i.layout.element_id), self.build)
                .map_err(|e| LocatorError::Layout(ELEMENT_ID, e))?;
        }
        Ok(Found {
            rva: self.rva(ELEMENT_CLICK)?,
            target: ElementClicks {
                id_read_rva: self.rva(ELEMENT_ID)?,
                interactivity_rva: self.rva(ELEMENT_GROUP)?,
                alloc_rva: self.allocator()?.rva,
            },
        })
    }

    /// Asking the client for one more frame: both functions and the window's list offset, or
    /// none. The offset is read from `frame_schedule`'s own code, never assumed.
    pub fn frame_requests(&self) -> Result<Found<FrameRequests>, LocatorError> {
        let (rva, structural) = self.located(FRAME_SCHEDULE)?;
        // A structural match brings the offset its locator decoded: on Linux the window comes in
        // `rdi`, so the Windows `mov r14, [rsi + disp32]` the table route looks for is not there.
        let decoded = self
            .structural
            .filter(|_| structural)
            .and_then(|s| s.targets.frames.as_ref().ok())
            .map(|f| f.callbacks)
            .filter(|c| (0x1000..0x10_0000).contains(c));
        let callbacks = decoded
            .or_else(|| self.callbacks_offset(rva))
            .ok_or(LocatorError::NoOffset(FRAME_SCHEDULE, rva))?;
        Ok(Found {
            rva,
            target: FrameRequests {
                notify_rva: self.rva(APP_NOTIFY)?,
                callbacks,
            },
        })
    }

    /// The `disp32` of the one `mov r14, [rsi + disp32]` in the first bytes of the function at
    /// `rva`, when it is a plausible `Window` field (`0x1000..0x100000`).
    fn callbacks_offset(&self, rva: u32) -> Option<usize> {
        let at = rva.checked_sub(self.text_rva)? as usize;
        let head = self.text.get(at..)?;
        let head = &head[..head.len().min(CALLBACKS_REACH + 7)];
        let mut hits = head
            .windows(7)
            .filter(|w| w[..3] == CALLBACKS_LOAD)
            .map(|w| u32::from_le_bytes([w[3], w[4], w[5], w[6]]) as usize);
        let disp = hits.next()?;
        (hits.next().is_none() && (0x1000..0x10_0000).contains(&disp)).then_some(disp)
    }

    /// Where `send`'s request keeps its fields and how `poll` answers: decoded from their code
    /// by the structural locator; else, when `send` came from the signature table, the layout of
    /// the build that table was written for.
    pub fn http_layout(&self) -> Result<crate::structural::HttpLayout, String> {
        match self.structural.map(|s| s.http_layout()) {
            Some(Ok(layout)) => Ok(layout),
            found => {
                let structural = match found {
                    Some(Err(why)) => why,
                    _ => "no structural locators".into(),
                };
                let is_aob_build = self.build.split('+').next() == Some(AOB_TABLE_BUILD);
                match self.sigs.iter().find(|s| s.name == HTTP_SEND) {
                    Some(sig) if is_aob_build && sig.resolve(self.text, self.text_rva).is_ok() => {
                        Ok(crate::structural::HttpLayout::AOB_TABLE)
                    }
                    _ => Err(format!("http layout: {structural}")),
                }
            }
        }
    }

    /// The client's profile popout opener and what a press listener needs (P.69), all or none.
    pub fn profile_press(&self) -> Result<ProfilePress, LocatorError> {
        let mouse = self.press_offsets()?;
        Ok(ProfilePress {
            open: self.rva(PROFILE_POPOUT_OPEN)?,
            workspace_type: self.rva(PROFILE_POPOUT_WORKSPACE_TYPE)?,
            hitbox_is_hovered: mouse.hitbox_is_hovered,
            mouse_down_listeners: mouse.mouse_down_listeners,
            propagate_event: mouse.propagate_event,
        })
    }

    /// What a mouse-down listener on a `Div` PhoeCord built needs: `Hitbox::is_hovered`, the
    /// `Interactivity` offset of the mouse-down listeners, and `App::propagate_event`. Separate
    /// from [`Scan::profile_press`]: the account panel's opener is not needed for a press.
    pub fn press_offsets(&self) -> Result<PressOffsets, LocatorError> {
        Ok(PressOffsets {
            hitbox_is_hovered: self.rva(PRESS_HITBOX_IS_HOVERED)?,
            mouse_down_listeners: self.rva(PRESS_MOUSE_DOWN_LISTENERS)?,
            propagate_event: self.rva(PRESS_PROPAGATE_EVENT)?,
        })
    }

    /// The builder of a dismiss stack entry, and the registrar.
    pub fn dismiss_stack(&self) -> Result<(u32, u32), LocatorError> {
        Ok((self.rva(DISMISS_BUILD)?, self.rva(DISMISS_REGISTER)?))
    }

    /// All of the text field, or none: a state that cannot be read, or text that cannot be
    /// freed, is no field.
    pub fn element_input(&self) -> Result<Found<ElementInput>, LocatorError> {
        Ok(Found {
            rva: self.rva(ELEMENT_INPUT_NEW)?,
            target: ElementInput {
                read_rva: self.rva(ELEMENT_INPUT_READ)?,
                value_rva: self.rva(ELEMENT_INPUT_VALUE)?,
                bar_rva: self.rva(ELEMENT_INPUT_BAR)?,
                into_any_rva: self.rva(ELEMENT_INPUT_INTO_ANY)?,
                dealloc_rva: self.allocator()?.target.dealloc_rva,
            },
        })
    }

    /// One instruction that uses the 200 % volume ceiling. The signature may start before it.
    pub fn volume_load(&self, site: VolumeSite) -> Result<Found<VolumeLoad>, LocatorError> {
        let name = site.signature();
        let (found, structural) = self.located(name)?;
        if structural {
            // The structural locator names the instruction itself (`phoecord_sigs::table::volume`).
            return Ok(Found {
                rva: found,
                target: VolumeLoad { site },
            });
        }
        let mut rva = found.saturating_add(site.offset(self.build));
        if let Some(inside) = site.in_callee(self.build) {
            rva = self
                .call_target(rva)
                .ok_or(LocatorError::NotACall(name, rva))?
                .saturating_add(inside);
        }
        if rva >= self.image_len {
            return Err(LocatorError::OutOfImage(name, rva));
        }
        Ok(Found {
            rva,
            target: VolumeLoad { site },
        })
    }

    /// The load of the avatar crop slider's maximum ([`AvatarCropZoom`]).
    pub fn avatar_crop_zoom(&self) -> Result<Found<AvatarCropZoom>, LocatorError> {
        let rva = match self.located(AVATAR_CROP_ZOOM)? {
            // The structural locator names the load itself (`phoecord_sigs::table::volume`).
            (rva, true) => rva,
            (rva, false) => rva.saturating_add(AVATAR_CROP_ZOOM_OFFSET),
        };
        if rva >= self.image_len {
            return Err(LocatorError::OutOfImage(AVATAR_CROP_ZOOM, rva));
        }
        Ok(Found {
            rva,
            target: AvatarCropZoom,
        })
    }

    /// One picture URL function; each is located on its own.
    pub fn picture_url(
        &self,
        builds: PictureUrl,
    ) -> Result<Found<PictureUrlBuilder>, LocatorError> {
        Ok(Found {
            rva: self.rva(builds.signature())?,
            target: PictureUrlBuilder { builds },
        })
    }

    pub fn gateway_send(&self) -> Result<Found<GatewaySend>, LocatorError> {
        Ok(Found {
            rva: self.rva(GATEWAY_SEND)?,
            target: GatewaySend,
        })
    }

    pub fn gateway_send_text(&self) -> Result<Found<GatewaySendText>, LocatorError> {
        Ok(Found {
            rva: self.rva(GATEWAY_SEND_TEXT)?,
            target: GatewaySendText,
        })
    }

    pub fn gateway_frame(&self) -> Result<Found<GatewayFrame>, LocatorError> {
        Ok(Found {
            rva: self.rva(GATEWAY_FRAME)?,
            target: GatewayFrame,
        })
    }

    pub fn client_state(&self) -> Result<Found<ClientState>, LocatorError> {
        // A signature table knows only the address: its builds return through a slot.
        let target = self
            .structural
            .and_then(|s| s.targets.client_state.as_ref().ok())
            .map_or(
                ClientState {
                    state_arg: 1,
                    guild_versions: GUILD_VERSIONS,
                },
                |c| ClientState {
                    state_arg: c.state_arg,
                    guild_versions: c.guild_versions,
                },
            );
        Ok(Found {
            rva: self.rva(CLIENT_STATE)?,
            target,
        })
    }
}

/// Every locator of the in-process transport, each resolved on its own.
#[derive(Debug)]
pub struct HookPlan {
    pub send: Result<Found<HttpSend>, LocatorError>,
    pub poll: Result<Found<HttpPoll>, LocatorError>,
    pub bytes_static: Result<Found<BytesStatic>, LocatorError>,
    pub allocator: Result<Found<Allocator>, LocatorError>,
    pub registry: Result<Found<GatewayRegistry>, LocatorError>,
    pub gateway_send: Result<Found<GatewaySend>, LocatorError>,
    /// The `send_text` hook (2.2.4); the encoder detour stands in for it when it is missing.
    pub send_text: Result<Found<GatewaySendText>, LocatorError>,
    pub inflate: Result<Found<GatewayInflate>, LocatorError>,
    /// Not needed for the transport to run: without it queued payloads are dropped.
    pub frame: Result<Found<GatewayFrame>, LocatorError>,
    /// Where the request's fields are and how answers come back (2.4.22).
    pub layout: Result<crate::structural::HttpLayout, String>,
}

impl HookPlan {
    pub fn locate(scan: &Scan<'_>) -> HookPlan {
        HookPlan {
            send: scan.http_send(),
            poll: scan.http_poll(),
            bytes_static: scan.bytes_static(),
            allocator: scan.allocator(),
            registry: scan.gateway_registry(),
            gateway_send: scan.gateway_send(),
            send_text: scan.gateway_send_text(),
            inflate: scan.gateway_inflate(),
            frame: scan.gateway_frame(),
            layout: scan.http_layout(),
        }
    }

    /// A plan with every locator missing: no hook is on.
    pub fn none() -> HookPlan {
        HookPlan::locate(&Scan {
            sigs: &[],
            text: &[],
            text_rva: 0,
            image_len: 0,
            structural: None,
            build: "",
        })
    }

    /// The request hook: `send` and a layout to read its request with.
    pub fn requests(&self) -> bool {
        self.send.is_ok() && self.layout.is_ok()
    }

    /// The response hook: the future's vtable and an answer layout the hook can read (the whole
    /// body in a `Vec`). A streamed answer (0.1.0.2498) is not read in-process: its body is a
    /// stream consumed after `poll`, so the responses go through the proxy.
    pub fn responses(&self) -> bool {
        self.poll.is_ok() && self.response_layout().is_ok()
    }

    /// Why answers cannot be read in-process, if they cannot.
    pub fn response_layout(&self) -> Result<(), String> {
        use crate::structural::Response;
        match self.layout.as_ref().map(|l| l.response) {
            Ok(Response::Buffered) => Ok(()),
            Ok(Response::Streamed { .. }) => {
                Err("answers are streamed in this build; not read in-process".into())
            }
            Ok(Response::Unknown) => Err("the answer layout of this build is not known".into()),
            Err(why) => Err(why.clone()),
        }
    }

    /// A changed response body is a `Vec<u8>` the client frees: it needs the host's allocator.
    pub fn can_replace_body(&self) -> bool {
        self.allocator.is_ok()
    }

    /// A changed request body is a `Bytes` with the static vtable over memory PhoeCord keeps: it
    /// needs that vtable, not the allocator.
    pub fn can_replace_request_body(&self) -> bool {
        self.bytes_static.is_ok()
    }

    /// The incoming Gateway hook: the frame inflater (2.2.3), not the registry.
    pub fn gateway(&self) -> bool {
        self.inflate.is_ok()
    }

    /// The outgoing Gateway hook: `send_text`, or the encoder when it is missing (2.2.4).
    pub fn outgoing(&self) -> bool {
        self.send_text.is_ok() || self.gateway_send.is_ok()
    }

    /// One line per locator that failed, for the log.
    pub fn failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut note = |e: Option<&LocatorError>, off: &str| {
            if let Some(e) = e {
                out.push(format!("{e}; {off} stays off"));
            }
        };
        note(self.send.as_ref().err(), "REST request hook");
        note(self.poll.as_ref().err(), "REST response hook");
        note(self.bytes_static.as_ref().err(), "request body replacement");
        note(self.allocator.as_ref().err(), "response body replacement");
        note(self.inflate.as_ref().err(), "Gateway hook");
        note(
            self.gateway_send.as_ref().err(),
            "the encoder fallback of the Gateway send hook",
        );
        note(
            self.send_text.as_ref().err(),
            "dropping outgoing frames and IDENTIFY / resume / heartbeat in on_send",
        );
        note(self.frame.as_ref().err(), "delivery of queued payloads");
        if let Err(why) = &self.layout {
            out.push(format!("{why}; REST request and response hooks stay off"));
        } else if let (Ok(_), Err(why)) = (&self.poll, self.response_layout()) {
            out.push(format!("http_poll: {why}; REST response hook stays off"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aob::Pattern;

    fn sig(name: &str, aob: &str) -> Signature {
        Signature {
            name: name.into(),
            pattern: Pattern::parse(aob).unwrap(),
            rip: None,
        }
    }

    /// Follow-up of PR #295 (ruling 2026-12-05): the hardcoded `AOB_TABLE` layout is only the
    /// real layout on 0.1.0.2208; a `http_send` that resolves on some other build's table (a
    /// hot-fix, or just a coincidence) must not borrow it.
    #[test]
    fn the_aob_fallback_only_fires_on_the_build_it_was_written_for() {
        let text = [0x90u8, 0x90];
        let sigs = [sig(HTTP_SEND, "90 90")];
        let scan = |build: &'static str| Scan {
            sigs: &sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build,
        };
        assert_eq!(
            scan("0.1.0.2208").http_layout(),
            Ok(crate::structural::HttpLayout::AOB_TABLE)
        );
        assert_eq!(
            scan("0.1.0.2208+deadbeef00").http_layout(),
            Ok(crate::structural::HttpLayout::AOB_TABLE),
            "a hash suffix on the matched key must not block the build it still names"
        );
        assert!(scan("0.1.0.2498").http_layout().is_err());
        assert!(scan("").http_layout().is_err());
    }

    #[test]
    fn the_message_menu_needs_all_three_places() {
        let mut text = vec![0xCCu8; 0x100];
        text[0x10..0x14].copy_from_slice(&[0x55, 0x41, 0x56, 0x56]);
        text[0x40..0x44].copy_from_slice(&[0x48, 0x8B, 0x85, 0x01]);
        text[0x80..0x85].copy_from_slice(&[0xE8, 0x11, 0x22, 0x33, 0x44]);
        let all = [
            sig(MENU_PUSH, "55 41 56 56"),
            sig(MENU_AFTER_ANCHOR, "48 8B 85 01"),
            sig(MENU_BUILD_CALL, "E8 11 22 33 44"),
        ];
        let scan = |sigs: &[Signature]| {
            Scan {
                sigs,
                text: &text,
                text_rva: 0x1000,
                image_len: 0x10000,
                structural: None,
                build: "",
            }
            .message_menu()
        };
        assert_eq!(
            scan(&all),
            Ok(Found {
                rva: 0x1010,
                target: MessageMenu {
                    after_anchor_rva: Some(0x1040),
                    build_call_rva: 0x1080,
                },
            })
        );
        assert_eq!(scan(&all[..2]), Err(LocatorError::Missing(MENU_BUILD_CALL)));
    }
}

#[cfg(test)]
mod element_tests {
    use super::*;
    use crate::signatures::SignatureSet;

    fn version(file: &str) -> crate::version::ClientVersion {
        crate::version::ClientVersion {
            file_version: Some(file.into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        }
    }

    #[test]
    fn the_element_builders_come_all_three_or_not_at_all() {
        // Made-up code: two one-byte-tagged places and a `call` whose target is at +0x40.
        let mut text = vec![0xCCu8; 0x100];
        text[0x10..0x12].copy_from_slice(&[0xAA, 0x01]);
        text[0x20..0x22].copy_from_slice(&[0xAA, 0x02]);
        text[0x30..0x37].copy_from_slice(&[0xE8, 0x0B, 0, 0, 0, 0xAA, 0x03]);
        let table = "[build.\"1\"]\n\
            element_div = { aob = \"AA 01\" }\n\
            element_push_child = { aob = \"AA 02\" }\n\
            element_into_any = { aob = \"E8 ?? ?? ?? ?? AA 03\", rip = 1 }\n";
        let set = SignatureSet::parse(table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        let find = |sigs| {
            Scan {
                sigs,
                text: &text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .element_builders()
        };
        assert_eq!(
            find(sigs),
            Ok(Found {
                rva: 0x1010,
                target: ElementBuilders {
                    push_child_rva: 0x1020,
                    into_any_rva: 0x1040,
                },
            })
        );
        let without_the_last: Vec<_> = sigs
            .iter()
            .filter(|s| s.name != ELEMENT_INTO_ANY)
            .cloned()
            .collect();
        assert_eq!(
            find(&without_the_last),
            Err(LocatorError::Missing(ELEMENT_INTO_ANY))
        );
    }

    #[test]
    fn the_menu_records_drop_glue_comes_from_the_helpers_cleanup() {
        let (offset, pattern) = MENU_ITEM_DROP_TAIL;
        let mut text = vec![0xCCu8; 0x200];
        let at = 0x20 + offset as usize;
        for (i, b) in pattern.iter().enumerate() {
            text[at + i] = b.unwrap_or(0);
        }
        // The call's target: 0x80 bytes past its end.
        let call = at + pattern.len() - 5;
        text[call + 1..call + 5].copy_from_slice(&0x80i32.to_le_bytes());
        let scan = |text: &[u8]| {
            Scan {
                sigs: &[],
                text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .menu_item_drop(0x1020)
        };
        assert_eq!(
            scan(&text),
            Ok(Found {
                rva: 0x1000 + call as u32 + 5 + 0x80,
                target: MenuItemDrop,
            })
        );
        // Another tail (a changed helper) turns the part off.
        text[at] = 0x90;
        assert_eq!(
            scan(&text),
            Err(LocatorError::NotACall(MENU_ITEM_DROP, 0x1000 + call as u32))
        );
        // A helper too close to the end of `.text`.
        assert!(scan(&text[..0x40]).is_err());
    }

    #[test]
    fn the_blocks_locators_come_whole_or_not_at_all() {
        let mut text = vec![0xCCu8; 0x100];
        for (at, tag) in [(0x10, 0x21), (0x20, 0x22), (0x40, 0x24), (0x50, 0x25)] {
            text[at..at + 2].copy_from_slice(&[0xAA, tag]);
        }
        // A `call` to +0x80, which `element_style_default` and `element_group` follow.
        text[0x30..0x37].copy_from_slice(&[0xE8, 0x4B, 0, 0, 0, 0xAA, 0x23]);
        text[0x80..0x82].copy_from_slice(&[0xAA, 0x26]);
        let table = "[build.\"1\"]
            element_click = { aob = \"AA 21\" }
            element_id = { aob = \"AA 22\" }
            element_group = { aob = \"E8 ?? ?? ?? ?? AA 23\", rip = 1 }
            element_style_default = { aob = \"E8 ?? ?? ?? ?? AA 23\", rip = 1 }
            element_layout = { aob = \"AA 26\" }
            rust_alloc = { aob = \"AA 24\" }
            rust_dealloc = { aob = \"AA 25\" }
";
        let set = SignatureSet::parse(table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        let scan = |sigs| Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(
            scan(sigs).element_clicks(),
            Ok(Found {
                rva: 0x1010,
                target: ElementClicks {
                    id_read_rva: 0x1020,
                    interactivity_rva: 0x1080,
                    alloc_rva: 0x1040,
                },
            })
        );
        assert_eq!(
            scan(sigs).element_layout(),
            Ok(Found {
                rva: 0x1080,
                target: ElementLayout,
            })
        );
        for name in [ELEMENT_CLICK, ELEMENT_ID, ELEMENT_GROUP, RUST_ALLOC] {
            let rest: Vec<_> = sigs.iter().filter(|s| s.name != name).cloned().collect();
            assert!(
                Scan {
                    sigs: &rest,
                    text: &text,
                    text_rva: 0x1000,
                    image_len: 0x2000,
                    structural: None,
                    build: "",
                }
                .element_clicks()
                .is_err(),
                "{name}"
            );
        }
        // A layout that resolves somewhere else is not the client's default.
        let mut moved = sigs.to_vec();
        let other = SignatureSet::parse(
            "[build.\"1\"]
element_layout = { aob = \"AA 21\" }",
        )
        .unwrap();
        let (_, other) = other.select(&version("1")).unwrap();
        moved.retain(|s| s.name != ELEMENT_LAYOUT);
        moved.extend_from_slice(other);
        assert_eq!(
            scan(&moved).element_layout(),
            Err(LocatorError::Disagrees(ELEMENT_LAYOUT, 0x1010))
        );
        // The real table has all three.
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        for name in [ELEMENT_LAYOUT, ELEMENT_CLICK, ELEMENT_ID] {
            assert!(sigs.iter().any(|s| s.name == name), "{name}");
        }
    }

    /// The structural locators find the functions of a new build wherever their fields sit; what
    /// PhoeCord writes into what they make goes by the decoded layout.
    #[cfg(feature = "dll")]
    #[test]
    fn a_new_builds_element_functions_are_used_only_with_the_known_layout() {
        use crate::div_layout::tests::{NEW, layouts, stable};
        use phoecord_sigs::table::elements::ElementWrites;
        type Element = Result<ElementWrites, String>;
        let with = |element: Element, build: &'static str| {
            let mut targets = crate::structural::tests::targets(0x100);
            targets.layouts = layouts(element);
            targets.allocator = Ok(phoecord_sigs::targets::Allocator {
                alloc: 0x110,
                dealloc: 0x120,
            });
            for name in [
                ELEMENT_DIV,
                ELEMENT_PUSH_CHILD,
                ELEMENT_INTO_ANY,
                ELEMENT_STYLE,
                ELEMENT_GROUP,
                ELEMENT_STYLE_DEFAULT,
                ELEMENT_LAYOUT,
                ELEMENT_CLICK,
                ELEMENT_ID,
            ] {
                targets.table.push((name.to_owned(), Ok(0x200)));
            }
            let structural = crate::structural::Structural { targets };
            let scan = Scan {
                sigs: &[],
                text: &[],
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: Some(&structural),
                build,
            };
            // (the Div, the style, the clicks)
            [
                scan.element_builders().map(|_| ()),
                scan.element_layout()
                    .and(scan.element_styling().map(|_| ())),
                scan.element_clicks().map(|_| ()),
            ]
            .map(|found| match found {
                Ok(()) => true,
                Err(LocatorError::Layout(..)) => false,
                Err(e) => panic!("{e}"),
            })
        };
        let changed = |change: &dyn Fn(&mut ElementWrites)| {
            let mut element = stable();
            change(&mut element);
            with(Ok(element), NEW)
        };
        assert_eq!(changed(&|_| ()), [true, true, true]);
        // A Div with one more pair of words does not fit the room it is made in.
        assert_eq!(changed(&|e| e.div.size = 0x98), [false, true, true]);
        assert_eq!(changed(&|e| e.div.children = 0x48), [false, true, true]);
        assert_eq!(changed(&|e| e.style.bytes = 0x288), [true, false, true]);
        assert_eq!(changed(&|e| e.style.size[0] += 8), [true, false, true]);
        assert_eq!(changed(&|e| e.style.max_size[1] += 8), [true, false, true]);
        assert_eq!(changed(&|e| e.style.position -= 1), [true, false, true]);
        // An offset that moved is followed (`div_layout`); one not decoded turns the clicks off.
        let listeners = |at: Result<usize, String>| changed(&|e| e.click_listeners = at.clone());
        assert_eq!(listeners(Ok(0x300)), [true, true, true]);
        let id = changed(&|e| e.element_id = Err("missed".into()));
        assert_eq!(id, [true, true, false]);
        // Nothing decoded: off on a new build, as before on one that was read.
        assert_eq!(with(Err("missed".into()), NEW), [false; 3]);
        for build in ["0.1.0.2498", "2.0.101652", "2.0.101989", "2.0.102113"] {
            assert_eq!(with(Err("missed".into()), build), [true; 3], "{build}");
        }
        // Between those the id moved; the Div and its style did not.
        let between = with(Err("missed".into()), "2.0.101722");
        assert_eq!(between, [true, true, false]);
    }

    #[test]
    fn the_image_locators_come_whole_and_with_the_known_style() {
        let mut text = vec![0xCCu8; 0x200];
        // The constructor at +0x100, its call of the default at IMAGE_STYLE_CALL to +0x80.
        text[0x100..0x102].copy_from_slice(&[0xAA, 0x31]);
        let call = 0x100 + IMAGE_STYLE_CALL as usize;
        let rel = (0x80i32 - (call as i32 + 5)).to_le_bytes();
        text[call] = 0xE8;
        text[call + 1..call + 5].copy_from_slice(&rel);
        text[0x80..0x82].copy_from_slice(&[0xAA, 0x26]);
        // A `call` of the source at +0x40 to +0x60, then the element's into_any at +0x70.
        text[0x40..0x47].copy_from_slice(&[0xE8, 0x1B, 0, 0, 0, 0xAA, 0x32]);
        text[0x70..0x72].copy_from_slice(&[0xAA, 0x33]);
        let table = |layout: &str, skip: &str| {
            let mut t = "[build.\"1\"]\n".to_owned();
            for (name, aob) in [
                (ELEMENT_IMAGE, "aob = \"AA 31\""),
                (
                    ELEMENT_IMAGE_SOURCE,
                    "aob = \"E8 ?? ?? ?? ?? AA 32\", rip = 1",
                ),
                (ELEMENT_IMAGE_INTO_ANY, "aob = \"AA 33\""),
                (ELEMENT_STYLE_DEFAULT, "aob = \"AA 26\""),
                (ELEMENT_LAYOUT, layout),
            ] {
                if name != skip {
                    t.push_str(&format!("{name} = {{ {aob} }}\n"));
                }
            }
            SignatureSet::parse(&t).unwrap()
        };
        let image = |set: &SignatureSet| {
            let (_, sigs) = set.select(&version("1")).unwrap();
            Scan {
                sigs,
                text: &text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .element_image()
        };
        assert_eq!(
            image(&table("aob = \"AA 26\"", "")),
            Ok(Found {
                rva: 0x1100,
                target: ElementImage {
                    source_rva: 0x1060,
                    into_any_rva: 0x1070,
                },
            })
        );
        for name in [
            ELEMENT_IMAGE,
            ELEMENT_IMAGE_SOURCE,
            ELEMENT_IMAGE_INTO_ANY,
            ELEMENT_LAYOUT,
        ] {
            assert!(image(&table("aob = \"AA 26\"", name)).is_err(), "{name}");
        }
        // A constructor whose default is not the one PhoeCord knows.
        let mut moved = text.clone();
        moved[0x80..0x82].copy_from_slice(&[0xCC, 0xCC]);
        moved[0x90..0x92].copy_from_slice(&[0xAA, 0x26]);
        let set = table("aob = \"AA 26\"", "");
        let (_, sigs) = set.select(&version("1")).unwrap();
        assert_eq!(
            Scan {
                sigs,
                text: &moved,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .element_image(),
            Err(LocatorError::Disagrees(ELEMENT_IMAGE, 0x1080))
        );
        // No call where the default is called.
        let mut no_call = text.clone();
        no_call[call] = 0x90;
        assert_eq!(
            Scan {
                sigs,
                text: &no_call,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .element_image(),
            Err(LocatorError::NotACall(ELEMENT_IMAGE, 0x1000 + call as u32))
        );
        // The real table has all three.
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        for name in [ELEMENT_IMAGE, ELEMENT_IMAGE_SOURCE, ELEMENT_IMAGE_INTO_ANY] {
            assert!(sigs.iter().any(|s| s.name == name), "{name}");
        }
    }

    #[test]
    fn frame_requests_need_both_functions() {
        // `frame_schedule` at 0x1002, its `mov r14, [rsi + 0x3558]`, then `app_notify` at 0x100c.
        let text = [
            0xCCu8, 0xCC, 0xAA, 0x01, 0x4C, 0x8B, 0xB6, 0x58, 0x35, 0x00, 0x00, 0xCC, 0xAA, 0x02,
        ];
        let table = |names: &[&str]| {
            let mut t = "[build.\"1\"]
"
            .to_string();
            for (i, name) in names.iter().enumerate() {
                t.push_str(&format!(
                    "{name} = {{ aob = \"AA {:02X}\" }}
",
                    i + 1
                ));
            }
            t
        };
        let both = SignatureSet::parse(&table(&[FRAME_SCHEDULE, APP_NOTIFY])).unwrap();
        let (_, sigs) = both.select(&version("1")).unwrap();
        let scan = Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(
            scan.frame_requests(),
            Ok(Found {
                rva: 0x1002,
                target: FrameRequests {
                    notify_rva: 0x100c,
                    callbacks: 0x3558
                }
            })
        );
        let one = SignatureSet::parse(&table(&[FRAME_SCHEDULE])).unwrap();
        let (_, sigs) = one.select(&version("1")).unwrap();
        let scan = Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(
            scan.frame_requests(),
            Err(LocatorError::Missing(APP_NOTIFY))
        );
        // Without the list's load the offset is not known: nothing is guessed.
        let bare = [0xCCu8, 0xCC, 0xAA, 0x01, 0xCC, 0xCC, 0xAA, 0x02];
        let scan = Scan {
            sigs: both.select(&version("1")).unwrap().1,
            text: &bare,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(
            scan.frame_requests(),
            Err(LocatorError::NoOffset(FRAME_SCHEDULE, 0x1002))
        );
    }

    #[test]
    fn the_text_field_comes_whole_or_not_at_all() {
        let names = [
            ELEMENT_INPUT_NEW,
            ELEMENT_INPUT_READ,
            ELEMENT_INPUT_VALUE,
            ELEMENT_INPUT_BAR,
            ELEMENT_INPUT_INTO_ANY,
            RUST_ALLOC,
            RUST_DEALLOC,
        ];
        let mut text = vec![0xCCu8; 0x100];
        let mut table = "[build.\"1\"]\n".to_string();
        for (i, name) in names.iter().enumerate() {
            text[0x10 * (i + 1)..][..2].copy_from_slice(&[0xAA, i as u8]);
            table.push_str(&format!("{name} = {{ aob = \"AA {i:02X}\" }}\n"));
        }
        let set = SignatureSet::parse(&table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        fn find(sigs: &[Signature], text: &[u8]) -> Result<Found<ElementInput>, LocatorError> {
            Scan {
                sigs,
                text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .element_input()
        }
        assert_eq!(
            find(sigs, &text),
            Ok(Found {
                rva: 0x1010,
                target: ElementInput {
                    read_rva: 0x1020,
                    value_rva: 0x1030,
                    bar_rva: 0x1040,
                    into_any_rva: 0x1050,
                    dealloc_rva: 0x1070,
                },
            })
        );
        for name in names {
            let rest: Vec<_> = sigs.iter().filter(|s| s.name != name).cloned().collect();
            assert!(find(&rest, &text).is_err(), "{name}");
        }
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        for name in names {
            assert!(sigs.iter().any(|s| s.name == name), "{name}");
        }
    }

    #[test]
    fn the_text_converter_is_located_on_its_own() {
        let set = SignatureSet::parse("[build.\"1\"]\nelement_text = { aob = \"AA 07\" }").unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        let scan = Scan {
            sigs,
            text: &[0xCC, 0xAA, 0x07],
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(
            scan.element_text(),
            Ok(Found {
                rva: 0x1001,
                target: ElementText,
            })
        );
        // The other element functions do not depend on it.
        assert_eq!(
            scan.element_builders(),
            Err(LocatorError::Missing(ELEMENT_DIV))
        );
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        assert!(sigs.iter().any(|s| s.name == ELEMENT_TEXT));
    }

    #[test]
    fn the_styling_comes_whole_with_the_allocator_or_not_at_all() {
        // Made-up code: tagged places, and two `call`s whose targets are at +0x80 and +0x90.
        let mut text = vec![0xCCu8; 0x100];
        text[0x10..0x12].copy_from_slice(&[0xAA, 0x11]);
        text[0x20..0x27].copy_from_slice(&[0xE8, 0x5B, 0, 0, 0, 0xAA, 0x12]);
        text[0x30..0x37].copy_from_slice(&[0xE8, 0x5B, 0, 0, 0, 0xAA, 0x13]);
        text[0x40..0x42].copy_from_slice(&[0xAA, 0x14]);
        text[0x50..0x52].copy_from_slice(&[0xAA, 0x15]);
        let table = "[build.\"1\"]\n\
            element_style = { aob = \"AA 11\" }\n\
            element_group = { aob = \"E8 ?? ?? ?? ?? AA 12\", rip = 1 }\n\
            element_style_default = { aob = \"E8 ?? ?? ?? ?? AA 13\", rip = 1 }\n\
            rust_alloc = { aob = \"AA 14\" }\n\
            rust_dealloc = { aob = \"AA 15\" }\n";
        let set = SignatureSet::parse(table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        fn find(sigs: &[Signature], text: &[u8]) -> Result<Found<ElementStyling>, LocatorError> {
            Scan {
                sigs,
                text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .element_styling()
        }
        assert_eq!(
            find(sigs, &text),
            Ok(Found {
                rva: 0x1010,
                target: ElementStyling {
                    interactivity_rva: 0x1080,
                    default_style_rva: 0x1090,
                    alloc_rva: 0x1040,
                },
            })
        );
        for (name, without) in [
            (ELEMENT_STYLE, ELEMENT_STYLE),
            (ELEMENT_GROUP, ELEMENT_GROUP),
            (ELEMENT_STYLE_DEFAULT, ELEMENT_STYLE_DEFAULT),
            (RUST_ALLOC, RUST_ALLOC),
        ] {
            let fewer: Vec<_> = sigs.iter().filter(|s| s.name != without).cloned().collect();
            assert_eq!(find(&fewer, &text), Err(LocatorError::Missing(name)));
        }
    }

    #[test]
    fn the_built_in_phoenix_table_names_the_element_builders() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        for name in [
            ELEMENT_DIV,
            ELEMENT_PUSH_CHILD,
            ELEMENT_INTO_ANY,
            ELEMENT_STYLE,
            ELEMENT_GROUP,
            ELEMENT_STYLE_DEFAULT,
        ] {
            assert!(sigs.iter().any(|s| s.name == name), "{name}");
        }
    }
}

#[cfg(test)]
mod sidebar_tests {
    use super::*;
    use crate::signatures::SignatureSet;

    use super::{SETTINGS_HEADER as HEADER, SETTINGS_TITLE as TITLE};

    const NAMES: [&str; 6] = [
        SIDEBAR_LIST,
        SIDEBAR_ROW,
        SIDEBAR_ROW_VTABLE,
        SIDEBAR_PUSH,
        SIDEBAR_CLONE_CONTEXT,
        SIDEBAR_CLONE_WEAK,
    ];

    fn version(file: &str) -> crate::version::ClientVersion {
        crate::version::ClientVersion {
            file_version: Some(file.into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        }
    }

    #[test]
    fn the_settings_sidebar_comes_whole_or_not_at_all() {
        // Made-up code: tagged places; the vtable's operand points past the code, at 0x1800,
        // and the push is the target of a `call`, at 0x1090.
        let mut text = vec![0xCCu8; 0x100];
        text[0x10..0x12].copy_from_slice(&[0xAA, 0x21]);
        text[0x20..0x22].copy_from_slice(&[0xAA, 0x22]);
        text[0x30..0x35].copy_from_slice(&[0xE8, 0xCB, 0x07, 0, 0]);
        text[0x35..0x37].copy_from_slice(&[0xAA, 0x23]);
        text[0x40..0x45].copy_from_slice(&[0xE8, 0x4B, 0, 0, 0]);
        text[0x45..0x47].copy_from_slice(&[0xAA, 0x24]);
        text[0x50..0x52].copy_from_slice(&[0xAA, 0x25]);
        text[0x60..0x62].copy_from_slice(&[0xAA, 0x26]);
        let table = "[build.\"1\"]\n\
            settings_sidebar_list = { aob = \"AA 21\" }\n\
            settings_sidebar_row = { aob = \"AA 22\" }\n\
            settings_sidebar_row_vtable = { aob = \"E8 ?? ?? ?? ?? AA 23\", rip = 1 }\n\
            settings_sidebar_push = { aob = \"E8 ?? ?? ?? ?? AA 24\", rip = 1 }\n\
            settings_sidebar_clone_context = { aob = \"AA 25\" }\n\
            settings_sidebar_clone_weak = { aob = \"AA 26\" }\n";
        let set = SignatureSet::parse(table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        fn find(sigs: &[Signature], text: &[u8]) -> Result<Found<SettingsSidebar>, LocatorError> {
            Scan {
                sigs,
                text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .settings_sidebar()
        }
        assert_eq!(
            find(sigs, &text),
            Ok(Found {
                rva: 0x1010,
                target: SettingsSidebar {
                    row_rva: 0x1020,
                    row_vtable_rva: 0x1800,
                    push_rva: 0x1090,
                    push_grows: false,
                    clone_context_rva: Some(0x1050),
                    clone_weak_rva: 0x1060,
                    list: SidebarList::Function,
                },
            })
        );
        for name in NAMES {
            let fewer: Vec<_> = sigs.iter().filter(|s| s.name != name).cloned().collect();
            assert_eq!(find(&fewer, &text), Err(LocatorError::Missing(name)));
        }
    }

    /// x86-64 encodings; an arm64 client's call is a `blr` (`calls_register`).
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn the_settings_sidebar_takes_the_list_call_where_the_list_function_is_inlined() {
        // As above, without `settings_sidebar_list`, and a `call [rip + slot]` at 0x1070.
        let mut text = vec![0xCCu8; 0x100];
        text[0x20..0x22].copy_from_slice(&[0xAA, 0x22]);
        text[0x30..0x35].copy_from_slice(&[0xE8, 0xCB, 0x07, 0, 0]);
        text[0x35..0x37].copy_from_slice(&[0xAA, 0x23]);
        text[0x40..0x45].copy_from_slice(&[0xE8, 0x4B, 0, 0, 0]);
        text[0x45..0x47].copy_from_slice(&[0xAA, 0x24]);
        text[0x50..0x52].copy_from_slice(&[0xAA, 0x25]);
        text[0x60..0x62].copy_from_slice(&[0xAA, 0x26]);
        text[0x70..0x76].copy_from_slice(&[0xFF, 0x15, 0x10, 0x20, 0x30, 0x00]);
        // System V: `call r10` at 0x1080.
        text[0x80..0x83].copy_from_slice(&[0x41, 0xFF, 0xD2]);
        let table = "[build.\"1\"]\n\
            settings_sidebar_row = { aob = \"AA 22\" }\n\
            settings_sidebar_row_vtable = { aob = \"E8 ?? ?? ?? ?? AA 23\", rip = 1 }\n\
            settings_sidebar_push = { aob = \"E8 ?? ?? ?? ?? AA 24\", rip = 1 }\n\
            settings_sidebar_clone_context = { aob = \"AA 25\" }\n\
            settings_sidebar_clone_weak = { aob = \"AA 26\" }\n";
        let set = SignatureSet::parse(table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        let scan = Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        let found = scan
            .settings_sidebar_with(Some(Ok(0x1070)), SidebarInlined::default())
            .unwrap();
        assert_eq!(found.rva, 0x1070);
        assert_eq!(found.target.list, SidebarList::Call);
        assert_eq!(found.target.row_rva, 0x1020);
        let dynamic = scan
            .settings_sidebar_with(Some(Ok(0x1080)), SidebarInlined::default())
            .unwrap();
        assert_eq!(dynamic.target.list, SidebarList::Register);
        // Not a `call [rip + slot]` there: refused, never patched.
        assert_eq!(
            scan.settings_sidebar_with(Some(Ok(0x1060)), SidebarInlined::default()),
            Err(LocatorError::NotACall(SIDEBAR_LIST, 0x1060))
        );
        // No list call either: the list's own miss.
        assert_eq!(
            scan.settings_sidebar_with(Some(Err("inlined".into())), SidebarInlined::default()),
            Err(LocatorError::Missing(SIDEBAR_LIST))
        );
        assert_eq!(
            scan.settings_sidebar_with(None, SidebarInlined::default()),
            Err(LocatorError::Missing(SIDEBAR_LIST))
        );
        // The context's clone may be missing only where the render was read to inline it.
        assert_eq!(found.target.clone_context_rva, Some(0x1050));
        let fewer: Vec<_> = sigs
            .iter()
            .filter(|s| s.name != SIDEBAR_CLONE_CONTEXT)
            .cloned()
            .collect();
        let scan = Scan {
            sigs: &fewer,
            ..scan
        };
        let inlined = scan
            .settings_sidebar_with(
                Some(Ok(0x1070)),
                SidebarInlined {
                    context: true,
                    push: true,
                },
            )
            .unwrap();
        assert_eq!(inlined.target.clone_context_rva, None);
        assert!(inlined.target.push_grows && !found.target.push_grows);
        assert_eq!(
            scan.settings_sidebar_with(Some(Ok(0x1070)), SidebarInlined::default()),
            Err(LocatorError::Missing(SIDEBAR_CLONE_CONTEXT))
        );
    }

    #[test]
    fn the_settings_title_comes_whole_or_not_at_all() {
        let mut text = vec![0xCCu8; 0x100];
        text[0x10..0x12].copy_from_slice(&[0xAA, 0x31]);
        text[0x20..0x22].copy_from_slice(&[0xAA, 0x32]);
        let table = "[build.\"1\"]
            settings_header = { aob = \"AA 31\" }
            settings_title = { aob = \"AA 32\" }
";
        let set = SignatureSet::parse(table).unwrap();
        let (_, sigs) = set.select(&version("1")).unwrap();
        let scan = |sigs: &[Signature]| {
            Scan {
                sigs,
                text: &text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build: "",
            }
            .settings_title()
        };
        assert_eq!(
            scan(sigs),
            Ok(Found {
                rva: 0x1010,
                target: SettingsTitle { title_rva: 0x1020 },
            })
        );
        let fewer: Vec<_> = sigs.iter().filter(|s| s.name != TITLE).cloned().collect();
        assert_eq!(scan(&fewer), Err(LocatorError::Missing(TITLE)));
    }

    #[test]
    fn the_built_in_phoenix_table_names_the_settings_title() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        for name in [HEADER, TITLE] {
            assert!(sigs.iter().any(|s| s.name == name), "{name}");
        }
    }

    #[test]
    fn the_built_in_phoenix_table_names_the_settings_sidebar() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        for name in NAMES {
            assert!(sigs.iter().any(|s| s.name == name), "{name}");
        }
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use crate::signatures::SignatureSet;

    #[test]
    fn each_view_asks_for_its_own_signature() {
        // Made-up code and signatures: the n-th view's pattern is one byte of its own.
        let toml: String = View::ALL
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{} = {{ aob = \"AA {i:02X}\" }}\n", v.signature()))
            .collect();
        let set = SignatureSet::parse(&format!("[build.\"1\"]\n{toml}")).unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("1".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        let text: Vec<u8> = (0..View::ALL.len() as u8).flat_map(|i| [0xAA, i]).collect();
        let scan = Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        for (i, view) in View::ALL.into_iter().enumerate() {
            let found = scan.view_render(view).unwrap();
            assert_eq!(found.rva, 0x1000 + 2 * i as u32);
            assert_eq!(found.target.view, view);
        }
    }

    /// ShowAllMessageButtons (2.3.20): the masked `modifier_update` matches its body whatever
    /// the build-specific bytes are, and not the twin that differs only in its last tag.
    #[test]
    fn modifier_update_is_found_once_and_not_its_twin() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("0.1.0.2208".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        let aob = crate::signatures::BUILTIN
            .lines()
            .find(|l| l.starts_with("modifier_update "))
            .and_then(|l| l.split('"').nth(1))
            .unwrap();
        // The body with made-up bytes in every masked place.
        let body: Vec<u8> = aob
            .split_whitespace()
            .map(|t| u8::from_str_radix(t, 16).unwrap_or(0xA7))
            .collect();
        assert_eq!(body[body.len() - 6..], [0xC7, 0x06, 0x08, 0, 0, 0]);
        let mut twin = body.clone();
        let tag = twin.len() - 4;
        twin[tag] = 0x09;

        let mut code = vec![0x90u8; 7];
        code.extend(&body);
        code.extend([0x90; 9]);
        code.extend(&twin);
        code.extend([0x90; 8]);
        let scan = Scan {
            sigs,
            text: &code,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(scan.modifier_update().unwrap().rva, 0x1007);
    }

    #[test]
    fn layer_host_is_found_once_whatever_its_frame_size() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("0.1.0.2208".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        // Stand-in: the prologue shape of the render (callee-saved pushes, a stack frame, the
        // xmm saves, the sentinel and the argument moves), with frame offsets of a made-up size.
        let mut code = vec![0x90u8; 7];
        code.extend([
            0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53,
        ]);
        code.extend([0x48, 0x81, 0xEC, 0x10, 0x07, 0, 0]);
        code.extend([0x48, 0x8D, 0xAC, 0x24, 0x80, 0, 0, 0]);
        for (op, disp) in [
            ([0x44, 0x0F, 0x29, 0xA5], 0x690u32),
            ([0x44, 0x0F, 0x29, 0x9D], 0x680),
            ([0x44, 0x0F, 0x29, 0x95], 0x670),
            ([0x44, 0x0F, 0x29, 0x8D], 0x660),
            ([0x44, 0x0F, 0x29, 0x85], 0x650),
            ([0x0F, 0x29, 0xBD, 0], 0x640),
            ([0x0F, 0x29, 0xB5, 0], 0x630),
        ] {
            let n = if op[3] == 0 && op[0] == 0x0F { 3 } else { 4 };
            code.extend(&op[..n]);
            code.extend(disp.to_le_bytes());
        }
        code.extend([0x48, 0xC7, 0x85]);
        code.extend(0x628u32.to_le_bytes());
        code.extend([
            0xFE, 0xFF, 0xFF, 0xFF, 0x4D, 0x89, 0xCC, 0x4D, 0x89, 0xC5, 0x48, 0x89, 0xD6,
        ]);
        code.extend([0x90; 8]);
        let scan = Scan {
            sigs,
            text: &code,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        let found = scan.view_render(View::LayerHost).unwrap();
        assert_eq!(found.rva, 0x1007);
        assert_eq!(found.target.view, View::LayerHost);
    }

    #[test]
    fn the_built_in_phoenix_table_names_every_view() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("0.1.0.2208".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        // The chat input's button row, the server tooltip and the chat's voice and video players are
        // found structurally only (2.0.x);
        // on 0.1.0.x the chat bar keeps its place over the whole composer. The avatar closure's twin exists only
        // where the client compiles a second copy (Linux 2.0.101321), the banner's fourth only where
        // it compiles four (Linux 2.0.101652).
        for view in View::ALL.into_iter().filter(|v| {
            !matches!(
                v,
                View::ComposerButtons
                    | View::EditField
                    | View::ServerTooltip
                    | View::StatusBubble
                    | View::StatusBubble2
                    | View::MessageBody
                    | View::MessageBody2
                    | View::MessageBody3
                    | View::Avatar2
                    | View::Avatar3
                    | View::Avatar4
                    | View::Banner4
                    | View::GifPicker
                    | View::VoiceMessage
                    | View::VideoPlayer
                    | View::QuestBar
                    | View::QuestBarBounty
            )
        }) {
            assert!(
                sigs.iter().any(|s| s.name == view.signature()),
                "{}",
                view.signature()
            );
        }
    }
}

#[cfg(test)]
mod volume_tests {
    use super::*;
    use crate::signatures::SignatureSet;

    #[test]
    fn each_volume_site_is_located_at_its_offset() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("0.1.0.2208".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        for site in VolumeSite::ALL {
            let sig = sigs.iter().find(|s| s.name == site.signature());
            assert!(sig.is_some(), "{}", site.signature());
        }
        // A made-up entry: the result is the match plus the site's offset, inside the image.
        let made_up =
            SignatureSet::parse("[build.\"1\"]\nvolume_engine_ceiling = { aob = \"11 22\" }")
                .unwrap();
        let one = crate::version::ClientVersion {
            file_version: Some("1".into()),
            ..version
        };
        let (_, sigs) = made_up.select(&one).unwrap();
        let scan = |image_len| Scan {
            sigs,
            text: &[0x11, 0x22],
            text_rva: 0x1000,
            image_len,
            structural: None,
            build: "",
        };
        let found = scan(0x2000).volume_load(VolumeSite::EngineClamp).unwrap();
        assert_eq!(found.rva, 0x1000 + 17);
        assert_eq!(
            scan(0x1010).volume_load(VolumeSite::EngineClamp),
            Err(LocatorError::OutOfImage("volume_engine_ceiling", 0x1011))
        );
    }

    #[test]
    fn the_sites_differ_per_build_only_where_the_code_does() {
        // Read from both builds' code (2.4.21): the fill's divide sits 20 bytes into 2498's
        // match (a `mov [rbp+disp32]` before it), the menu slider's load 0xCE bytes into its
        // callee there instead of 0xDD.
        for site in VolumeSite::ALL {
            let (a, b) = (site.offset("0.1.0.2208"), site.offset("0.1.0.2498"));
            assert_eq!(a == b, site != VolumeSite::StreamFill, "{site:?}");
            assert_eq!(site.offset(""), a, "an unknown build keeps the 2208 value");
        }
        assert_eq!(
            VolumeSite::MenuSliderMax.in_callee("0.1.0.2208"),
            Some(0xDD)
        );
        assert_eq!(
            VolumeSite::MenuSliderMax.in_callee("0.1.0.2498"),
            Some(0xCE)
        );
        assert_eq!(VolumeSite::UserClamp.in_callee("0.1.0.2498"), None);
        // Both builds' tables name every site.
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        for build in ["0.1.0.2208", "0.1.0.2498"] {
            let version = crate::version::ClientVersion {
                file_version: Some(build.into()),
                text_hash: "00".into(),
                text_rva: 0x1000,
                text_len: 0,
            };
            let (_, sigs) = set.select(&version).unwrap();
            for site in VolumeSite::ALL {
                assert!(
                    sigs.iter().any(|s| s.name == site.signature()),
                    "{build} {site:?}"
                );
            }
        }
    }

    #[test]
    fn the_menu_slider_is_found_through_its_call() {
        let set =
            SignatureSet::parse("[build.\"1\"]\nvolume_menu_slider_call = { aob = \"11 22\" }")
                .unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("1".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        // The match at 0x1000 and, 19 bytes in, a call 0x100 bytes forward.
        let mut text = [0u8; 24];
        text[..2].copy_from_slice(&[0x11, 0x22]);
        text[19] = 0xE8;
        text[20..].copy_from_slice(&0x100u32.to_le_bytes());
        let locate = |text: &[u8], build: &str| {
            Scan {
                sigs,
                text,
                text_rva: 0x1000,
                image_len: 0x2000,
                structural: None,
                build,
            }
            .volume_load(VolumeSite::MenuSliderMax)
            .map(|found| found.rva)
        };
        assert_eq!(locate(&text, ""), Ok(0x1000 + 19 + 5 + 0x100 + 0xDD));
        assert_eq!(
            locate(&text, "0.1.0.2498"),
            Ok(0x1000 + 19 + 5 + 0x100 + 0xCE)
        );
        // Cut short, or with another instruction there, nothing is located.
        let refused = Err(LocatorError::NotACall("volume_menu_slider_call", 0x1013));
        assert_eq!(locate(&text[..23], ""), refused);
        text[19] = 0xE9;
        assert_eq!(locate(&text, ""), refused);
    }
}

#[cfg(test)]
mod avatar_crop_zoom_tests {
    use super::*;
    use crate::signatures::SignatureSet;

    fn version(build: &str) -> crate::version::ClientVersion {
        crate::version::ClientVersion {
            file_version: Some(build.into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        }
    }

    #[test]
    fn the_maximum_load_is_found_in_2498s_table_only() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let (_, sigs) = set.select(&version("0.1.0.2498")).unwrap();
        let sig = sigs.iter().find(|s| s.name == AVATAR_CROP_ZOOM).unwrap();
        // The 49 bytes probe v6 logged before and at the call (buslan, 2026-12-09).
        #[rustfmt::skip]
        let code: [u8; 49] = [
            0x4D, 0x68,
            0x0F, 0x10, 0x01,
            0x0F, 0x10, 0x49, 0x10,
            0x0F, 0x11, 0x4D, 0xF8,
            0x0F, 0x11, 0x45, 0xE8,
            0x48, 0x8B, 0x85, 0x88, 0x00, 0x00, 0x00,
            0x48, 0x89, 0x45, 0xE0,
            0xF3, 0x0F, 0x10, 0x1B,
            0xF3, 0x0F, 0x10, 0x0D, 0xD7, 0xDE, 0xA9, 0x10,
            0xF3, 0x0F, 0x10, 0x15, 0xB3, 0xE1, 0xA9, 0x10,
            0xE8,
        ];
        let mut text = vec![0xCC; 0x20];
        text.extend_from_slice(&code);
        text.extend_from_slice(&[0, 0, 0, 0]);
        let scan = Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "0.1.0.2498",
        };
        let at = scan.avatar_crop_zoom().unwrap().rva;
        assert_eq!(at, 0x1000 + 0x20 + AVATAR_CROP_ZOOM_OFFSET);
        let at = (at - 0x1000) as usize;
        // `movss xmm2` (the maximum), after `movss xmm1` (the minimum).
        assert_eq!(text[at..at + 4], [0xF3, 0x0F, 0x10, 0x15]);
        assert_eq!(text[at - 8..at - 4], [0xF3, 0x0F, 0x10, 0x0D]);
        // The 100..300 site of the scan has a `lea` between its loads: not matched.
        let mut other = text.clone();
        other.splice(0x20 + 32..0x20 + 32, [0x48, 0x8D, 0x4D, 0xA0]);
        assert!(sig.resolve(&other, 0x1000).is_err());
        // 2208 has no entry: the plugin stays off there.
        let (_, sigs) = set.select(&version("0.1.0.2208")).unwrap();
        assert!(!sigs.iter().any(|s| s.name == AVATAR_CROP_ZOOM));
    }
}

#[cfg(test)]
mod picture_url_tests {
    use super::*;
    use crate::signatures::SignatureSet;

    #[test]
    fn each_builder_has_its_own_signature_in_the_built_in_table() {
        let set = SignatureSet::parse(crate::signatures::BUILTIN).unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("0.1.0.2208".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        let mut names: Vec<&str> = PictureUrl::ALL.iter().map(|p| p.signature()).collect();
        for name in &names {
            // Only Discord 2.0.x has the product's, found structurally.
            let listed = sigs.iter().any(|s| s.name == *name);
            assert!(listed || *name == PictureUrl::Product.signature(), "{name}");
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PictureUrl::ALL.len());
        // Without a table entry only that function is missing.
        let scan = Scan {
            sigs: &[],
            text: &[],
            text_rva: 0,
            image_len: 0,
            structural: None,
            build: "",
        };
        assert_eq!(
            scan.picture_url(PictureUrl::Avatar),
            Err(LocatorError::Missing("picture_url_avatar"))
        );
    }
}
