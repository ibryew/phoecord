//! The unified Plugin API (v1).
//!
//! The v0 proxy gave each plugin a trait with eight hook methods and compiled every plugin into the binary.
//! PhoeCord replaces that with **one entry point, one event enum and one verdict**, so the same
//! contract can be implemented by a native Rust plugin today and by a sandboxed WASM plugin through
//! `phoecord-plugin-runtime` (a single exported `on_event` function), without a stable Rust ABI.
//!
//! Rules:
//! - Plugins never touch sockets, files or the process. Everything goes through [`Host`].
//! - Events and verdicts are plain data, so they can cross the WASM boundary unchanged.
//!
//! # Stability (v1 is frozen)
//!
//! [`API_VERSION`] `1` is frozen (task 2.4.3). From here on only additive changes are made
//! without a major bump: a new [`Event`], [`EventKind`], [`UiEvent`], [`Verdict`] or [`Layer`]
//! variant (all `#[non_exhaustive]`, so code outside this crate matches them with a `_` arm), a new
//! field of [`Manifest`], [`MenuEntry`], [`SettingSpec`], [`FrameScript`] or [`HostResponse`] (`#[non_exhaustive]`, built through
//! their `new` constructors), a new [`Host`] method with a default, and a new dispatch name such
//! as [`TIMER_EVENT`]. Renaming, removing or changing any of them is a major bump.
//!
//! At the WASM boundary (`wit/phoecord.wit`) the same rules are stricter, because wasmtime refuses
//! a component whose WIT `variant` or `record` has a different set of cases or fields: there, only
//! new host functions, new UI event names under the generic `ui` case and new dispatch names are
//! additive. `wit/frozen/` holds the frozen v1 contract that the runtime tests load.
//!
//! Fallible [`Host`] methods return `Result<_, String>`. The text is for logs and people, not a
//! stable contract: plugins must not match on it.

use crate::Val;
use crate::fonts::FontUpdate;
use crate::modal::Modal;

/// Version of this contract. Plugins declare the version they were built for in their manifest.
pub const API_VERSION: u32 = 1;

/// Name of the dispatch a plugin receives when one of its timers ([`Host::schedule`]) is due.
///
/// The host delivers `Event::Dispatch { name: TIMER_EVENT, payload }` with the payload
/// `{"op":0,"t":"PHOECORD_TIMER","d":{"tag":<tag>}}` to the plugin that scheduled it and to no
/// other. A plugin that wants timers says yes to `EventKind::Dispatch { name: TIMER_EVENT }` in
/// [`Plugin::wants`]. Discord never sends a dispatch with this name.
pub const TIMER_EVENT: &str = "PHOECORD_TIMER";

/// Name of the dispatch the host sends when the user deletes a message, before Discord confirms
/// it (the client's optimistic delete, task 2.3.6). It fires when the client's
/// `DELETE /channels/{channel}/messages/{message}` leaves, on every transport and client, unless a
/// plugin answered or dropped that request itself.
///
/// The payload is a whole frame shaped like Discord's `MESSAGE_DELETE`:
/// `{"op":0,"t":"PHOECORD_LOCAL_DELETE","d":{"id":<message>,"channel_id":<channel>,"guild_id":<guild>}}`
/// (`guild_id` only when the channel's guild is known from `READY` or a later event). It is an observation: dropping it does not stop the delete, and
/// Discord's own `MESSAGE_DELETE` still follows when the server confirms. Discord never sends a
/// dispatch with this name.
pub const LOCAL_DELETE_EVENT: &str = "PHOECORD_LOCAL_DELETE";

/// Where a plugin works. Decides when it can run and what breaks it (see docs/ARCHITECTURE.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Layer {
    /// REST and gateway traffic. Independent of the client binary.
    Network,
    /// Palette, fonts and spacing of the GPUI client.
    Theme,
    /// Hooks into the client's own code (settings tab, rendering). Tied to a client build.
    Ui,
}

/// A part of Discord's window a plugin may ask to hide ([`Manifest::hide`]). Plugins know the
/// names only: what is hidden for a name is the loader's business, so that a new Discord build
/// breaks no plugin. A name, once here, stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum HidePart {
    /// The Nitro gift button at the message box.
    Gift,
    /// The GIF button there.
    Gif,
    /// The sticker button there.
    Stickers,
    /// The emoji button there.
    Emoji,
    /// The apps button there.
    Apps,
}

impl HidePart {
    pub const ALL: [HidePart; 5] = [
        HidePart::Gift,
        HidePart::Gif,
        HidePart::Stickers,
        HidePart::Emoji,
        HidePart::Apps,
    ];

    /// The name a plugin writes.
    pub fn name(self) -> &'static str {
        match self {
            HidePart::Gift => "gift",
            HidePart::Gif => "gif",
            HidePart::Stickers => "stickers",
            HidePart::Emoji => "emoji",
            HidePart::Apps => "apps",
        }
    }

    pub fn from_name(name: &str) -> Option<HidePart> {
        HidePart::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// What a plugin is, as read from its `plugin.toml` (or declared in code by built-in plugins).
///
/// Built with [`Manifest::new`]; set the other public fields afterwards.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Manifest {
    /// Stable id, `snake_case`, unique. Used as the config section name.
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    /// The Vencord plugin this one mirrors, if any (used by the Vencord settings import).
    pub vencord: Option<String>,
    pub layers: Vec<Layer>,
    /// [`API_VERSION`] the plugin was built against.
    pub api: u32,
    /// Outside hosts `Host::fetch` may call: exact host names (no scheme or port), or a pattern
    /// `*.example.com` that matches exactly one more DNS label (see [`fetch_host_matches`]).
    pub fetch: Vec<String>,
    /// Parts of Discord's window that are hidden while the plugin runs, by name ([`HidePart`]).
    /// A name this version does not know is kept (a newer one may) and hides nothing. WASM
    /// packages write `hide = [...]` in `plugin.toml`.
    pub hide: Vec<String>,
    /// Entries the plugin adds to Phoenix's context menus (tasks 2.3.5, 2.3.11), each in the menu
    /// its [`MenuEntry::menu`] names. Clicking one delivers that menu's `UiEvent` (see
    /// [`MenuKind`]) with its [`MenuEntry::id`]. WASM packages declare them as `[[menu]]` in
    /// `plugin.toml`.
    pub menu: Vec<MenuEntry>,
    /// The plugin's settings, in the order the PhoeCord settings tab shows them (task 2.3.3).
    /// Only a description: values still come from [`Host::setting`], and a key missing here is
    /// still read. WASM packages declare them as `[[setting]]` in `plugin.toml`.
    pub settings: Vec<SettingSpec>,
    /// Scripts the host runs in embedded web pages (WebView2 frames such as a YouTube or Spotify
    /// embed), each guarded to its own origin and path. Built-in plugins only: WASM packages
    /// cannot declare them, and a frame script never talks back to the plugin.
    pub frames: Vec<FrameScript>,
}

impl Manifest {
    /// A network plugin built for this [`API_VERSION`], with no authors, no Vencord counterpart,
    /// no fetch hosts and no menu entries.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
        description: impl Into<String>,
    ) -> Manifest {
        Manifest {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            description: description.into(),
            authors: Vec::new(),
            vencord: None,
            layers: vec![Layer::Network],
            api: API_VERSION,
            fetch: Vec::new(),
            hide: Vec::new(),
            menu: Vec::new(),
            settings: Vec::new(),
            frames: Vec::new(),
        }
    }
}

/// A script the host runs in embedded web pages, declared in [`Manifest::frames`].
///
/// The host adds it, through WebView2's `AddScriptToExecuteOnDocumentCreated`, to every web view
/// the client creates while the plugin is on, wrapped so that it runs only in a document whose
/// `location.origin` is [`FrameScript::origin`] and whose `location.pathname` starts with
/// [`FrameScript::path`]. It runs before the page's own scripts, in the top document and in
/// child frames.
///
/// The script sees one variable of the host's, `settings`: a frozen object with the current value
/// of each key in [`FrameScript::settings`], read when the web view is created (so a change
/// reaches the next embed, not one already open). Only [`SettingKind::Bool`] and
/// [`SettingKind::Number`] settings may be handed over, so nothing the user typed is ever written
/// into a page's script.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameScript {
    /// `https://` and a lower-case host name, no port, no path: `https://www.youtube.com`.
    pub origin: String,
    /// The start of the page's path, beginning with `/`: `/embed/`.
    pub path: String,
    /// The script itself, the body of a function the host calls with `settings`.
    pub source: String,
    /// Keys of [`Manifest::settings`] the script gets in `settings`.
    pub settings: Vec<String>,
}

impl FrameScript {
    pub fn new(
        origin: impl Into<String>,
        path: impl Into<String>,
        source: impl Into<String>,
    ) -> FrameScript {
        FrameScript {
            origin: origin.into(),
            path: path.into(),
            source: source.into(),
            settings: Vec::new(),
        }
    }

    /// The same script, handed these settings.
    pub fn with_settings<S: Into<String>>(
        mut self,
        keys: impl IntoIterator<Item = S>,
    ) -> FrameScript {
        self.settings = keys.into_iter().map(Into::into).collect();
        self
    }

    /// Why this script is refused (`None` when it is fine): the origin must be `https://` and a
    /// plain host name, the path a plain prefix starting with `/`, the source not empty, and each
    /// setting a bool or number one of `specs` (named once).
    pub fn problem(&self, specs: &[SettingSpec]) -> Option<String> {
        let host = self.origin.strip_prefix("https://").unwrap_or("");
        let host_ok = !host.is_empty()
            && host.split('.').all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            });
        if !host_ok {
            return Some(format!(
                "frame origin {:?} is not https:// and a host name",
                self.origin
            ));
        }
        let path_ok = self.path.starts_with('/')
            && self
                .path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/-_.~".contains(&b));
        if !path_ok {
            return Some(format!("frame path {:?} is not a plain path", self.path));
        }
        if self.source.trim().is_empty() {
            return Some(format!("frame script for {} is empty", self.origin));
        }
        for (i, key) in self.settings.iter().enumerate() {
            if self.settings[..i].contains(key) {
                return Some(format!("frame script names setting {key:?} twice"));
            }
            match specs.iter().find(|s| &s.key == key) {
                None => return Some(format!("frame script names unknown setting {key:?}")),
                Some(s) if !matches!(s.kind, SettingKind::Bool | SettingKind::Number) => {
                    return Some(format!(
                        "frame script setting {key:?} is a {}, not a bool or number",
                        s.kind.name()
                    ));
                }
                Some(s) if s.problem().is_some() => {
                    return Some(format!("frame script setting {key:?} is broken"));
                }
                Some(_) => {}
            }
        }
        None
    }
}

/// One entry of a context menu, declared in [`Manifest::menu`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MenuEntry {
    /// Stable within the plugin, `snake_case`; comes back as the click event's `entry`.
    pub id: String,
    /// A key of the plugin's own `i18n/<lang>.ftl`, shown through [`Host::t`] (the key itself
    /// when the bundle lacks it).
    pub label: String,
    /// Which menu it goes in ([`MenuKind::Message`] unless set).
    pub menu: MenuKind,
    /// The client's own icon shown beside it in a context menu, by the name of its bundled
    /// `icons/<Name>.svg` (`Copy`, `Link`, `Trash`, `Download`, `Clock`...). `None` (the default),
    /// or a name the running client has no icon of: no icon. Added in v1 (issue #497).
    pub icon: Option<String>,
    /// When the entry is drawn: [`MenuWhen::Always`] (the default) or only on a message that
    /// fits ([`MenuWhen`]). Only the message menu has conditions; any other menu draws the entry
    /// whatever this says. Added in v1 (2026-12-13).
    pub when: MenuWhen,
}

impl MenuEntry {
    /// An entry of the message context menu.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> MenuEntry {
        MenuEntry {
            id: id.into(),
            label: label.into(),
            menu: MenuKind::Message,
            icon: None,
            when: MenuWhen::Always,
        }
    }

    /// The same entry in another menu.
    pub fn in_menu(mut self, menu: MenuKind) -> MenuEntry {
        self.menu = menu;
        self
    }

    /// The same entry with the client's icon `name` ([`MenuEntry::icon`]).
    pub fn with_icon(mut self, name: impl Into<String>) -> MenuEntry {
        self.icon = Some(name.into());
        self
    }

    /// The same entry drawn only where `when` holds ([`MenuEntry::when`]).
    pub fn when(mut self, when: MenuWhen) -> MenuEntry {
        self.when = when;
        self
    }
}

/// A condition on a message-menu entry ([`MenuEntry::when`]): the loader draws the entry only on
/// a message the condition holds for. It is decided from what PhoeCord saw of the message (the
/// gateway and the history the client loads), at once and without waiting for a plugin: on the
/// proxy transport the proxy pushes the facts to the loader ahead of time. A message PhoeCord
/// never saw fails every condition but [`MenuWhen::Always`], so the entry is left out rather than
/// shown where it may not fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MenuWhen {
    /// Every message (the default).
    #[default]
    Always,
    /// A message you wrote.
    OwnMessage,
    /// A message with at least one attachment (its own, or a forwarded message's).
    HasAttachments,
    /// A message with an image: an image attachment, or an embed with a picture or a GIF.
    HasImages,
    /// A message with a video: a video attachment, or an embed that plays one.
    HasVideos,
    /// A message with a text file attachment (a `text/*` type, JSON, XML, or a known extension).
    HasTextFiles,
    /// A message with a custom emoji in its text or its reactions (or a forwarded message's).
    HasCustomEmoji,
    /// A message with attachments, embeds, stickers or components.
    HasMedia,
    /// A message with a PDF attachment. Added in v1 (2026-12-22).
    HasPdfs,
}

impl MenuWhen {
    pub const ALL: [MenuWhen; 9] = [
        MenuWhen::Always,
        MenuWhen::OwnMessage,
        MenuWhen::HasAttachments,
        MenuWhen::HasImages,
        MenuWhen::HasVideos,
        MenuWhen::HasTextFiles,
        MenuWhen::HasCustomEmoji,
        MenuWhen::HasMedia,
        MenuWhen::HasPdfs,
    ];

    /// The stable name (`when` in `plugin.toml`, and on the loader pipe).
    pub fn name(self) -> &'static str {
        match self {
            MenuWhen::Always => "always",
            MenuWhen::OwnMessage => "own_message",
            MenuWhen::HasAttachments => "has_attachments",
            MenuWhen::HasImages => "has_images",
            MenuWhen::HasVideos => "has_videos",
            MenuWhen::HasTextFiles => "has_text_files",
            MenuWhen::HasCustomEmoji => "has_custom_emoji",
            MenuWhen::HasMedia => "has_media",
            MenuWhen::HasPdfs => "has_pdfs",
        }
    }

    pub fn from_name(name: &str) -> Option<MenuWhen> {
        MenuWhen::ALL.into_iter().find(|w| w.name() == name)
    }
}

/// The context menu an entry goes in, and the event its click delivers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MenuKind {
    /// A message's menu (right-click or "..."): [`UiEvent::MenuAction`].
    #[default]
    Message,
    /// A user's menu (a name in chat, the member list, a DM): [`UiEvent::UserMenuAction`].
    User,
    /// A channel's menu in the channel list: [`UiEvent::ChannelMenuAction`].
    Channel,
    /// A server's menu (its icon): [`UiEvent::ServerMenuAction`].
    Server,
    /// Not a menu: a button over the chat input, left of the client's own (task 2.3.15):
    /// [`UiEvent::ChatBarAction`]. The label is the button's text.
    ChatBar,
    /// Not a menu: a key the plugin answers in Phoenix's chat (task 2.3.15):
    /// [`UiEvent::ShortcutAction`]. The entry id is the key (`ctrl_up`, `ctrl_shift_down`: the
    /// modifiers `ctrl`, `shift`, `alt` in that order, then `up` or `down`); the label says what it
    /// does.
    Shortcut,
    /// Not a menu: a button under Home in the server list (task 2.4.24):
    /// [`UiEvent::ServerListAction`]. The label is the button's text.
    ServerList,
    /// Not a menu: a page of the plugin's in PhoeCord's section of the settings sidebar, shown
    /// while the plugin is on. Opening the page sends [`UiEvent::SettingsPageAction`]; what the
    /// plugin then gives [`crate::Host::open_modal`] is the page's content.
    SettingsPage,
    /// Not a menu: a button in the window's title bar (#541), as Vencord's rmcord puts its own
    /// at the top: [`UiEvent::TitleBarAction`]. The label is the button's text.
    TitleBar,
}

impl MenuKind {
    pub const ALL: [MenuKind; 9] = [
        MenuKind::Message,
        MenuKind::User,
        MenuKind::Channel,
        MenuKind::Server,
        MenuKind::ChatBar,
        MenuKind::Shortcut,
        MenuKind::ServerList,
        MenuKind::SettingsPage,
        MenuKind::TitleBar,
    ];

    /// The stable name: `message`, `user`, `channel`, `server`, `chat_bar`, `shortcut`, `server_list`,
    /// `settings_page`, `title_bar` (`kind`
    /// in `plugin.toml`).
    pub fn name(self) -> &'static str {
        match self {
            MenuKind::Message => "message",
            MenuKind::User => "user",
            MenuKind::Channel => "channel",
            MenuKind::Server => "server",
            MenuKind::ChatBar => "chat_bar",
            MenuKind::Shortcut => "shortcut",
            MenuKind::ServerList => "server_list",
            MenuKind::SettingsPage => "settings_page",
            MenuKind::TitleBar => "title_bar",
        }
    }

    pub fn from_name(name: &str) -> Option<MenuKind> {
        MenuKind::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// What kind of control a [`SettingSpec`] gets in the settings tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SettingKind {
    /// A switch; the value is a JSON boolean.
    Bool,
    /// A number field; the value is a JSON number.
    Number,
    /// A text field; the value is a JSON string.
    Text,
    /// One of [`SettingSpec::options`] (strings or numbers, as Vencord's select settings).
    Choice,
    /// A list of strings (ids, words, links), one per line; the value is a JSON array of strings.
    List,
}

impl SettingKind {
    /// The name used in `plugin.toml` (`kind = "bool"`).
    pub fn name(self) -> &'static str {
        match self {
            SettingKind::Bool => "bool",
            SettingKind::Number => "number",
            SettingKind::Text => "text",
            SettingKind::Choice => "choice",
            SettingKind::List => "list",
        }
    }

    /// The kind a `plugin.toml` name stands for.
    pub fn from_name(name: &str) -> Option<SettingKind> {
        Some(match name {
            "bool" => SettingKind::Bool,
            "number" => SettingKind::Number,
            "text" => SettingKind::Text,
            "choice" => SettingKind::Choice,
            "list" => SettingKind::List,
            _ => return None,
        })
    }

    /// Whether `value` has this kind's JSON shape (for [`SettingKind::Choice`], also whether it
    /// is one of `options`).
    pub fn accepts(self, value: &Val, options: &[Val]) -> bool {
        match self {
            SettingKind::Bool => matches!(value, Val::Bool(_)),
            SettingKind::Number => matches!(value, Val::Int(_) | Val::Big(_) | Val::Float(_)),
            SettingKind::Text => matches!(value, Val::Str(_)),
            SettingKind::Choice => options.contains(value),
            SettingKind::List => {
                matches!(value, Val::List(items) if items.iter().all(|i| matches!(i, Val::Str(_))))
            }
        }
    }
}

/// One setting of a plugin, declared in [`Manifest::settings`] (task 2.4.2, item e).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SettingSpec {
    /// The key [`Host::setting`] reads (the name in the plugin's `config.toml` section).
    pub key: String,
    pub kind: SettingKind,
    /// The value the plugin uses when the user has set nothing.
    pub default: Val,
    /// The allowed values of a [`SettingKind::Choice`]; empty for the other kinds.
    pub options: Vec<Val>,
    /// A key of the plugin's own `i18n/<lang>.ftl`, shown through [`Host::t`] (the key itself
    /// when the bundle lacks it).
    pub label: String,
    /// The lowest value a [`SettingKind::Number`] accepts; a lower one is raised to it.
    pub min: Option<f64>,
    /// The highest value a [`SettingKind::Number`] accepts; a higher one is cut to it.
    pub max: Option<f64>,
}

impl SettingSpec {
    pub fn new(
        key: impl Into<String>,
        kind: SettingKind,
        default: Val,
        label: impl Into<String>,
    ) -> SettingSpec {
        SettingSpec {
            key: key.into(),
            kind,
            default,
            options: Vec::new(),
            label: label.into(),
            min: None,
            max: None,
        }
    }

    /// A [`SettingKind::Number`] limited to `min..=max`: the settings tab clamps what the user
    /// types and shows the limit beside the label.
    pub fn ranged(self, min: f64, max: f64) -> SettingSpec {
        SettingSpec {
            min: Some(min),
            max: Some(max),
            ..self
        }
    }

    /// The limits as they came over a wire, either side open.
    pub fn limits(self, min: Option<f64>, max: Option<f64>) -> SettingSpec {
        SettingSpec { min, max, ..self }
    }

    /// `value` brought into [`SettingSpec::min`]..=[`SettingSpec::max`]; anything but a number,
    /// and every value of a spec without limits, comes back unchanged. A whole number stays one.
    pub fn clamped(&self, value: &Val) -> Val {
        if self.kind != SettingKind::Number {
            return value.clone();
        }
        let x = match value {
            Val::Int(i) => *i as f64,
            Val::Big(i) => *i as f64,
            Val::Float(f) => *f,
            _ => return value.clone(),
        };
        let mut y = x;
        if let Some(min) = self.min {
            y = y.max(min);
        }
        if let Some(max) = self.max {
            y = y.min(max);
        }
        if y == x {
            value.clone()
        } else if y.fract() == 0.0 && y.abs() < 9e15 {
            Val::Int(y as i64)
        } else {
            Val::Float(y)
        }
    }

    /// A [`SettingKind::Choice`] setting.
    pub fn choice(
        key: impl Into<String>,
        options: Vec<Val>,
        default: Val,
        label: impl Into<String>,
    ) -> SettingSpec {
        SettingSpec {
            options,
            ..SettingSpec::new(key, SettingKind::Choice, default, label)
        }
    }

    /// Why this spec is broken (`None` when it is fine): the default must fit the kind, and only
    /// a choice has options (at least one, no duplicates).
    pub fn problem(&self) -> Option<String> {
        if self.key.trim().is_empty() {
            return Some("setting key is empty".into());
        }
        if self.label.trim().is_empty() {
            return Some(format!("setting {:?} has an empty label", self.key));
        }
        if (self.min.is_some() || self.max.is_some()) && self.kind != SettingKind::Number {
            return Some(format!(
                "setting {:?} has limits but is not a number",
                self.key
            ));
        }
        if let (Some(lo), Some(hi)) = (self.min, self.max)
            && lo > hi
        {
            return Some(format!("setting {:?}: min is above max", self.key));
        }
        match self.kind {
            SettingKind::Choice => {
                if self.options.is_empty() {
                    return Some(format!("choice setting {:?} has no options", self.key));
                }
                for (i, o) in self.options.iter().enumerate() {
                    if self.options[..i].contains(o) {
                        return Some(format!("setting {:?} lists option {o:?} twice", self.key));
                    }
                }
            }
            _ if !self.options.is_empty() => {
                return Some(format!(
                    "setting {:?} has options but is not a choice",
                    self.key
                ));
            }
            _ => {}
        }
        if !self.kind.accepts(&self.default, &self.options) {
            return Some(format!(
                "setting {:?}: the default {:?} is not a {}",
                self.key,
                self.default,
                self.kind.name()
            ));
        }
        None
    }
}

/// One thing a plugin may react to.
#[derive(Debug)]
#[non_exhaustive]
pub enum Event<'a> {
    /// A REST call on its way to Discord. `route` has no `/api/vN` prefix (see [`crate::route`]).
    RestRequest {
        method: &'a str,
        route: &'a str,
        body: Option<&'a mut Val>,
    },
    /// A REST answer from Discord. A plugin may rewrite `body` in place and return
    /// [`Verdict::Changed`]; the proxy then sends the rewritten JSON to the client.
    RestResponse {
        method: &'a str,
        route: &'a str,
        status: u16,
        body: &'a mut Val,
    },
    /// A server → client gateway dispatch (`op 0`). `extra` holds payloads to emit after this one.
    Dispatch {
        name: &'a str,
        payload: &'a mut Val,
        extra: &'a mut Vec<Val>,
    },
    /// A client → server gateway payload (identify, presence update, typing…).
    Send { op: i64, payload: &'a mut Val },
    /// Something the user did in the Phoenix UI, reported by a loader UI hook. Read-only: the
    /// verdict only matters for the log.
    Ui(UiEvent<'a>),
}

impl Event<'_> {
    /// This event without its data, as [`Plugin::wants`] sees it.
    pub fn kind(&self) -> EventKind<'_> {
        match self {
            Event::RestRequest { method, route, .. } => EventKind::RestRequest { method, route },
            Event::RestResponse { method, route, .. } => EventKind::RestResponse { method, route },
            Event::Dispatch { name, .. } => EventKind::Dispatch { name },
            Event::Send { op, .. } => EventKind::Send { op: *op },
            Event::Ui(ui) => EventKind::Ui { name: ui.name() },
        }
    }
}

/// A UI event from a Phoenix loader hook, carried by [`Event::Ui`].
///
/// Each variant has a stable `snake_case` [`name`](UiEvent::name) and a [`Val`] form
/// ([`UiEvent::to_val`]): that is how it reaches WASM plugins (WIT `ui-event { name, payload }`),
/// the loader's IPC (`ui.event`) and `plugin.toml` filters (`ui:<name>`). Ids are Discord
/// snowflakes; in the `Val` form they are strings, as in Discord's JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UiEvent<'a> {
    /// The user clicked one of this plugin's [`Manifest::menu`] entries in a message's context
    /// menu (task 2.3.5). Delivered to the plugin that declared the entry only.
    /// Val form: `{"entry": "copy_raw", "channel_id": "1", "message_id": "2"}`.
    MenuAction {
        /// The [`MenuEntry::id`].
        entry: &'a str,
        channel_id: u64,
        message_id: u64,
    },
    /// A click on one of this plugin's [`MenuKind::User`] entries (task 2.3.11): the user's menu,
    /// from a name in chat, the member list or a DM. `guild_id` in a server, `channel_id` where the
    /// menu was opened from a channel. PinDMs also gets it with `user_id` 0 and the `channel_id` of a
    /// group chat, whose menu is about no user (#1584). Delivered to the declaring plugin only.
    /// Val form: `{"entry", "user_id", "guild_id"?, "channel_id"?}`.
    UserMenuAction {
        entry: &'a str,
        user_id: u64,
        guild_id: Option<u64>,
        channel_id: Option<u64>,
    },
    /// A click on one of this plugin's [`MenuKind::Channel`] entries (task 2.3.11): a channel's
    /// menu in the channel list. Val form: `{"entry", "channel_id", "guild_id"?}`.
    ChannelMenuAction {
        entry: &'a str,
        channel_id: u64,
        guild_id: Option<u64>,
    },
    /// A click on one of this plugin's [`MenuKind::Server`] entries (task 2.3.11): a server's menu
    /// from its icon. Val form: `{"entry", "guild_id"}`.
    ServerMenuAction { entry: &'a str, guild_id: u64 },
    /// A click on one of this plugin's [`MenuKind::ChatBar`] buttons (task 2.3.15), over the chat
    /// input. Delivered to the declaring plugin only. Val form: `{"entry"}`.
    ChatBarAction { entry: &'a str },
    /// One of this plugin's [`MenuKind::Shortcut`] keys, pressed in Phoenix's chat (task 2.3.15):
    /// `entry` is the key, `channel_id` the channel shown when the loader knows it. Delivered to
    /// the declaring plugin only. Val form: `{"entry", "channel_id"?}`.
    ShortcutAction {
        entry: &'a str,
        channel_id: Option<u64>,
    },
    /// A click on one of this plugin's [`MenuKind::ServerList`] buttons (task 2.4.24), under Home
    /// in the server list. Delivered to the declaring plugin only. Val form: `{"entry"}`.
    ServerListAction { entry: &'a str },
    /// The user opened this plugin's page in the settings sidebar ([`MenuKind::SettingsPage`]).
    /// Delivered to the declaring plugin only. Val form: `{"entry"}`.
    SettingsPageAction { entry: &'a str },
    /// A click on one of this plugin's [`MenuKind::TitleBar`] buttons (#541), in the window's
    /// title bar: `channel_id` is the channel shown when the loader knows it. Delivered to the
    /// declaring plugin only. Val form: `{"entry", "channel_id"?}`.
    TitleBarAction {
        entry: &'a str,
        channel_id: Option<u64>,
    },
    /// What the user typed in a field of one of this plugin's modals (task 2.3.12): sent for each
    /// non-empty field just before the [`UiEvent::ModalAction`] or [`UiEvent::ModalClosed`] it
    /// belongs to. Val form: `{"modal", "field", "value"}`.
    ModalField {
        modal: &'a str,
        field: &'a str,
        value: &'a str,
    },
    /// The user clicked a button of one of this plugin's modals ([`crate::Modal::button`]).
    /// Val form: `{"modal", "action"}`.
    ModalAction { modal: &'a str, action: &'a str },
    /// One of this plugin's modals closed, by the user ([`crate::CloseReason`]); not by the
    /// plugin's own [`Host::close_modal`]. Val form: `{"modal", "reason"}` with the reason's
    /// [`name`](crate::CloseReason::name).
    ModalClosed {
        modal: &'a str,
        reason: crate::CloseReason,
    },
    /// A click on a message's row (task 2.4.18), with what the client's click carried: how many
    /// clicks in a row (`2` is a double click), Ctrl and Shift, and whether Backspace was held.
    /// Delivered to the `message_click_actions` plugin only, through [`Chain::ui_to`]'s path
    /// (no menu entry is involved); the message is only an id, the plugin keeps its own notes of
    /// its channel and author.
    /// Val form: `{"message_id", "count", "ctrl", "shift", "backspace"}`.
    MessageClick {
        message_id: u64,
        count: u32,
        ctrl: bool,
        shift: bool,
        backspace: bool,
    },
    /// A click on a button of the Spotify player card (task 2.3.17): `action` is `previous`,
    /// `toggle` (play or pause) or `next`. Delivered to the `spotify_controls` plugin only,
    /// through [`Chain::ui_to`]'s path. Val form: `{"action"}`.
    PlayerAction { action: &'a str },
}

impl<'a> UiEvent<'a> {
    /// The stable name, e.g. `menu_action`.
    pub fn name(&self) -> &'static str {
        match self {
            UiEvent::MenuAction { .. } => "menu_action",
            UiEvent::UserMenuAction { .. } => "user_menu_action",
            UiEvent::ChannelMenuAction { .. } => "channel_menu_action",
            UiEvent::ServerMenuAction { .. } => "server_menu_action",
            UiEvent::ChatBarAction { .. } => "chat_bar_action",
            UiEvent::ShortcutAction { .. } => "shortcut_action",
            UiEvent::ServerListAction { .. } => "server_list_action",
            UiEvent::SettingsPageAction { .. } => "settings_page_action",
            UiEvent::TitleBarAction { .. } => "title_bar_action",
            UiEvent::ModalField { .. } => "modal_field",
            UiEvent::ModalAction { .. } => "modal_action",
            UiEvent::ModalClosed { .. } => "modal_closed",
            UiEvent::MessageClick { .. } => "message_click",
            UiEvent::PlayerAction { .. } => "player_action",
        }
    }

    /// For a click on a menu entry: the entry id and the menu it is in. Such an event goes only
    /// to the plugin that declared the entry.
    pub fn menu_entry(&self) -> Option<(&'a str, MenuKind)> {
        match *self {
            UiEvent::MenuAction { entry, .. } => Some((entry, MenuKind::Message)),
            UiEvent::UserMenuAction { entry, .. } => Some((entry, MenuKind::User)),
            UiEvent::ChannelMenuAction { entry, .. } => Some((entry, MenuKind::Channel)),
            UiEvent::ServerMenuAction { entry, .. } => Some((entry, MenuKind::Server)),
            UiEvent::ChatBarAction { entry } => Some((entry, MenuKind::ChatBar)),
            UiEvent::ShortcutAction { entry, .. } => Some((entry, MenuKind::Shortcut)),
            UiEvent::ServerListAction { entry } => Some((entry, MenuKind::ServerList)),
            UiEvent::SettingsPageAction { entry } => Some((entry, MenuKind::SettingsPage)),
            UiEvent::TitleBarAction { entry, .. } => Some((entry, MenuKind::TitleBar)),
            UiEvent::ModalField { .. }
            | UiEvent::ModalAction { .. }
            | UiEvent::ModalClosed { .. }
            | UiEvent::MessageClick { .. }
            | UiEvent::PlayerAction { .. } => None,
        }
    }

    /// The event's data as a map (see the variants for the shapes).
    pub fn to_val(&self) -> Val {
        let id = |n: u64| Val::Str(n.to_string());
        let mut out = Vec::new();
        let mut put = |k: &str, v: Val| out.push((Val::Str(k.into()), v));
        match *self {
            UiEvent::MenuAction {
                entry,
                channel_id,
                message_id,
            } => {
                put("entry", Val::Str(entry.into()));
                put("channel_id", id(channel_id));
                put("message_id", id(message_id));
            }
            UiEvent::UserMenuAction {
                entry,
                user_id,
                guild_id,
                channel_id,
            } => {
                put("entry", Val::Str(entry.into()));
                put("user_id", id(user_id));
                if let Some(g) = guild_id {
                    put("guild_id", id(g));
                }
                if let Some(c) = channel_id {
                    put("channel_id", id(c));
                }
            }
            UiEvent::ChannelMenuAction {
                entry,
                channel_id,
                guild_id,
            } => {
                put("entry", Val::Str(entry.into()));
                put("channel_id", id(channel_id));
                if let Some(g) = guild_id {
                    put("guild_id", id(g));
                }
            }
            UiEvent::ServerMenuAction { entry, guild_id } => {
                put("entry", Val::Str(entry.into()));
                put("guild_id", id(guild_id));
            }
            UiEvent::ChatBarAction { entry }
            | UiEvent::ServerListAction { entry }
            | UiEvent::SettingsPageAction { entry } => put("entry", Val::Str(entry.into())),
            UiEvent::ShortcutAction { entry, channel_id }
            | UiEvent::TitleBarAction { entry, channel_id } => {
                put("entry", Val::Str(entry.into()));
                if let Some(c) = channel_id {
                    put("channel_id", id(c));
                }
            }
            UiEvent::ModalField {
                modal,
                field,
                value,
            } => {
                put("modal", Val::Str(modal.into()));
                put("field", Val::Str(field.into()));
                put("value", Val::Str(value.into()));
            }
            UiEvent::ModalAction { modal, action } => {
                put("modal", Val::Str(modal.into()));
                put("action", Val::Str(action.into()));
            }
            UiEvent::ModalClosed { modal, reason } => {
                put("modal", Val::Str(modal.into()));
                put("reason", Val::Str(reason.name().into()));
            }
            UiEvent::MessageClick {
                message_id,
                count,
                ctrl,
                shift,
                backspace,
            } => {
                put("message_id", id(message_id));
                put("count", Val::Int(i64::from(count)));
                put("ctrl", Val::Bool(ctrl));
                put("shift", Val::Bool(shift));
                put("backspace", Val::Bool(backspace));
            }
            UiEvent::PlayerAction { action } => put("action", Val::Str(action.into())),
        }
        Val::Map(out)
    }

    /// The event back from its `name` and [`UiEvent::to_val`] form, e.g. a loader's `ui.event`.
    /// `None` for an unknown name or a payload that misses a field.
    pub fn from_val(name: &str, payload: &'a Val) -> Option<UiEvent<'a>> {
        let entry = || payload.get("entry")?.as_str();
        let id = |k: &str| payload.get(k)?.snowflake();
        let text = |k: &str| payload.get(k)?.as_str();
        match name {
            "menu_action" => Some(UiEvent::MenuAction {
                entry: entry()?,
                channel_id: id("channel_id")?,
                message_id: id("message_id")?,
            }),
            "user_menu_action" => Some(UiEvent::UserMenuAction {
                entry: entry()?,
                user_id: id("user_id")?,
                guild_id: id("guild_id"),
                channel_id: id("channel_id"),
            }),
            "channel_menu_action" => Some(UiEvent::ChannelMenuAction {
                entry: entry()?,
                channel_id: id("channel_id")?,
                guild_id: id("guild_id"),
            }),
            "server_menu_action" => Some(UiEvent::ServerMenuAction {
                entry: entry()?,
                guild_id: id("guild_id")?,
            }),
            "chat_bar_action" => Some(UiEvent::ChatBarAction { entry: entry()? }),
            "server_list_action" => Some(UiEvent::ServerListAction { entry: entry()? }),
            "settings_page_action" => Some(UiEvent::SettingsPageAction { entry: entry()? }),
            "shortcut_action" => Some(UiEvent::ShortcutAction {
                entry: entry()?,
                channel_id: id("channel_id"),
            }),
            "title_bar_action" => Some(UiEvent::TitleBarAction {
                entry: entry()?,
                channel_id: id("channel_id"),
            }),
            "modal_field" => Some(UiEvent::ModalField {
                modal: text("modal")?,
                field: text("field")?,
                value: text("value")?,
            }),
            "modal_action" => Some(UiEvent::ModalAction {
                modal: text("modal")?,
                action: text("action")?,
            }),
            "modal_closed" => Some(UiEvent::ModalClosed {
                modal: text("modal")?,
                reason: crate::CloseReason::from_name(text("reason")?)?,
            }),
            "message_click" => Some(UiEvent::MessageClick {
                message_id: id("message_id")?,
                count: u32::try_from(payload.get("count")?.as_i64()?).ok()?,
                ctrl: payload.get("ctrl")?.as_bool()?,
                shift: payload.get("shift")?.as_bool()?,
                backspace: payload.get("backspace")?.as_bool()?,
            }),
            "player_action" => Some(UiEvent::PlayerAction {
                action: text("action")?,
            }),
            _ => None,
        }
    }
}

/// [`Event`] without its data, for [`Plugin::wants`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventKind<'a> {
    RestRequest {
        method: &'a str,
        route: &'a str,
    },
    RestResponse {
        method: &'a str,
        route: &'a str,
    },
    Dispatch {
        name: &'a str,
    },
    Send {
        op: i64,
    },
    /// An [`Event::Ui`]; `name` is [`UiEvent::name`].
    Ui {
        name: &'a str,
    },
}

/// What a plugin decided about an event. A host that meets a verdict it does not know treats it
/// as [`Verdict::Pass`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Verdict {
    /// Not interested or nothing changed.
    Pass,
    /// The payload was changed in place; it must be re-encoded.
    Changed,
    /// Swallow the event: the other side never sees it. Stops the plugin chain.
    Drop,
    /// Answer a REST request locally with this status and optional JSON body. Stops the chain.
    Reply { status: u16, body: Option<Val> },
}

/// One of the client's own message commands, which [`Host::message_command`] asks it to run on a
/// message of the chat that is open (task 2.4.18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageCommand {
    /// "Reply": the message becomes the composer's pending reply.
    Reply,
    /// "Edit Message": the message opens in the inline editor. Only your own messages edit; the
    /// client decides.
    Edit,
}

/// Services the host gives a plugin. The only door to the outside world.
///
/// Methods with a default came after the first hosts; a host without one answers
/// `Err("Host::<name> is not supported by this host")` (or `None`, nothing, or the key for `t`).
/// Error texts are not a stable contract.
pub trait Host {
    /// This plugin's settings (its section of `config.toml`), e.g. `setting("emoji_size")`.
    fn setting(&self, key: &str) -> Option<Val>;
    /// Small per-plugin key/value store that survives restarts.
    fn kv_get(&self, key: &str) -> Option<Val>;
    fn kv_set(&mut self, key: &str, value: Val);
    /// The signed-in user's id, once the gateway READY has been seen.
    fn self_id(&self) -> Option<u64>;
    /// Every account this client is known to hold (the account switcher keeps several, each with
    /// its own gateway connection), `self_id` included. For a check that must hold whichever
    /// connection an event came from: "is this author one of my accounts".
    fn self_ids(&self) -> Vec<u64> {
        self.self_id().into_iter().collect()
    }
    /// The accounts the client windows show now (one per running client; the account switcher keeps
    /// the others signed in behind them). Empty while that is not known, and from a host that does
    /// not know it.
    fn shown_accounts(&self) -> Vec<u64> {
        Vec::new()
    }
    /// Desktop notification (rate-limited by the host).
    fn notify(&mut self, title: &str, body: &str);
    fn log(&mut self, message: &str);
    /// Queue a client → server gateway payload (for example a re-sent presence). The proxy sends
    /// the queue after the frame being handled, through the plugin chain's `Send` event; from a
    /// REST event or a [`TIMER_EVENT`] it goes to the connected gateway at once.
    fn emit_send(&mut self, op: i64, payload: Val);
    /// Custom emoji ids of a guild the user is in (empty when unknown).
    fn guild_emojis(&self, guild_id: u64) -> Vec<u64>;
    /// The guild a channel belongs to (`None` for DMs and unknown channels).
    fn channel_guild(&self, channel_id: u64) -> Option<u64>;
    /// HTTPS to an external service. Only hosts listed in the plugin's manifest are allowed.
    fn fetch(
        &mut self,
        method: &str,
        url: &str,
        body: Option<&Val>,
    ) -> Result<HostResponse, String> {
        let _ = (method, url, body);
        Err("Host::fetch is not supported by this host".into())
    }
    /// [`Host::fetch`] with extra request headers, e.g. `("Referer", "https://...")`. Same rules as
    /// `fetch` (manifest hosts only, HTTPS, no redirects, no Discord credentials or cookies); the
    /// host refuses hop-by-hop and credential headers (`Host`, `Authorization`, `Cookie`,
    /// `Proxy-*`, `Connection`, `Content-Length`, `Transfer-Encoding`, `TE`, `Upgrade`,
    /// `Keep-Alive`, `Trailer`). The default (a host without it) returns `Err`.
    fn fetch_with(
        &mut self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&Val>,
    ) -> Result<HostResponse, String> {
        let _ = (method, url, headers, body);
        Err("Host::fetch_with is not supported by this host".into())
    }
    /// A Discord API call on the user's behalf, through the host's shared rate limiter.
    fn rest(
        &mut self,
        method: &str,
        route: &str,
        body: Option<&Val>,
    ) -> Result<HostResponse, String> {
        let _ = (method, route, body);
        Err("Host::rest is not supported by this host".into())
    }
    /// A Discord API call with files, sent as `multipart/form-data` the way the client uploads
    /// attachments: `payload` becomes the `payload_json` part, each file a `files[n]` part. Same
    /// session, route rules and rate limits as [`Host::rest`].
    fn rest_files(
        &mut self,
        method: &str,
        route: &str,
        payload: Option<&Val>,
        files: &[FilePart],
    ) -> Result<HostResponse, String> {
        let _ = (method, route, payload, files);
        Err("Host::rest_files is not supported by this host".into())
    }
    /// Queue a server → client gateway payload (a whole frame such as `{"op":0,"t":"MESSAGE_CREATE",
    /// "d":{…}}`) that only this client sees, e.g. a local answer to a slash command. Sent right
    /// after the frame being handled; from a REST event it goes to the connected gateway at once.
    fn emit_dispatch(&mut self, payload: Val) {
        let _ = payload;
    }
    /// Whether the plugin with this id is switched on in the config (`None` for unknown ids).
    fn plugin_enabled(&self, id: &str) -> Option<bool> {
        let _ = id;
        None
    }
    /// Switch a plugin on or off in the config file; the proxy applies it within seconds.
    fn set_plugin_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
        let _ = (id, on);
        Err("Host::set_plugin_enabled is not supported by this host".into())
    }
    /// Write one of this plugin's own settings to the config file, as its settings tab would
    /// (a switch in the plugin's own window, e.g. PermissionsViewer's sort order). The value is
    /// one a setting may hold (a bool, number, string or list of them); `enabled` is not a
    /// setting. [`Host::setting`] reads the new value once the config is applied again (within
    /// seconds), so the plugin keeps what it wrote meanwhile.
    fn set_setting(&mut self, key: &str, value: Val) -> Result<(), String> {
        let _ = (key, value);
        Err("Host::set_setting is not supported by this host".into())
    }
    /// Turn the client's own streamer mode on or off, as its switch in Discord's settings would
    /// (StreamerModeOnStream). Only a host inside the client can do it: the loader on Phoenix,
    /// with the client's own setter, at its next frame. Not in the frozen WIT.
    fn set_streamer_mode(&mut self, on: bool) -> Result<(), String> {
        let _ = on;
        Err("Host::set_streamer_mode is not supported by this host".into())
    }
    /// Append one line to `data/plugins/<id>/<file>` (JSON lines logs). `file` is a bare file name.
    fn append_data(&mut self, file: &str, line: &str) -> Result<(), String> {
        let _ = (file, line);
        Err("Host::append_data is not supported by this host".into())
    }
    /// Keeps the file [`Host::append_data`] writes under `max_bytes`: a longer one loses its
    /// oldest lines, down to three quarters of that; `0` deletes it. The rewrite is atomic. Not in
    /// the frozen WIT.
    fn trim_data(&mut self, file: &str, max_bytes: u64) -> Result<(), String> {
        let _ = (file, max_bytes);
        Err("Host::trim_data is not supported by this host".into())
    }
    /// A string of this plugin's own bundle (`i18n/<lang>.ftl`) in the user's language, with
    /// `args` filled into its `{ $name }` placeholders. Lookup: the user's language, then English,
    /// then the key itself. The default returns the key, so a host without bundles still works.
    fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
        let _ = args;
        key.to_string()
    }
    /// Ask for a [`TIMER_EVENT`] dispatch carrying `tag` in about `after_ms` milliseconds, so a
    /// plugin can run delayed work (a pause between deletes, a heartbeat) without client traffic.
    ///
    /// When due, the host delivers `Event::Dispatch { name: TIMER_EVENT, payload:
    /// {"op":0,"t":"PHOECORD_TIMER","d":{"tag":<tag>}} }` to this plugin only, only while it is
    /// enabled, and only if its `wants(EventKind::Dispatch { name: TIMER_EVENT })` is true. Payloads
    /// it queues there (`emit_send`, `emit_dispatch`) go out at once.
    ///
    /// Rules: a delay under 50 ms is raised to 50 ms, more than 24 h is an `Err`, and at most 64
    /// timers may be pending per plugin (the 65th is an `Err`). Scheduling the same tag twice gives
    /// two timers. Timers live in memory only: a restart forgets them. The default (a host without
    /// timers) returns `Err`.
    fn schedule(&mut self, after_ms: u64, tag: &str) -> Result<(), String> {
        let _ = (after_ms, tag);
        Err("Host::schedule is not supported by this host".into())
    }
    /// [`Host::schedule`] for work that belongs to the event being handled: with several accounts
    /// the timer, and the REST calls it makes, are those of the account whose connection brought
    /// the event ([`Host::self_id`] is the same there). Added to v1 as an additive method; the
    /// default is `schedule`.
    fn schedule_as_event(&mut self, after_ms: u64, tag: &str) -> Result<(), String> {
        self.schedule(after_ms, tag)
    }
    /// Cancel every pending timer of this plugin with this `tag` (nothing pending: no-op).
    fn cancel_schedule(&mut self, tag: &str) {
        let _ = tag;
    }
    /// The raw query string (no leading `?`) of the REST call being handled, while a plugin
    /// handles its [`Event::RestRequest`] or [`Event::RestResponse`]; `None` for other events and
    /// for calls without one. [`Event`] routes never carry the query, so `wants` matches the
    /// path alone; a plugin that needs a parameter (`GET /gifs/search?q=…`) reads it here and
    /// decodes it with [`crate::route::query_pairs`]. The query can hold what the user typed, so
    /// do not log it. Added to v1 as an additive method; the default (a host without it) is `None`.
    fn request_query(&self) -> Option<String> {
        None
    }
    /// Show a modal over the client's window (task 2.3.12), as [`Modal`] describes it. The user's
    /// answer comes back as this plugin's [`UiEvent::ModalField`], [`UiEvent::ModalAction`] and
    /// [`UiEvent::ModalClosed`]. A modal with the id of one of this plugin's that is open replaces
    /// it. Only a host that draws the client's UI can show one (an in-process launch on Phoenix);
    /// any other answers `Err`, and so does a modal [`Modal::check`] refuses. Added to v1 as an
    /// additive method; the default (a host without it) returns `Err`.
    fn open_modal(&mut self, modal: Modal) -> Result<(), String> {
        let _ = modal;
        Err("Host::open_modal is not supported by this host".into())
    }
    /// Close this plugin's open modal `id` (nothing open under it: no-op). The plugin gets no
    /// [`UiEvent::ModalClosed`] for it.
    fn close_modal(&mut self, id: &str) {
        let _ = id;
    }
    /// Run one of the client's own [`MessageCommand`]s on the message `message_id` (task 2.4.18),
    /// as its context menu's entry does: "Reply" sets the composer's pending reply, "Edit
    /// Message" opens the editor. The client acts after the plugin's handler returns, on its own
    /// thread, and only for a message of a chat it shows; an `Ok` means the command was handed
    /// over, not that the client accepted it. Only a host that drives the client's UI (an
    /// in-process launch on Phoenix, on a build whose commands were found) can; any other
    /// answers `Err`. Added to v1 as an additive method; the default (a host without it) returns
    /// `Err`.
    fn message_command(&mut self, command: MessageCommand, message_id: u64) -> Result<(), String> {
        let _ = (command, message_id);
        Err("Host::message_command is not supported by this host".into())
    }
    /// Go to a channel or a message in the client, as a click on a link to it does:
    /// `https://discord.com/channels/<server or @me>/<channel>[/<message>]` (also `ptb.`,
    /// `canary.` and `discord://-/channels/…`); any other link is refused. It goes to the client
    /// and the account the event came from, and brings its window to the front, so call it for
    /// something the user did (a menu entry, a button), never on a gateway event. With several
    /// accounts signed in only the one on screen can go anywhere. An `Ok` means the link was
    /// handed over, not that the client had such a place. Windows only, with PhoeCord's loader in
    /// the client; any other host answers `Err`, and so does a plugin that calls it too often.
    /// Added to v1 as an additive method; not in the WIT; the default (a host without it) returns
    /// `Err`.
    fn open_link_in_client(&mut self, url: &str) -> Result<(), String> {
        let _ = url;
        Err("Host::open_link_in_client is not supported by this host".into())
    }
    /// Message `message_id` of `channel_id` as the client keeps it in its own cache (Phoenix's
    /// `store/<account>/cache.sqlite`, read-only), its JSON as Discord sends it; `None` when the
    /// client keeps no such message or the host cannot read its cache. MessageLogger takes a
    /// message deleted before PhoeCord saw it from there, as the reference mod does. Added to v1 as an
    /// additive method (MessageLogger as the reference mod's, 2026-12-13); not in the WIT; the default
    /// (a host without it) is `None`.
    fn phoenix_message(&self, channel_id: u64, message_id: u64) -> Option<Val> {
        let _ = (channel_id, message_id);
        None
    }
    /// Whether the host already caches a font pack for `slug`.
    /// Additive v1 method; not in the frozen WIT.
    fn font_cache_has(&self, slug: &str) -> bool {
        let _ = slug;
        false
    }
    /// Apply main and monospace font overrides (`None` clears that slot to the active theme).
    /// Additive v1 method; not in the frozen WIT.
    fn apply_fonts(&mut self, update: FontUpdate) -> Result<(), String> {
        let _ = update;
        Err("Host::apply_fonts is not supported by this host".into())
    }
    /// The FontLoader enable counter as the engine last published it: the number and
    /// whether it went on. The number rises on every toggle, so a plugin can tell a
    /// re-enable from a repeated `READY`. `(0, false)` by default.
    fn font_plugin_toggle(&self) -> (u64, bool) {
        (0, false)
    }
}

/// The host side of [`Host`] that only the plugin chain uses: plugins get `&mut dyn Host` and
/// cannot reach these. A host that does not scope per plugin implements it with no methods.
pub trait ChainHost: Host {
    /// Called by the plugin chain before each plugin runs, so the host can scope `setting`,
    /// `kv_*`, `log` and rate limits to it.
    fn begin_plugin(&mut self, id: &str) {
        let _ = id;
    }
    /// Called by the plugin chain right after `begin_plugin` with the hosts the plugin's manifest
    /// lists in `fetch`, so [`Host::fetch`] can check its allow-list.
    fn set_fetch_hosts(&mut self, hosts: &[String]) {
        let _ = hosts;
    }
}

/// Request headers [`Host::fetch_with`] refuses (lower-case; `proxy-` is a prefix).
pub const FETCH_REFUSED_HEADERS: &[&str] = &[
    "host",
    "authorization",
    "cookie",
    "connection",
    "content-length",
    "transfer-encoding",
    "te",
    "upgrade",
    "keep-alive",
    "trailer",
];

/// Whether [`Host::fetch_with`] refuses a request header name.
pub fn fetch_header_refused(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    n.starts_with("proxy-") || FETCH_REFUSED_HEADERS.contains(&n.as_str())
}

/// Whether a manifest `fetch` entry allows `host`. An entry is an exact host name, or
/// `*.example.com`, which matches exactly one more DNS label: `123.example.com`, but not
/// `example.com` nor `a.b.example.com`. Case does not matter.
pub fn fetch_host_matches(entry: &str, host: &str) -> bool {
    let (entry, host) = (entry.to_ascii_lowercase(), host.to_ascii_lowercase());
    match entry.strip_prefix("*.") {
        Some(base) => host
            .strip_suffix(base)
            .and_then(|label| label.strip_suffix('.'))
            .is_some_and(|label| !label.is_empty() && !label.contains('.') && !base.is_empty()),
        None => entry == host,
    }
}

/// An answer to [`Host::fetch`] or [`Host::rest`]. Built with [`HostResponse::new`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HostResponse {
    pub status: u16,
    /// The JSON body, if there was one and it parsed.
    pub body: Option<Val>,
    /// The body as text when it was not JSON (UTF-8, lossy), so plugins can read plain answers.
    pub text: Option<String>,
    /// Response headers that matter to plugins (lower-case names): `content-type`, `retry-after`,
    /// `x-ratelimit-*`, `link`, `location`. Never cookies.
    pub headers: Vec<(String, String)>,
    /// The raw body when it was not JSON, e.g. an image a plugin fetched. `None` for JSON and empty
    /// bodies.
    pub bytes: Option<Vec<u8>>,
}

impl HostResponse {
    /// An answer with this status and no body, text, headers or bytes.
    pub fn new(status: u16) -> HostResponse {
        HostResponse {
            status,
            body: None,
            text: None,
            headers: Vec::new(),
            bytes: None,
        }
    }
}

/// One file for [`Host::rest_files`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePart {
    /// The file name Discord shows, e.g. `petpet.gif`.
    pub filename: String,
    /// MIME type, e.g. `image/gif`.
    pub content_type: String,
    pub data: Vec<u8>,
}

/// A plugin, native or behind the WASM runtime.
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> &Manifest;
    /// Cheap pre-filter so the proxy can skip decoding traffic nobody wants.
    fn wants(&self, event: &EventKind) -> bool;
    /// Whether the plugin may want any gateway event. The proxy decodes the gateway only when some
    /// enabled plugin says yes; `wants` then filters each frame. Default: no.
    fn wants_gateway(&self) -> bool {
        false
    }
    /// The label key menu entry `entry` shows now, for a label that follows the plugin's state.
    /// Asked each time the entries are listed. Default: `None`, the key [`MenuEntry`] declares.
    fn menu_label(&self, _entry: &str) -> Option<&'static str> {
        None
    }
    /// Whether [`Plugin::on_event`] will wait for the network (`Host::rest`) with this request or
    /// answer. Asked only where such an event has to move to a thread that may wait (Android: the
    /// client's own thread brings the answer); then `on_event` gets it there. Changes nothing the
    /// client or Discord sees. Default: no.
    fn waits(&self, _host: &mut dyn Host, _event: &Event<'_>) -> bool {
        false
    }
    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that implements only the required methods.
    struct Bare;

    impl Host for Bare {
        fn setting(&self, _: &str) -> Option<Val> {
            None
        }
        fn kv_get(&self, _: &str) -> Option<Val> {
            None
        }
        fn kv_set(&mut self, _: &str, _: Val) {}
        fn self_id(&self) -> Option<u64> {
            None
        }
        fn notify(&mut self, _: &str, _: &str) {}
        fn log(&mut self, _: &str) {}
        fn emit_send(&mut self, _: i64, _: Val) {}
        fn guild_emojis(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn channel_guild(&self, _: u64) -> Option<u64> {
            None
        }
    }

    #[test]
    fn fetch_patterns_match_exactly_one_more_label() {
        let p = "*.discordsays.com";
        assert!(fetch_host_matches(p, "123.discordsays.com"));
        assert!(fetch_host_matches(p, "ABC.DiscordSays.com"));
        assert!(!fetch_host_matches(p, "discordsays.com"));
        assert!(!fetch_host_matches(p, ".discordsays.com"));
        assert!(!fetch_host_matches(p, "a.b.discordsays.com"));
        assert!(!fetch_host_matches(p, "evildiscordsays.com"));
        assert!(!fetch_host_matches(p, "123.discordsays.com.evil.example"));
        assert!(fetch_host_matches("api.example.com", "API.example.com"));
        assert!(!fetch_host_matches("api.example.com", "x.api.example.com"));
        assert!(!fetch_host_matches("*.", "a."));
    }

    #[test]
    fn fetch_with_refuses_credential_and_hop_by_hop_headers() {
        for n in [
            "Host",
            "authorization",
            "Cookie",
            "Proxy-Authorization",
            "proxy-x",
            "TE",
            "Content-Length",
        ] {
            assert!(fetch_header_refused(n), "{n}");
        }
        for n in [
            "Referer",
            "X-Auth-Token",
            "Content-Type",
            "X-Discord-Quest-ID",
        ] {
            assert!(!fetch_header_refused(n), "{n}");
        }
        let mut h = Bare;
        assert!(
            h.fetch_with("GET", "https://x.example/", &[], None)
                .is_err()
        );
    }

    #[test]
    fn timers_are_refused_by_a_host_without_them() {
        let mut h = Bare;
        assert_eq!(
            h.schedule(1000, "tick"),
            Err("Host::schedule is not supported by this host".to_string())
        );
        h.cancel_schedule("tick");
        assert_eq!(TIMER_EVENT, "PHOECORD_TIMER");
    }

    #[test]
    fn ui_events_round_trip_through_their_val_form() {
        let ev = UiEvent::MenuAction {
            entry: "copy_raw",
            channel_id: 1,
            message_id: 1_234_567_890_123_456_789,
        };
        assert_eq!(ev.name(), "menu_action");
        let val = ev.to_val();
        assert_eq!(val.str_at(&["message_id"]), Some("1234567890123456789"));
        assert_eq!(UiEvent::from_val("menu_action", &val), Some(ev));
        assert_eq!(UiEvent::from_val("settings_render", &val), None);
        let missing = Val::Map(vec![(Val::Str("entry".into()), Val::Str("x".into()))]);
        assert_eq!(UiEvent::from_val("menu_action", &missing), None);
        assert_eq!(
            Event::Ui(ev).kind(),
            EventKind::Ui {
                name: "menu_action"
            }
        );
        assert_eq!(LOCAL_DELETE_EVENT, "PHOECORD_LOCAL_DELETE");
    }

    #[test]
    fn the_other_menus_round_trip_with_their_optional_ids() {
        let events = [
            UiEvent::UserMenuAction {
                entry: "copy_avatar",
                user_id: 7,
                guild_id: Some(10),
                channel_id: None,
            },
            UiEvent::UserMenuAction {
                entry: "copy_avatar",
                user_id: 7,
                guild_id: None,
                channel_id: Some(11),
            },
            UiEvent::ChannelMenuAction {
                entry: "e",
                channel_id: 11,
                guild_id: Some(10),
            },
            UiEvent::ServerMenuAction {
                entry: "e",
                guild_id: 10,
            },
            UiEvent::MessageClick {
                message_id: 5,
                count: 2,
                ctrl: false,
                shift: true,
                backspace: false,
            },
            UiEvent::PlayerAction { action: "toggle" },
            UiEvent::ChatBarAction { entry: "e" },
            UiEvent::ShortcutAction {
                entry: "ctrl_up",
                channel_id: Some(30),
            },
            UiEvent::ShortcutAction {
                entry: "ctrl_down",
                channel_id: None,
            },
            UiEvent::ServerListAction { entry: "rail" },
            UiEvent::TitleBarAction {
                entry: "panel",
                channel_id: Some(9),
            },
            UiEvent::TitleBarAction {
                entry: "panel",
                channel_id: None,
            },
        ];
        for ev in events {
            let val = ev.to_val();
            assert_eq!(
                UiEvent::from_val(ev.name(), &val),
                Some(ev),
                "{}",
                ev.name()
            );
        }
        let user = events[0].to_val();
        assert_eq!(user.str_at(&["guild_id"]), Some("10"));
        assert_eq!(user.get("channel_id"), None, "absent, not null");
        assert_eq!(events[2].menu_entry(), Some(("e", MenuKind::Channel)));
        assert_eq!(events[6].menu_entry(), Some(("e", MenuKind::ChatBar)));
        assert_eq!(MenuKind::from_name("chat_bar"), Some(MenuKind::ChatBar));
        assert_eq!(
            events[7].menu_entry(),
            Some(("ctrl_up", MenuKind::Shortcut))
        );
        assert_eq!(events[8].to_val().get("channel_id"), None);
        assert_eq!(MenuKind::from_name("shortcut"), Some(MenuKind::Shortcut));
        assert_eq!(events[9].menu_entry(), Some(("rail", MenuKind::ServerList)));
        assert_eq!(
            MenuKind::from_name("server_list"),
            Some(MenuKind::ServerList)
        );
        assert_eq!(events[10].menu_entry(), Some(("panel", MenuKind::TitleBar)));
        assert_eq!(events[11].to_val().get("channel_id"), None);
        assert_eq!(MenuKind::from_name("title_bar"), Some(MenuKind::TitleBar));
        assert_eq!(
            MenuEntry::new("a", "b").in_menu(MenuKind::User).menu,
            MenuKind::User
        );
        assert_eq!(MenuEntry::new("a", "b").menu, MenuKind::Message);
        assert_eq!(MenuEntry::new("a", "b").when, MenuWhen::Always);
        assert_eq!(
            MenuEntry::new("a", "b").when(MenuWhen::OwnMessage).when,
            MenuWhen::OwnMessage
        );
        for w in MenuWhen::ALL {
            assert_eq!(MenuWhen::from_name(w.name()), Some(w));
        }
        assert_eq!(MenuWhen::from_name("nope"), None);
        for k in MenuKind::ALL {
            assert_eq!(MenuKind::from_name(k.name()), Some(k));
        }
    }

    #[test]
    fn the_modal_events_round_trip_and_are_no_menu_clicks() {
        let events = [
            UiEvent::ModalField {
                modal: "m",
                field: "note",
                value: "hi",
            },
            UiEvent::ModalAction {
                modal: "m",
                action: "ok",
            },
            UiEvent::ModalClosed {
                modal: "m",
                reason: crate::CloseReason::Outside,
            },
        ];
        for ev in events {
            let val = ev.to_val();
            assert_eq!(
                UiEvent::from_val(ev.name(), &val),
                Some(ev),
                "{}",
                ev.name()
            );
            assert_eq!(ev.menu_entry(), None);
        }
        assert_eq!(events[2].to_val().str_at(&["reason"]), Some("outside"));
        let odd = Val::Map(vec![
            (Val::Str("modal".into()), Val::Str("m".into())),
            (Val::Str("reason".into()), Val::Str("timeout".into())),
        ]);
        assert_eq!(UiEvent::from_val("modal_closed", &odd), None);
    }

    #[test]
    fn a_host_without_modals_says_so() {
        let mut h = Bare;
        assert_eq!(
            h.open_modal(Modal::new("m", "t")),
            Err("Host::open_modal is not supported by this host".to_string())
        );
        h.close_modal("m");
    }

    #[test]
    fn every_event_knows_its_kind() {
        let mut v = Val::Null;
        let ev = Event::RestRequest {
            method: "GET",
            route: "/a",
            body: None,
        };
        assert_eq!(
            ev.kind(),
            EventKind::RestRequest {
                method: "GET",
                route: "/a"
            }
        );
        let ev = Event::Send {
            op: 3,
            payload: &mut v,
        };
        assert_eq!(ev.kind(), EventKind::Send { op: 3 });
    }

    #[test]
    fn constructors_fill_the_defaults() {
        let m = Manifest::new("p", "P", "1.0.0", "d");
        assert_eq!(m.api, API_VERSION);
        assert_eq!(m.layers, vec![Layer::Network]);
        assert!(m.authors.is_empty() && m.fetch.is_empty() && m.menu.is_empty());
        assert!(m.vencord.is_none());
        let r = HostResponse::new(204);
        assert_eq!(r.status, 204);
        assert!(r.body.is_none() && r.text.is_none() && r.bytes.is_none() && r.headers.is_empty());
        assert_eq!(MenuEntry::new("a", "b").label, "b");
    }

    #[test]
    fn a_host_without_the_newer_methods_says_so() {
        let mut h = Bare;
        let msg = |name: &str| Err(format!("Host::{name} is not supported by this host"));
        assert_eq!(h.fetch("GET", "https://x/", None).map(|_| ()), msg("fetch"));
        assert_eq!(h.rest("GET", "/x", None).map(|_| ()), msg("rest"));
        assert_eq!(h.append_data("f", "l"), msg("append_data"));
        assert_eq!(h.trim_data("f", 0), msg("trim_data"));
        assert_eq!(h.set_plugin_enabled("p", true), msg("set_plugin_enabled"));
        assert_eq!(h.set_streamer_mode(true), msg("set_streamer_mode"));
        assert_eq!(
            h.message_command(MessageCommand::Edit, 1),
            msg("message_command")
        );
        assert_eq!(
            h.open_link_in_client("https://discord.com/channels/1/2"),
            msg("open_link_in_client")
        );
        assert_eq!(h.request_query(), None);
        assert_eq!(h.t("key", &[]), "key");
    }

    #[test]
    fn setting_specs_check_their_default_against_the_kind() {
        let ok = [
            SettingSpec::new("on", SettingKind::Bool, Val::Bool(true), "s-on"),
            SettingSpec::new("n", SettingKind::Number, Val::Int(3), "s-n"),
            SettingSpec::new("t", SettingKind::Text, Val::Str(String::new()), "s-t"),
            SettingSpec::new("l", SettingKind::List, Val::List(vec![]), "s-l"),
            SettingSpec::choice(
                "c",
                vec![Val::Str("a".into()), Val::Int(2)],
                Val::Int(2),
                "s-c",
            ),
        ];
        for spec in &ok {
            assert_eq!(spec.problem(), None, "{spec:?}");
            assert_eq!(SettingKind::from_name(spec.kind.name()), Some(spec.kind));
        }
        let bad = [
            SettingSpec::new("on", SettingKind::Bool, Val::Str("yes".into()), "s-on"),
            SettingSpec::new("n", SettingKind::Number, Val::Bool(true), "s-n"),
            SettingSpec::new("l", SettingKind::List, Val::List(vec![Val::Int(1)]), "s-l"),
            SettingSpec::new("", SettingKind::Bool, Val::Bool(true), "s"),
            SettingSpec::new("k", SettingKind::Bool, Val::Bool(true), " "),
            SettingSpec::choice("c", vec![Val::Int(1), Val::Int(2)], Val::Int(3), "s-c"),
            SettingSpec::choice("c", vec![], Val::Int(1), "s-c"),
            SettingSpec::choice("c", vec![Val::Int(1), Val::Int(1)], Val::Int(1), "s-c"),
            SettingSpec {
                options: vec![Val::Str("x".into())],
                ..SettingSpec::new("t", SettingKind::Text, Val::Str("x".into()), "s-t")
            },
        ];
        for spec in &bad {
            assert!(spec.problem().is_some(), "{spec:?}");
        }
        let ranged =
            SettingSpec::new("n", SettingKind::Number, Val::Int(1), "s-n").ranged(1.0, 4.0);
        assert!(ranged.problem().is_none());
        assert_eq!(ranged.clamped(&Val::Int(99)), Val::Int(4));
        assert_eq!(ranged.clamped(&Val::Int(-3)), Val::Int(1));
        assert_eq!(ranged.clamped(&Val::Float(2.5)), Val::Float(2.5));
        assert_eq!(ranged.clamped(&Val::Float(9.5)), Val::Int(4));
        assert_eq!(ranged.clamped(&Val::Int(3)), Val::Int(3));
        assert!(
            SettingSpec::new("n", SettingKind::Number, Val::Int(1), "s")
                .ranged(5.0, 1.0)
                .problem()
                .is_some()
        );
        assert!(
            SettingSpec::new("b", SettingKind::Bool, Val::Bool(true), "s")
                .ranged(0.0, 1.0)
                .problem()
                .is_some()
        );
        assert_eq!(SettingKind::from_name("slider"), None);
        assert!(Manifest::new("p", "P", "0", "").settings.is_empty());
    }

    #[test]
    fn frame_scripts_are_checked() {
        let specs = [
            SettingSpec::new("on", SettingKind::Bool, Val::Bool(true), "s-on"),
            SettingSpec::new("n", SettingKind::Number, Val::Int(10), "s-n"),
            SettingSpec::new("t", SettingKind::Text, Val::Str(String::new()), "s-t"),
        ];
        let ok = FrameScript::new("https://www.youtube.com", "/embed/", "go();")
            .with_settings(["on", "n"]);
        assert_eq!(ok.problem(&specs), None);
        assert!(Manifest::new("p", "P", "0", "").frames.is_empty());
        let bad = [
            FrameScript::new("http://www.youtube.com", "/", "x"),
            FrameScript::new("https://www.youtube.com:443", "/", "x"),
            FrameScript::new("https://WWW.youtube.com", "/", "x"),
            FrameScript::new("https://", "/", "x"),
            FrameScript::new("https://a..b", "/", "x"),
            FrameScript::new("https://-a.b", "/", "x"),
            FrameScript::new("https://a.b/", "/", "x"),
            FrameScript::new("https://a.b", "embed/", "x"),
            FrameScript::new("https://a.b", "/e\"", "x"),
            FrameScript::new("https://a.b", "/", " "),
            FrameScript::new("https://a.b", "/", "x").with_settings(["t"]),
            FrameScript::new("https://a.b", "/", "x").with_settings(["gone"]),
            FrameScript::new("https://a.b", "/", "x").with_settings(["on", "on"]),
        ];
        for f in &bad {
            assert!(f.problem(&specs).is_some(), "{f:?}");
        }
    }
}
