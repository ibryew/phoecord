//! PinDMs: pinned DMs at the top of the DM list, in categories (Vencord: PinDMs).
//!
//! Adapted from Vencord `src/plugins/pinDms/index.tsx`, `data.ts`, `contextMenus.tsx` and
//! `components/CreateCategoryModal.tsx` (GPL-3.0-or-later, Copyright (c) 2022-2024 Vendicated
//! and contributors; authors Ven, Aria). Vencord groups pinned DM channels into categories the
//! user makes (name, colour, collapsed or not; [`categories`]), offers "Pin DMs" in a DM's
//! context menu ("Add Category", one line per category, or "Unpin DM") and draws each category as
//! a section above the other DMs, its header collapsing it on a click and its menu editing,
//! moving and deleting it.
//!
//! Here the plugin keeps the categories in [`shared_pins`] (and in its key/value store under
//! [`KV_CATEGORIES`], so they survive a restart). The flat list of before ([`KV_PINNED`], and
//! Vencord's older `pinnedDMs` setting) becomes one category "Pinned" the first time
//! ([`categories::migrate`]); the flat list is still written beside the categories, so an older
//! PhoeCord keeps the pins.
//!
//! **The menu.** Vencord's "Pin DMs" submenu in the DM's user menu ([`menu_lines`], the one place
//! that decides it): "New category", then one line per category, the first [`MENU_CATEGORIES`];
//! on a pinned DM "Unpin DM" and "Edit category"; both end with "Edit categories". Every label
//! starts with "Pin DMs ›": where the client's build lets the loader make a submenu row, the lines
//! are the items of one "Pin DMs" submenu (the loader groups labels by that prefix); elsewhere
//! they are flat in the menu, with only the first [`FLAT_CATEGORIES`] categories, since Phoenix's
//! menu does not scroll. A menu opened on a server shows none. "New category" pins the DM into a new
//! category "Pin Category N" at once and opens Vencord's dialog as a modal (name, colour; Save,
//! Move up, Move down, Delete); where the host has no modals the category keeps its default name.
//!
//! **The list.** The loader (task 2.3.19) moves the pinned DMs to the top of the DM list, category
//! by category ([`order`]), and draws each category's header above its first listed DM (the
//! name in its colour, an edit mark and a chevron; a click on the header collapses or opens it,
//! one on the mark opens the dialog) and leaves the DMs of a collapsed category out
//! ([`Pins::row`]). Those clicks come back as the menu entries [`MENU_COLLAPSE`],
//! [`MENU_EXPAND`] and the edit entry, which the menu never shows.
//!
//! **A pinned DM the client does not list (P.5).** A DM that was closed is not in `READY`, and
//! an id the list hook adds for it draws an empty row, since the client holds no such channel
//! (2.3.19's live runs). So the plugin keeps the recipient of each pinned DM ([`KV_SAVED`], from
//! `READY`'s `private_channels` and `users`, the DMs `READY_SUPPLEMENTAL` adds to them
//! (`lazy_private_channels`), `CHANNEL_CREATE` and the pin itself) and, after a
//! `READY` that lacks one, sends the client a `CHANNEL_CREATE` of that DM of its own
//! ([`channel_create`]), as the gateway does when a DM is opened. Only the client is told:
//! nothing is sent to Discord, so the DM stays closed for the account and on other clients. Its
//! last message is not known, so it sorts as an old DM until one comes; the loader still puts it
//! with the pinned ones. Through the proxy's gateway path; not run on Phoenix (2.5.1).
//!
//! **Group chats (#1584).** A group is pinned like a DM: every pin is a channel, and the list,
//! the headers and the categories only know channels. A group's menu names no user, so its click
//! comes with the user id 0 and the group's channel. Which pins are groups is kept in
//! [`KV_GROUPS`], since a group differs in one thing: one the account has left must not come
//! back, so its pin goes away. Leaving is seen as the gateway's `CHANNEL_DELETE` of the group (the
//! one of a DM only closes it: that pin stays). One left while PhoeCord was off is missing from
//! `READY`, and Discord is then asked (`GET /channels/{id}`): only its "no" takes the pin away, so a
//! list that came short loses none. A group another account of yours is still in stays pinned.
//!
//! **Several accounts.** Each pin belongs to the accounts that have the DM ([`KV_OWNERS`]): the
//! ones whose `READY` or `CHANNEL_CREATE` held it, or whose menu pinned it. Only an owner gets a
//! closed DM back; before 1.4.4 every account did, so one account's DMs appeared in another's
//! list. A pin of before with no owner yet is given to the first `READY` that holds its DM; a
//! closed one is asked about once per account (`GET /channels/{id}`, a few seconds after `READY`)
//! and brought back for the account that may read it. The categories themselves, with their names
//! and order, are common to all accounts, in the same keys as before; the list shows only the
//! ones with a DM the shown account lists.

pub mod categories;

use crate::state::{dispatch_data, private_channels, recipient_ids};
use categories::Category;
use phoecord_core::{
    ButtonTone, CloseReason, Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal,
    ModalButton, ModalItem, Plugin, TIMER_EVENT, UiEvent, Val, Verdict,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub const PLUGIN_ID: &str = "pin_dms";
/// "Pin DMs › New category".
const MENU_NEW: &str = "pin_dm_new";
/// "Pin DMs › <name>": this prefix and the category's index.
const MENU_TO: &str = "pin_dm_to_";
const MENU_UNPIN: &str = "unpin_dm";
pub const MENU_EDIT: &str = "edit_category";
/// "Pin DMs › Edit categories": the list of all categories, empty ones too.
const MENU_MANAGE: &str = "manage_categories";
/// A click on a category's header in the DM list: collapse it. Never shown in a menu.
pub const MENU_COLLAPSE: &str = "collapse_category";
/// A click on a collapsed category's header: open it. Never shown in a menu.
pub const MENU_EXPAND: &str = "expand_category";
/// How many categories the DM menu's "Pin DMs" submenu offers a line of ("Pin DMs › <name>"):
/// with "New category" and "Edit categories", 17 items, which fit the window.
pub const MENU_CATEGORIES: usize = 15;
/// How many of them a flat menu offers (a build where the loader makes no submenu): Phoenix's
/// menu does not scroll, so a longer one runs off the window.
pub const FLAT_CATEGORIES: usize = 5;
/// The key/value store's key of the categories ([`categories::categories_value`]).
pub const KV_CATEGORIES: &str = "categories";
/// The store's key of the pinned channels as one list of ids (strings): before the categories,
/// and still written beside them.
pub const KV_PINNED: &str = "pinned";
/// The store's key of each user's one-to-one DM, a list of `"user:channel"`: the loader's menu
/// reads it to tell "Pin DM" from "Unpin DM".
pub const KV_DMS: &str = "dms";
/// The store's key of the recipient of each pinned DM, a map of channel id to the user as the
/// gateway gives it (P.5).
pub const KV_SAVED: &str = "pinned_recipients";
/// The store's key of whose each pinned DM is: a map of channel id to a map of account id to
/// whether the account has that DM.
pub const KV_OWNERS: &str = "owners";
/// The store's key of the pinned channels that are group chats, a list of ids (strings).
pub const KV_GROUPS: &str = "pinned_groups";
/// Discord's channel types of a one-to-one DM and of a group chat.
const ONE_TO_ONE: i64 = 1;
const GROUP: i64 = 3;
/// The timer that asks whose the closed pins of before are, how long after `READY` and between
/// rounds, and how many are asked about in one (the host allows 5 requests in 5 s).
const OWNERS_TAG: &str = "pin_dms_owners";
const OWNERS_MS: u64 = 6_000;
const OWNERS_AT_ONCE: usize = 4;
/// What of a recipient is kept: the fields a DM's row draws from.
const USER_FIELDS: &[&str] = &[
    "id",
    "username",
    "global_name",
    "discriminator",
    "avatar",
    "avatar_decoration_data",
    "public_flags",
    "bot",
];
/// Vencord's older setting: the pinned channel ids, comma separated.
pub const SETTING_PINNED: &str = "pinnedDMs";
/// Whether the loader draws the categories' headers and collapses them (read at start).
pub const SETTING_HEADERS: &str = "categoryHeaders";
/// The most channels pinned.
const MAX_PINNED: usize = categories::MAX_PINNED;
/// The most one-to-one DMs remembered.
const MAX_DMS: usize = 5000;
/// The category dialog.
const DIALOG: &str = "category";
/// The list of all categories, each with a button that opens its dialog.
const LIST: &str = "categories";
/// A list button's id: this prefix and the category's index.
const LIST_EDIT: &str = "edit_";
/// The most categories the list has a button for.
const LIST_MAX: usize = 12;
const FIELD_NAME: &str = "name";
const FIELD_COLOR: &str = "color";
/// The dialog's colour boxes ([`ModalItem::Swatches`]): a click comes back as `swatch:i`.
const SWATCH: &str = "swatch";
const SAVE: &str = "save";
const UP: &str = "up";
const DOWN: &str = "down";
const DELETE: &str = "delete";
const CANCEL: &str = "cancel";

/// One line PinDMs adds to a DM's menu, or a click on a header that comes back as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// "Pin DMs › New category" (Vencord's "Add Category").
    New,
    /// "Pin DMs › <name>": into the category at this index.
    To(usize),
    /// "Pin DMs › Unpin DM".
    Unpin,
    /// "Pin DMs › Edit category": the dialog of the DM's category (Vencord's header menu).
    Edit,
    /// "Pin DMs › Edit categories": every category in a list, so one with no DM (no header, no
    /// pinned DM's menu) can still be renamed, moved or deleted.
    Manage,
    /// A header click: collapse the category of the channel.
    Collapse,
    /// A header click: open it again.
    Expand,
}

impl Line {
    /// The menu entry's id.
    pub fn entry(self) -> String {
        match self {
            Line::New => MENU_NEW.into(),
            Line::To(i) => format!("{MENU_TO}{i}"),
            Line::Unpin => MENU_UNPIN.into(),
            Line::Edit => MENU_EDIT.into(),
            Line::Manage => MENU_MANAGE.into(),
            Line::Collapse => MENU_COLLAPSE.into(),
            Line::Expand => MENU_EXPAND.into(),
        }
    }

    /// The line of a menu entry's id.
    pub fn of(entry: &str) -> Option<Line> {
        Some(match entry {
            MENU_NEW => Line::New,
            MENU_UNPIN => Line::Unpin,
            MENU_EDIT => Line::Edit,
            MENU_MANAGE => Line::Manage,
            MENU_COLLAPSE => Line::Collapse,
            MENU_EXPAND => Line::Expand,
            _ => {
                let i: usize = entry.strip_prefix(MENU_TO)?.parse().ok()?;
                (i < MENU_CATEGORIES).then_some(Line::To(i))?
            }
        })
    }
}

/// The lines of a DM's menu, in order: Vencord's "Pin DMs" submenu. On a DM not pinned (or not
/// known: the click looks it up), "New category" and one line per category, the first
/// `categories` (at most [`MENU_CATEGORIES`]; the rest are reached by moving them up in the
/// dialog); on a pinned one "Unpin DM" and "Edit category"; both end with "Edit categories".
pub fn menu_lines(cats: &[Category], channel: Option<u64>, categories: usize) -> Vec<Line> {
    if channel.is_some_and(|c| categories::is_pinned(cats, c)) {
        return vec![Line::Unpin, Line::Edit, Line::Manage];
    }
    let mut lines = vec![Line::New];
    lines.extend((0..cats.len().min(categories.min(MENU_CATEGORIES))).map(Line::To));
    lines.push(Line::Manage);
    lines
}

/// How a DM's row is drawn ([`Pins::row`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Its category's index.
    pub index: usize,
    /// The category's header goes above this row: the first of its listed DMs.
    pub header: Option<Header>,
    /// The category is collapsed: the row is left out (its header still shows).
    pub hidden: bool,
}

/// A category's header in the DM list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    /// `0xRRGGBB`.
    pub color: u32,
    pub collapsed: bool,
}

#[derive(Default)]
struct State {
    loaded: bool,
    cats: Vec<Category>,
    version: u64,
}

/// The pinned DM channels, in their categories.
#[derive(Default)]
pub struct Pins {
    state: Mutex<State>,
    /// The one-to-one DMs of each user, one per account of yours that has one, the newest seen
    /// last, from `READY` and `CHANNEL_CREATE`: Phoenix 0.1.0.2498's user menu gives the user but
    /// no channel. In the loader the read-only engine fills it, so the menu hook can tell which
    /// entry to show.
    dms: Mutex<HashMap<u64, Vec<Dm>>>,
    /// The channels the DM list holds, as the list hook last saw it (`None`: not seen, every pin
    /// counts as listed).
    listed: Mutex<Option<HashSet<u64>>>,
    /// The categories as a click applied here left them ([`Pins::click_now`]), and until when a
    /// store read that does not show them yet is skipped ([`HOLD`]).
    hold: Mutex<Option<(Vec<Category>, Instant)>>,
}

/// A one-to-one DM and the account of yours it is on; `None` where that is not known (the store's
/// [`KV_DMS`] does not say).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dm {
    account: Option<u64>,
    channel: u64,
}

/// How long a click applied in the loader wins over a store that does not show it yet. Through
/// the proxy the plugin writes the store a moment after the click; the loader's reads in between
/// (every 100 ms after a click) put the old categories back, so an opened category showed only
/// its header's DM until the write landed, seconds later (live, Stable 2.0.101321, 2026-12-13).
pub const HOLD: Duration = Duration::from_secs(10);

/// What a store read did ([`Pins::refresh`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refreshed {
    /// The store's categories were taken (or matched).
    Took,
    /// The store does not show a click applied here yet: kept the click's.
    KeptClick,
    /// A click's categories never showed in the store within [`HOLD`]: the store's taken.
    ClickExpired,
    /// The store holds no categories.
    Nothing,
}

impl Pins {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pinned channels, category by category, each in pin order.
    pub fn pinned(&self) -> Vec<u64> {
        categories::flatten(&self.lock().cats)
    }

    /// The categories, in order.
    pub fn categories(&self) -> Vec<Category> {
        self.lock().cats.clone()
    }

    fn dms(&self) -> MutexGuard<'_, HashMap<u64, Vec<Dm>>> {
        self.dms.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn see_dm(&self, account: Option<u64>, user: u64, channel: u64) {
        let mut dms = self.dms();
        if dms.len() >= MAX_DMS && !dms.contains_key(&user) {
            return;
        }
        let seen = dms.entry(user).or_default();
        let known = seen.iter().position(|dm| dm.channel == channel);
        let before = known.map(|i| seen.remove(i));
        let account = account.or_else(|| before?.account);
        // A DM is for good: an account has one with a user.
        seen.retain(|dm| account.is_none() || dm.account != account);
        seen.push(Dm { account, channel });
    }

    /// Takes the store's DMs ([`KV_DMS`]) too: the loader's own engine may not have seen them.
    pub fn refresh_dms(&self, kv: Option<Val>) {
        for item in kv.as_ref().map(Val::as_list).unwrap_or_default() {
            let ids = item.as_str().and_then(|s| s.split_once(':'));
            if let Some((Ok(user), Ok(channel))) = ids.map(|(u, c)| (u.parse(), c.parse())) {
                self.see_dm(None, user, channel);
            }
        }
    }

    fn dms_value(&self) -> Val {
        let mut dms: Vec<(u64, u64)> = (self.dms().iter())
            .flat_map(|(&user, seen)| seen.iter().map(move |dm| (user, dm.channel)))
            .collect();
        dms.sort_unstable();
        Val::List(
            dms.iter()
                .map(|(u, c)| Val::Str(format!("{u}:{c}")))
                .collect(),
        )
    }

    /// Changes the categories with `change`, which says whether it changed them. Whether it did.
    pub fn update(&self, change: impl FnOnce(&mut Vec<Category>) -> bool) -> bool {
        let mut state = self.lock();
        state.loaded = true;
        let changed = change(&mut state.cats);
        if changed {
            state.version += 1;
        }
        changed
    }

    /// Applies `line` to `channel` where that needs nothing but the categories: pin into a
    /// category, unpin, collapse, open. "New category" and "Edit category" are the plugin's
    /// ([`PinDms`]): the one names the category in the user's language, the other opens a dialog.
    fn apply(&self, line: Line, channel: u64) -> bool {
        self.update(|cats| match line {
            Line::To(i) => categories::pin_to(cats, i, channel),
            Line::Unpin => categories::unpin(cats, channel),
            Line::Collapse => categories::set_collapsed(cats, channel, true),
            Line::Expand => categories::set_collapsed(cats, channel, false),
            Line::New | Line::Edit | Line::Manage => false,
        })
    }

    /// A click in the user menu or on a header, applied in the loader at once so the list can be
    /// drawn again before the plugin (in the proxy) has written the store. Every change here is
    /// idempotent: in an in-process launch the plugin shares this model and applies the same
    /// click again. Whether the pins changed.
    pub fn click_now(
        &self,
        entry: &str,
        user: u64,
        guild: Option<u64>,
        channel: Option<u64>,
    ) -> bool {
        let Some(line) = Line::of(entry) else {
            return false;
        };
        let Some(channel) = channel.or_else(|| self.dm_of(user)) else {
            return false;
        };
        let changed = guild.is_none() && self.apply(line, channel);
        if changed {
            self.hold_until(Instant::now() + HOLD);
        }
        changed
    }

    fn hold(&self) -> MutexGuard<'_, Option<(Vec<Category>, Instant)>> {
        self.hold.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the current categories over store reads that differ, until `until`.
    fn hold_until(&self, until: Instant) {
        let cats = self.lock().cats.clone();
        *self.hold() = Some((cats, until));
    }

    /// The one-to-one DM with `user`, if one was seen: of several (each account of yours has its
    /// own) the one the shown DM list holds, else the newest seen.
    pub fn dm_of(&self, user: u64) -> Option<u64> {
        let seen = self.dms().get(&user).cloned()?;
        let listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        let shown = |dm: &&Dm| listed.as_ref().is_some_and(|l| l.contains(&dm.channel));
        (seen.iter().rev().find(shown))
            .or(seen.last())
            .map(|dm| dm.channel)
    }

    /// The one-to-one DM of `account` with `user`; one whose account is not known counts.
    fn dm_on(&self, account: Option<u64>, user: u64) -> Option<u64> {
        if account.is_none() {
            return self.dm_of(user);
        }
        let dms = self.dms();
        let seen = dms.get(&user)?;
        let on = |wanted| seen.iter().find(|dm| dm.account == wanted);
        on(account).or_else(|| on(None)).map(|dm| dm.channel)
    }

    /// What the menu of `user` goes by: the DM, if known, and whether it is pinned.
    pub fn menu_state(&self, user: u64, channel: Option<u64>) -> (Option<u64>, bool) {
        let channel = channel.or_else(|| self.dm_of(user));
        (channel, channel.is_some_and(|c| self.is_pinned(c)))
    }

    /// Whether the user menu shows `entry` of this plugin: only outside a server, and the lines
    /// [`menu_lines`] gives for the DM. A DM not known yet reads as not pinned; the click then
    /// looks it up.
    pub fn shows(&self, entry: &str, user: u64, guild: Option<u64>, channel: Option<u64>) -> bool {
        self.shows_in(entry, user, guild, channel, MENU_CATEGORIES)
    }

    /// [`Pins::shows`] in a menu that offers the first `categories` categories
    /// ([`FLAT_CATEGORIES`] in a flat menu).
    pub fn shows_in(
        &self,
        entry: &str,
        user: u64,
        guild: Option<u64>,
        channel: Option<u64>,
        categories: usize,
    ) -> bool {
        let Some(line) = Line::of(entry) else {
            return false;
        };
        let channel = channel.or_else(|| self.dm_of(user));
        guild.is_none() && menu_lines(&self.lock().cats, channel, categories).contains(&line)
    }

    /// The label entry `entry` shows, made from its translated label `base`: "Pin DMs ›" and
    /// the category's name for a category's line; `None` for the others, which show `base`.
    pub fn menu_label(&self, entry: &str, base: &str) -> Option<String> {
        let Some(Line::To(i)) = Line::of(entry) else {
            return None;
        };
        let state = self.lock();
        let name = &state.cats.get(i)?.name;
        Some(format!("{} {name}", base.trim_end()))
    }

    /// Takes the store's categories again ([`KV_CATEGORIES`], else the flat [`KV_PINNED`] as one
    /// category): the loader's list hooks run in the client's process and the menu click in the
    /// proxy's, so the loader re-reads the store the click wrote. A store with neither (or that
    /// did not parse while it was written) changes nothing.
    /// While a click applied here ([`Pins::click_now`]) is not in the store yet, a read that
    /// differs from it is skipped, for at most [`HOLD`].
    pub fn refresh(&self, categories: Option<Val>, pinned: Option<Val>) -> Refreshed {
        self.refresh_at(categories, pinned, Instant::now())
    }

    fn refresh_at(&self, categories: Option<Val>, pinned: Option<Val>, now: Instant) -> Refreshed {
        let Some(cats) = saved_categories(categories, pinned, None) else {
            return Refreshed::Nothing;
        };
        let mut hold = self.hold();
        let mut out = Refreshed::Took;
        if let Some((held, until)) = hold.as_ref() {
            if *held == cats {
                *hold = None;
            } else if now < *until {
                return Refreshed::KeptClick;
            } else {
                *hold = None;
                out = Refreshed::ClickExpired;
            }
        }
        drop(hold);
        self.set(cats);
        out
    }

    pub fn is_pinned(&self, channel: u64) -> bool {
        categories::is_pinned(&self.lock().cats, channel)
    }

    /// Changes each time the pins do: a reader keeps what it built for one version.
    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Takes the saved categories (the store's [`KV_CATEGORIES`], else its flat `pinned`, else
    /// Vencord's `pinnedDMs` setting, the flat ones as one category), unless they were read
    /// already. The plugin reads them on its first event; the loader (2.3.19) also does when it
    /// puts its list hook in, since in an in-process launch `READY` goes past before the plugin
    /// sees any event. Returns whether it took them.
    pub fn load_saved(
        &self,
        categories: Option<Val>,
        pinned: Option<Val>,
        setting: Option<Val>,
    ) -> bool {
        if self.lock().loaded {
            return false;
        }
        self.set(saved_categories(categories, pinned, setting).unwrap_or_default());
        true
    }

    fn set(&self, cats: Vec<Category>) {
        let mut state = self.lock();
        state.loaded = true;
        if state.cats != cats {
            state.cats = cats;
            state.version += 1;
        }
    }

    /// The DM list's ids as the list hook was given them: which pinned DMs it holds, so a
    /// category's header goes above the first of them.
    /// The other ids tell the shown account's DM with a user from another account's
    /// ([`Pins::dm_of`]).
    pub fn note_listed(&self, ids: &[u64]) {
        let listed = ids.iter().copied().collect();
        *self.listed.lock().unwrap_or_else(PoisonError::into_inner) = Some(listed);
    }

    /// How the DM row of `channel` is drawn: `None` when it is not pinned. The header goes above
    /// the first DM of the category the list holds; a collapsed category's DMs are hidden.
    pub fn row(&self, channel: u64) -> Option<Row> {
        let listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        let state = self.lock();
        let index = categories::category_of(&state.cats, channel)?;
        let cat = &state.cats[index];
        let first = cat
            .channels
            .iter()
            .find(|c| listed.as_ref().is_none_or(|l| l.contains(c)));
        let header = (first == Some(&channel)).then(|| Header {
            name: cat.name.clone(),
            color: cat.color,
            collapsed: cat.collapsed,
        });
        Some(Row {
            index,
            header,
            hidden: cat.collapsed,
        })
    }

    /// The first listed DM of the category at `index`: what a click on its header names, since
    /// the click goes as a user-menu click of a channel.
    pub fn header_channel(&self, index: usize) -> Option<u64> {
        let listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        let state = self.lock();
        let cat = state.cats.get(index)?;
        cat.channels
            .iter()
            .copied()
            .find(|c| listed.as_ref().is_none_or(|l| l.contains(c)))
    }
}

/// The categories the store and the setting hold: [`KV_CATEGORIES`] when it is a list, else the
/// flat pins (the store's, else the setting's) as one category; `None` when there is neither.
fn saved_categories(
    categories: Option<Val>,
    pinned: Option<Val>,
    setting: Option<Val>,
) -> Option<Vec<Category>> {
    if let Some(cats) = categories.as_ref().and_then(categories::categories_of) {
        return Some(cats);
    }
    let flat = pinned.or(setting)?;
    Some(categories::migrate(ids_of(&flat)))
}

/// The pins of the built-in plugin, which the loader's list hook reads.
pub fn shared_pins() -> Arc<Pins> {
    static SHARED: OnceLock<Arc<Pins>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// The DM list's channels `ids` with the pinned ones first, in pin order; the others keep the
/// client's order. A pinned channel the list does not hold is left out. `None` when nothing
/// moves.
pub fn order(ids: &[u64], pinned: &[u64]) -> Option<Vec<u64>> {
    let first: Vec<u64> = pinned.iter().copied().filter(|p| ids.contains(p)).collect();
    if first.is_empty() || ids.starts_with(&first) {
        return None;
    }
    let mut out = first.clone();
    out.extend(ids.iter().copied().filter(|id| !first.contains(id)));
    Some(out)
}

/// The DM list's order with PinDMs' sections drawn ([`order`] first): the DMs of a collapsed
/// category, all but the one its header is drawn on (its first listed DM, as [`Pins::row`]
/// picks it), go to the end of the list. The client gives every DM row the same height and
/// indexes the list with its own row count, so a hidden row cannot be removed, only drawn empty:
/// left in place it kept its height and the collapsed category showed as a gap (a user, 2026-12-13).
/// At the end that space is below the last DM. `None` when nothing moves.
pub fn section_order(ids: &[u64], cats: &[Category]) -> Option<Vec<u64>> {
    let out = order(ids, &categories::flatten(cats)).unwrap_or_else(|| ids.to_vec());
    let tail: HashSet<u64> = cats
        .iter()
        .filter(|c| c.collapsed)
        .flat_map(|c| {
            c.channels
                .iter()
                .copied()
                .filter(|ch| ids.contains(ch))
                .skip(1)
        })
        .collect();
    let (mut out, moved): (Vec<u64>, Vec<u64>) = out.into_iter().partition(|id| !tail.contains(id));
    out.extend(moved);
    (out != ids).then_some(out)
}

impl Pins {
    /// [`section_order`] on the current categories.
    pub fn section_order(&self, ids: &[u64]) -> Option<Vec<u64>> {
        section_order(ids, &self.lock().cats)
    }
}

/// Ids out of a list of strings or numbers, or a text of ids with anything between them.
fn ids_of(v: &Val) -> Vec<u64> {
    let mut out = Vec::new();
    let mut push = |id: u64| {
        if id != 0 && !out.contains(&id) && out.len() < MAX_PINNED {
            out.push(id);
        }
    };
    match v {
        Val::List(items) => items.iter().for_each(|item| match item {
            Val::Str(s) => s.parse().into_iter().for_each(&mut push),
            Val::Int(n) => u64::try_from(*n).into_iter().for_each(&mut push),
            _ => {}
        }),
        Val::Str(s) => s
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|id| id.parse().ok())
            .for_each(push),
        _ => {}
    }
    out
}

/// The one recipient of a one-to-one DM `channel`: from its `recipients`, else its
/// `recipient_ids` looked up in `users` (`READY`'s), keeping only [`USER_FIELDS`].
pub fn recipient(channel: &Val, users: &[Val]) -> Option<Val> {
    if channel.get("type").and_then(Val::as_i64) != Some(ONE_TO_ONE) {
        return None;
    }
    let whole = channel
        .get("recipients")
        .and_then(|list| list.as_list().first())
        .filter(|u| u.id_at(&["id"]).is_some());
    let user = match whole {
        Some(user) => user,
        None => {
            let id = *recipient_ids(channel).first()?;
            users.iter().find(|u| u.id_at(&["id"]) == Some(id))?
        }
    };
    Some(kept_fields(user))
}

/// The [`USER_FIELDS`] of a user.
fn kept_fields(user: &Val) -> Val {
    let mut out = Val::map();
    for key in USER_FIELDS {
        if let Some(v) = user.get(key) {
            out.set(key, v.clone());
        }
    }
    out
}

/// A `CHANNEL_CREATE` of the DM `channel` with `user`, shaped as the gateway's, its `s` that of
/// `frame` (the dispatch it follows; none when it follows none).
pub fn channel_create(frame: &Val, channel: u64, user: &Val) -> Val {
    let mut d = Val::map();
    d.set("id", Val::Str(channel.to_string()));
    d.set("type", Val::Int(ONE_TO_ONE));
    d.set("flags", Val::Int(0));
    d.set("recipients", Val::List(vec![user.clone()]));
    let mut p = Val::map();
    p.set("op", Val::Int(0));
    if let Some(s) = frame.get("s") {
        p.set("s", s.clone());
    }
    p.set("t", Val::Str("CHANNEL_CREATE".into()));
    p.set("d", d);
    p
}

/// The pinned DMs' recipients, as kept in the store.
fn saved_of(v: &Val) -> HashMap<u64, Val> {
    match v {
        Val::Map(items) => items
            .iter()
            .filter_map(|(k, user)| {
                let id = k.as_str()?.parse().ok()?;
                user.id_at(&["id"]).map(|_| (id, user.clone()))
            })
            .take(MAX_PINNED)
            .collect(),
        _ => HashMap::new(),
    }
}

/// Whose the pinned DMs are ([`KV_OWNERS`]): channel, account, whether the account has it.
type Owners = HashMap<u64, HashMap<u64, bool>>;

fn owners(host: &dyn Host) -> Owners {
    let Some(Val::Map(items)) = host.kv_get(KV_OWNERS) else {
        return Owners::new();
    };
    let accounts = |v: &Val| match v {
        Val::Map(items) => (items.iter())
            .filter_map(|(k, v)| Some((k.as_str()?.parse().ok()?, v.as_bool()?)))
            .collect(),
        _ => HashMap::new(),
    };
    (items.iter())
        .filter_map(|(k, v)| Some((k.as_str()?.parse().ok()?, accounts(v))))
        .collect()
}

/// Whether some account is known to have the DM.
fn owned(owners: &Owners, channel: u64) -> bool {
    (owners.get(&channel)).is_some_and(|accounts| accounts.values().any(|has| *has))
}

/// The category dialog being shown: which category, and what was typed into it.
#[derive(Clone, Debug, Default)]
struct Dialog {
    id: String,
    /// Opened by "New category" (titled so; the category exists already).
    new: bool,
    name: Option<String>,
    color: Option<String>,
    /// The box last clicked, an index into [`categories::SWATCHES`].
    swatch: Option<usize>,
}

pub struct PinDms {
    manifest: Manifest,
    pins: Arc<Pins>,
    /// The recipient of each one-to-one DM seen in this run, by channel.
    recipients: Mutex<HashMap<u64, Val>>,
    /// Each account's users of `READY` ([`USER_FIELDS`]), until its `READY_SUPPLEMENTAL`, whose
    /// DMs name them by id only.
    users: Mutex<HashMap<Option<u64>, Vec<Val>>>,
    /// The pinned DMs' recipients, as the store keeps them; `None` until read.
    saved: Mutex<Option<HashMap<u64, Val>>>,
    /// The group chats seen in this run.
    groups: Mutex<HashSet<u64>>,
    /// Each account's pinned groups its last `READY` lacked: Discord is asked whether it left them.
    missing: Mutex<HashMap<u64, Vec<u64>>>,
    /// The category dialog that is open.
    dialog: Mutex<Option<Dialog>>,
    /// Whether the store was checked for categories (and the flat pins of before written as
    /// one, when it had none).
    migrated: Mutex<bool>,
}

impl PinDms {
    pub fn new() -> PinDms {
        PinDms::with_model(shared_pins())
    }

    /// The plugin, keeping its pins in `pins`.
    pub fn with_model(pins: Arc<Pins>) -> PinDms {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "PinDMs",
            env!("CARGO_PKG_VERSION"),
            "Pin DMs to the top of the DM list, in categories",
        );
        m.layers = vec![phoecord_core::Layer::Ui];
        m.authors = vec!["Ven".into(), "Aria".into()];
        m.vencord = Some("PinDMs".into());
        let user =
            |line: Line, label: &str| MenuEntry::new(line.entry(), label).in_menu(MenuKind::User);
        m.menu = vec![user(Line::New, "menu-pin-dm-new").with_icon("Pin")];
        m.menu.extend(
            (0..MENU_CATEGORIES).map(|i| user(Line::To(i), "menu-pin-dm-to").with_icon("Pin")),
        );
        m.menu.extend([
            user(Line::Unpin, "menu-unpin-dm").with_icon("PinUprightSlash"),
            user(Line::Edit, "menu-edit-category").with_icon("Wrench"),
            user(Line::Manage, "menu-manage-categories").with_icon("Wrench"),
            user(Line::Collapse, "menu-collapse-category").with_icon("EyeSlash"),
            user(Line::Expand, "menu-expand-category").with_icon("Eye"),
        ]);
        PinDms {
            manifest: m,
            pins,
            recipients: Mutex::new(HashMap::new()),
            users: Mutex::new(HashMap::new()),
            saved: Mutex::new(None),
            groups: Mutex::new(HashSet::new()),
            missing: Mutex::new(HashMap::new()),
            dialog: Mutex::new(None),
            migrated: Mutex::new(false),
        }
    }

    fn groups(&self) -> MutexGuard<'_, HashSet<u64>> {
        self.groups.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn missing(&self) -> MutexGuard<'_, HashMap<u64, Vec<u64>>> {
        self.missing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note_group(&self, channel: u64) {
        let mut groups = self.groups();
        if groups.len() < MAX_DMS {
            groups.insert(channel);
        }
    }

    /// The pinned channels that are group chats: the ones seen in this run or kept in the store.
    fn pinned_groups(&self, host: &dyn Host) -> Vec<u64> {
        let kept = host.kv_get(KV_GROUPS).as_ref().map(ids_of);
        let kept = kept.unwrap_or_default();
        let seen = self.groups();
        let mut pins = self.pins.pinned();
        pins.retain(|c| seen.contains(c) || kept.contains(c));
        pins
    }

    /// Keeps which pins are group chats; the store is written when that changed.
    fn keep_groups(&self, host: &mut dyn Host) {
        let now = self.pinned_groups(host);
        let before = host.kv_get(KV_GROUPS).as_ref().map(ids_of);
        if now != before.unwrap_or_default() {
            let ids = now.iter().map(|id| Val::Str(id.to_string())).collect();
            host.kv_set(KV_GROUPS, Val::List(ids));
        }
    }

    /// `account` is no longer in the group chat `channel`: its pin goes away, unless another
    /// account of yours is still in it.
    fn left_group(&self, host: &mut dyn Host, account: Option<u64>, channel: u64) {
        if !self.pins.is_pinned(channel) {
            return;
        }
        self.note_group(channel);
        self.note_owner(host, account, [(channel, false)]);
        if owned(&owners(host), channel) {
            self.keep_groups(host);
            return;
        }
        self.pins.update(|cats| categories::unpin(cats, channel));
        host.log(&format!(
            "pin_dms: the group {channel} was left, its pin is gone"
        ));
        self.save(host);
    }

    fn note_recipient(&self, channel: u64, user: Val) {
        let mut r = self
            .recipients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if r.len() < MAX_DMS || r.contains_key(&channel) {
            r.insert(channel, user);
        }
    }

    /// The pinned DMs' recipients, read from the store the first time.
    fn saved(&self, host: &dyn Host) -> HashMap<u64, Val> {
        let mut saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        saved
            .get_or_insert_with(|| {
                host.kv_get(KV_SAVED)
                    .map(|v| saved_of(&v))
                    .unwrap_or_default()
            })
            .clone()
    }

    /// Keeps the recipient of each pinned DM whose recipient was seen, and drops the unpinned
    /// ones; the store is written when that changed.
    fn keep_saved(&self, host: &mut dyn Host) {
        let old = self.saved(host);
        let pinned = self.pins.pinned();
        let seen = self
            .recipients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let new: HashMap<u64, Val> = pinned
            .iter()
            .filter_map(|id| {
                let user = seen.get(id).or_else(|| old.get(id))?;
                Some((*id, user.clone()))
            })
            .collect();
        drop(seen);
        if new == old {
            return;
        }
        let mut ids: Vec<&u64> = new.keys().collect();
        ids.sort_unstable();
        let value = Val::Map(
            ids.into_iter()
                .map(|id| (Val::Str(id.to_string()), new[id].clone()))
                .collect(),
        );
        host.kv_set(KV_SAVED, value);
        *self.saved.lock().unwrap_or_else(PoisonError::into_inner) = Some(new);
    }

    /// Notes for each of `channels` that is pinned whether `account` has it, and forgets the DMs
    /// no longer pinned; the store is written when that changed anything.
    fn note_owner(
        &self,
        host: &mut dyn Host,
        account: Option<u64>,
        channels: impl IntoIterator<Item = (u64, bool)>,
    ) {
        let before = owners(host);
        let mut now = before.clone();
        for (channel, has) in channels {
            if let Some(account) = account {
                now.entry(channel).or_default().insert(account, has);
            }
        }
        let pinned: HashSet<u64> = self.pins.pinned().into_iter().collect();
        now.retain(|channel, _| pinned.contains(channel));
        if now == before {
            return;
        }
        let text = |id: &u64| Val::Str(id.to_string());
        let mut value: Vec<(Val, Val)> = (now.iter())
            .map(|(channel, accounts)| {
                let mut of: Vec<_> = accounts.iter().collect();
                of.sort_unstable();
                let of = of.into_iter().map(|(a, has)| (text(a), Val::Bool(*has)));
                (text(channel), Val::Map(of.collect()))
            })
            .collect();
        value.sort_by(|(a, _), (b, _)| a.as_str().cmp(&b.as_str()));
        host.kv_set(KV_OWNERS, Val::Map(value));
    }

    /// The pins of before 1.4.4 that no account is known to have, and `account` was not asked
    /// about.
    fn unowned(&self, host: &dyn Host, account: u64) -> Vec<u64> {
        let owners = owners(host);
        let asked = |c: &u64| owners.get(c).is_some_and(|a| a.contains_key(&account));
        let mut pins = self.pins.pinned();
        pins.retain(|c| !owned(&owners, *c) && !asked(c));
        pins
    }

    /// Asks Discord, as the account signed in, about a few closed pins nobody is known to have. One
    /// it may read is its own and comes back as after `READY`; one it may not is another
    /// account's and stays pinned for that one. Then about its groups `READY` lacked: one it may
    /// not read was left ([`PinDms::left_group`]).
    fn ask_owners(&self, host: &mut dyn Host) {
        let Some(account) = host.self_id() else {
            return;
        };
        let mut asked = self.unowned(host, account);
        let missing = self.missing().get(&account).cloned().unwrap_or_default();
        asked.extend(missing.iter().filter(|c| self.pins.is_pinned(**c)));
        for &channel in asked.iter().take(OWNERS_AT_ONCE) {
            match host.rest("GET", &format!("/channels/{channel}"), None) {
                Ok(r) if r.status == 200 => {
                    self.note_owner(host, Some(account), [(channel, true)]);
                    let user = r.body.as_ref().and_then(|c| recipient(c, &[]));
                    if let Some(user) = user {
                        host.emit_dispatch(channel_create(&Val::Null, channel, &user));
                        self.note_recipient(channel, user);
                    }
                }
                Ok(r) if matches!(r.status, 403 | 404) && missing.contains(&channel) => {
                    self.left_group(host, Some(account), channel);
                }
                Ok(r) if matches!(r.status, 403 | 404) => {
                    self.note_owner(host, Some(account), [(channel, false)]);
                }
                other => {
                    let why = other.map_or_else(|e| e, |r| format!("status {}", r.status));
                    host.log(&format!(
                        "pin_dms: whose a pinned DM is stays open until the next READY ({why})"
                    ));
                    self.keep_saved(host);
                    return;
                }
            }
            if let Some(left) = self.missing().get_mut(&account) {
                left.retain(|c| *c != channel);
            }
        }
        self.keep_saved(host);
        if asked.len() > OWNERS_AT_ONCE {
            let _ = host.schedule_as_event(OWNERS_MS, OWNERS_TAG);
        }
    }

    /// Remembers `channel` of `account` if it is a one-to-one DM, and which are group chats.
    fn see_channel(&self, account: Option<u64>, channel: &Val) {
        match channel.get("type").and_then(Val::as_i64) {
            Some(ONE_TO_ONE) => {}
            Some(GROUP) => {
                if let Some(id) = channel.id_at(&["id"]) {
                    self.note_group(id);
                }
                return;
            }
            _ => return,
        }
        let other = recipient_ids(channel).first().copied();
        if let (Some(id), Some(user)) = (channel.id_at(&["id"]), other) {
            self.pins.see_dm(account, user, id);
        }
    }

    /// Remembers the DMs a login of `account` lists, and their recipients (looked up in `users`);
    /// gives the ids of the listed channels.
    fn see_login(&self, account: Option<u64>, d: &Val, users: &[Val]) -> Vec<u64> {
        let mut open = Vec::new();
        for c in private_channels(d) {
            self.see_channel(account, c);
            if let Some(id) = c.id_at(&["id"]) {
                open.push(id);
                if let Some(user) = recipient(c, users) {
                    self.note_recipient(id, user);
                }
            }
        }
        open
    }

    /// `READY_SUPPLEMENTAL`: the DMs `READY` left out, beside the ones it named.
    fn ready_rest(&self, host: &mut dyn Host, d: &Val) {
        let account = host.self_id();
        let users = self.users().remove(&account).unwrap_or_default();
        let open = self.see_login(account, d, &users);
        if open.is_empty() {
            return;
        }
        host.log(&format!(
            "pin_dms: {} DM(s) came after READY, {} one-to-one DM(s) known",
            open.len(),
            self.pins.dms().len()
        ));
        if let Some(missing) = account.and_then(|a| self.missing().remove(&a)) {
            let missing: Vec<u64> = (missing.into_iter())
                .filter(|c| !open.contains(c))
                .collect();
            self.missing().extend(account.map(|a| (a, missing)));
        }
        self.note_owner(host, account, open.into_iter().map(|id| (id, true)));
        self.keep_groups(host);
        host.kv_set(KV_DMS, self.pins.dms_value());
        self.keep_saved(host);
    }

    fn users(&self) -> MutexGuard<'_, HashMap<Option<u64>, Vec<Val>>> {
        self.users.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The one-to-one DM with `user`: the one seen, else asked of the client's own DM list.
    fn find_dm(&self, host: &mut dyn Host, user: u64) -> Option<u64> {
        let account = host.self_id();
        if let Some(channel) = self.pins.dm_on(account, user) {
            return Some(channel);
        }
        match host.rest("GET", "/users/@me/channels", None) {
            Ok(answer) => {
                for c in answer.body.as_ref().map(Val::as_list).unwrap_or_default() {
                    self.see_channel(account, c);
                }
            }
            Err(e) => host.log(&format!("pin_dms: the DM list was not read ({e})")),
        }
        let found = self.pins.dm_on(account, user);
        if found.is_none() {
            host.log("pin_dms: no one-to-one DM with the user of the menu");
        }
        found
    }

    /// Reads the categories from the store (or the flat pins of before) once, and writes the
    /// flat pins as a category when the store had none.
    fn load(&self, host: &mut dyn Host) {
        let stored = host.kv_get(KV_CATEGORIES);
        if !self.pins.lock().loaded {
            self.pins.load_saved(
                stored.clone(),
                host.kv_get(KV_PINNED),
                host.setting(SETTING_PINNED),
            );
        }
        let mut migrated = self.migrated.lock().unwrap_or_else(PoisonError::into_inner);
        if !*migrated {
            *migrated = true;
            let cats = self.pins.categories();
            if stored.is_none() && !cats.is_empty() {
                host.log(&format!(
                    "pin_dms: {} pin(s) of before moved into the category {:?}",
                    categories::flatten(&cats).len(),
                    categories::MIGRATED_NAME
                ));
                drop(migrated);
                self.save(host);
            }
        }
    }

    /// Writes the categories, and the flat list beside them for an older PhoeCord.
    fn save(&self, host: &mut dyn Host) {
        let cats = self.pins.categories();
        host.kv_set(KV_CATEGORIES, categories::categories_value(&cats));
        let flat = categories::flatten(&cats)
            .iter()
            .map(|id| Val::Str(id.to_string()))
            .collect();
        host.kv_set(KV_PINNED, Val::List(flat));
        self.keep_saved(host);
        self.keep_groups(host);
        self.note_owner(host, None, []);
    }

    fn dialog(&self) -> MutexGuard<'_, Option<Dialog>> {
        self.dialog.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens (or draws again) the dialog of the category `id`, Vencord's category modal: its
    /// name and colour, the two fields, Save, Move up and down where it can move, Delete.
    fn open_dialog(&self, host: &mut dyn Host, dialog: Dialog) {
        let cats = self.pins.categories();
        let Some(index) = cats.iter().position(|c| c.id == dialog.id) else {
            *self.dialog() = None;
            return;
        };
        let cat = &cats[index];
        let title = if dialog.new {
            "pin-dms-new-category"
        } else {
            "pin-dms-edit-category"
        };
        let color = categories::color_text(cat.color);
        let picked = dialog
            .swatch
            .or_else(|| categories::SWATCHES.iter().position(|&c| c == cat.color));
        let mut modal = Modal::new(DIALOG, host.t(title, &[]))
            .text(host.t(
                "pin-dms-dialog-now",
                &[("name", &cat.name), ("color", &color)],
            ))
            .field(FIELD_NAME, host.t("pin-dms-field-name", &[]))
            .with(ModalItem::Swatches {
                action: SWATCH.into(),
                colors: categories::SWATCHES.to_vec(),
                picked,
            })
            .field(FIELD_COLOR, host.t("pin-dms-field-color", &[]))
            .button(ModalButton::new(SAVE, host.t("pin-dms-save", &[])).tone(ButtonTone::Primary));
        if categories::can_move(&cats, index, -1) {
            modal = modal.button(ModalButton::new(UP, host.t("pin-dms-move-up", &[])).keep_open());
        }
        if categories::can_move(&cats, index, 1) {
            modal =
                modal.button(ModalButton::new(DOWN, host.t("pin-dms-move-down", &[])).keep_open());
        }
        modal = modal
            .button(
                ModalButton::new(DELETE, host.t("pin-dms-delete-category", &[]))
                    .tone(ButtonTone::Danger),
            )
            .button(ModalButton::new(CANCEL, host.t("pin-dms-cancel", &[])));
        match host.open_modal(modal) {
            Ok(()) => *self.dialog() = Some(dialog),
            Err(e) => {
                *self.dialog() = None;
                host.log(&format!("pin_dms: no category dialog on this host ({e})"));
            }
        }
    }

    /// A click on one of the dialog's colour boxes; the loader marks it. `false` for any other
    /// action. A hex typed before the click is forgotten: one still in its field is sent again
    /// with Save, and wins.
    fn pick(&self, action: &str) -> bool {
        let Some(i) = action
            .strip_prefix(SWATCH)
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|i| i.parse::<usize>().ok())
        else {
            return false;
        };
        if let Some(d) = self.dialog().as_mut() {
            d.swatch = Some(i);
            d.color = None;
        }
        true
    }

    /// A button of the dialog.
    fn press(&self, host: &mut dyn Host, action: &str) {
        let Some(dialog) = self.dialog().clone() else {
            return;
        };
        if !self.pins.categories().iter().any(|c| c.id == dialog.id) {
            *self.dialog() = None;
            return;
        }
        // Found again by its id inside each change: the store may have been read in between.
        let id = dialog.id.clone();
        let at = move |cats: &[Category]| cats.iter().position(|c| c.id == id);
        match action {
            SAVE => {
                *self.dialog() = None;
                let name = dialog.name.as_deref().and_then(categories::clean_name);
                let color = match dialog.color.as_deref() {
                    Some(text) => match categories::parse_color(text) {
                        Some(c) => Some(c),
                        None => {
                            let (title, body) = (
                                host.t("pin-dms-edit-category", &[]),
                                host.t("pin-dms-bad-color", &[("color", text)]),
                            );
                            host.notify(&title, &body);
                            None
                        }
                    },
                    None => dialog
                        .swatch
                        .and_then(|i| categories::SWATCHES.get(i).copied()),
                };
                self.pins.update(|cats| {
                    let Some(i) = at(cats) else { return false };
                    let cat = &mut cats[i];
                    let before = (cat.name.clone(), cat.color);
                    if let Some(name) = name {
                        cat.name = name;
                    }
                    if let Some(color) = color {
                        cat.color = color;
                    }
                    before != (cat.name.clone(), cat.color)
                });
            }
            UP | DOWN => {
                let step = if action == UP { -1 } else { 1 };
                self.pins.update(|cats| {
                    at(cats).is_some_and(|i| categories::move_by(cats, i, step).is_some())
                });
                self.save(host);
                self.open_dialog(host, dialog);
                return;
            }
            DELETE => {
                *self.dialog() = None;
                self.pins
                    .update(|cats| at(cats).is_some_and(|i| categories::remove(cats, i)));
            }
            _ => {
                *self.dialog() = None;
                return;
            }
        }
        self.save(host);
    }

    /// A click of one of the plugin's user-menu entries (or a header's).
    fn menu_click(
        &self,
        host: &mut dyn Host,
        line: Line,
        user: u64,
        guild: Option<u64>,
        channel: Option<u64>,
    ) {
        let account = host.self_id();
        // A DM's menu: no server, and the channel it was opened in, else the user's DM.
        let channel = match (guild, channel) {
            (None, None) => self.find_dm(host, user),
            _ => channel,
        };
        let (None, Some(channel)) = (guild, channel) else {
            let body = if line == Line::Unpin {
                "pin-dms-not-a-dm-unpin"
            } else {
                "pin-dms-not-a-dm"
            };
            let (title, body) = (host.t("menu-pin-dms", &[]), host.t(body, &[]));
            host.notify(&title, &body);
            return;
        };
        // A group's menu names no user (nor does a header, which only draws what is pinned).
        if user == 0 && matches!(line, Line::New | Line::To(_)) {
            self.note_group(channel);
        }
        host.kv_set(KV_DMS, self.pins.dms_value());
        host.log(&format!("pin_dms: {} {channel}", line.entry()));
        match line {
            Line::New => {
                let n = categories::next_number(&self.pins.categories()).to_string();
                let name = host.t("pin-dms-category-name", &[("n", &n)]);
                self.pins
                    .update(|cats| categories::new_category(cats, channel, &name).is_some());
                self.save(host);
                self.note_owner(host, account, [(channel, true)]);
                self.edit(host, channel, true);
            }
            Line::Edit => self.edit(host, channel, false),
            Line::Manage => self.manage(host),
            // Applied by the loader already where it shares this model: whatever it returns,
            // the store is written.
            _ => {
                self.pins.apply(line, channel);
                self.save(host);
                self.note_owner(host, account, [(channel, true)]);
            }
        }
    }

    /// Opens the list of all categories: a button each (its dialog has Delete), so an empty
    /// category, which has no header and no pinned DM's menu, can still be reached.
    fn manage(&self, host: &mut dyn Host) {
        let cats = self.pins.categories();
        let text = if cats.is_empty() {
            host.t("pin-dms-list-empty", &[])
        } else {
            host.t("pin-dms-list-hint", &[])
        };
        let mut modal = Modal::new(LIST, host.t("pin-dms-list-title", &[])).text(text);
        for (i, cat) in cats.iter().take(LIST_MAX).enumerate() {
            let label = host.t(
                "pin-dms-list-item",
                &[("name", &cat.name), ("n", &cat.channels.len().to_string())],
            );
            modal = modal.button(ModalButton::new(format!("{LIST_EDIT}{i}"), label));
        }
        modal = modal.button(ModalButton::new(CANCEL, host.t("pin-dms-close", &[])));
        if let Err(e) = host.open_modal(modal) {
            host.log(&format!("pin_dms: no category list on this host ({e})"));
        }
    }

    /// A button of the list: opens that category's dialog.
    fn list_pressed(&self, host: &mut dyn Host, action: &str) {
        let Some(i) = action
            .strip_prefix(LIST_EDIT)
            .and_then(|i| i.parse::<usize>().ok())
        else {
            return;
        };
        let cats = self.pins.categories();
        if let Some(cat) = cats.get(i) {
            let dialog = Dialog {
                id: cat.id.clone(),
                ..Dialog::default()
            };
            self.open_dialog(host, dialog);
        }
    }

    /// Opens the dialog of the category `channel` is in.
    fn edit(&self, host: &mut dyn Host, channel: u64, new: bool) {
        let cats = self.pins.categories();
        let Some(index) = categories::category_of(&cats, channel) else {
            return;
        };
        let dialog = Dialog {
            id: cats[index].id.clone(),
            new,
            ..Dialog::default()
        };
        self.open_dialog(host, dialog);
    }
}

impl Default for PinDms {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for PinDms {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            // The first event of a session: the pins are read then.
            EventKind::Dispatch { name } => {
                matches!(
                    *name,
                    "READY"
                        | "READY_SUPPLEMENTAL"
                        | "CHANNEL_CREATE"
                        | "CHANNEL_DELETE"
                        | TIMER_EVENT
                )
            }
            EventKind::Ui { name } => matches!(
                *name,
                "user_menu_action" | "modal_field" | "modal_action" | "modal_closed"
            ),
            _ => false,
        }
    }

    /// `READY` is how the pins are read at start.
    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        self.load(host);
        if let Event::Dispatch {
            name,
            payload,
            extra,
        } = event
        {
            let data = dispatch_data(payload);
            if name == TIMER_EVENT {
                if data.str_at(&["tag"]) == Some(OWNERS_TAG) {
                    self.ask_owners(host);
                }
            } else if name == "READY" {
                let account = data.id_at(&["user", "id"]).or_else(|| host.self_id());
                let users = data.get("users").map(Val::as_list).unwrap_or_default();
                let open = self.see_login(account, data, users);
                let users = users.iter().map(kept_fields).collect();
                self.users().insert(account, users);
                // P.5: the pinned DMs the client was not given come back as their own
                // `CHANNEL_CREATE`, after this `READY`: this account's own, not another's.
                self.note_owner(host, account, open.iter().map(|id| (*id, true)));
                let owners = owners(host);
                let mine = |id: u64| match account {
                    Some(a) => owners.get(&id).and_then(|of| of.get(&a)) == Some(&true),
                    None => !owned(&owners, id),
                };
                let saved = self.saved(host);
                let mut back = 0;
                for id in self.pins.pinned() {
                    if let (false, true, Some(user)) =
                        (open.contains(&id), mine(id), saved.get(&id))
                    {
                        extra.push(channel_create(payload, id, user));
                        back += 1;
                    }
                }
                // Counts only: how a live run tells whether the DMs arrived.
                let known = self.pins.dms().len();
                let cats = self.pins.categories().len();
                host.log(&format!(
                    "pin_dms: {known} one-to-one DM(s) known after READY, {back} pinned one(s) brought back, {cats} categor(y/ies)"
                ));
                host.kv_set(KV_DMS, self.pins.dms_value());
                self.keep_saved(host);
                self.keep_groups(host);
                let mut missing = self.pinned_groups(host);
                missing.retain(|&c| account.is_some() && !open.contains(&c) && mine(c));
                let mut ask = !missing.is_empty();
                if let Some(a) = account {
                    self.missing().insert(a, missing);
                    ask |= !self.unowned(host, a).is_empty();
                }
                if ask {
                    // A read-only host has no timers, and nothing to bring back.
                    let _ = host.schedule_as_event(OWNERS_MS, OWNERS_TAG);
                }
            } else if name == "READY_SUPPLEMENTAL" {
                self.ready_rest(host, data);
            } else if name == "CHANNEL_DELETE" {
                // A group's says it was left; a DM's only that it was closed.
                if data.get("type").and_then(Val::as_i64) == Some(GROUP)
                    && let Some(id) = data.id_at(&["id"])
                {
                    let account = host.self_id();
                    self.left_group(host, account, id);
                }
            } else {
                let account = host.self_id();
                self.see_channel(account, data);
                if let Some(id) = data.id_at(&["id"]) {
                    self.note_owner(host, account, [(id, true)]);
                }
                if data.get("type").and_then(Val::as_i64) == Some(ONE_TO_ONE) {
                    if let (Some(id), Some(user)) = (data.id_at(&["id"]), recipient(data, &[])) {
                        self.note_recipient(id, user);
                    }
                    host.kv_set(KV_DMS, self.pins.dms_value());
                    self.keep_saved(host);
                }
            }
            return Verdict::Pass;
        }
        let Event::Ui(ui) = event else {
            return Verdict::Pass;
        };
        match ui {
            UiEvent::UserMenuAction {
                entry,
                user_id,
                guild_id,
                channel_id,
            } => {
                if let Some(line) = Line::of(entry) {
                    self.menu_click(host, line, user_id, guild_id, channel_id);
                }
            }
            UiEvent::ModalField {
                modal: DIALOG,
                field,
                value,
            } => {
                if let Some(d) = self.dialog().as_mut() {
                    let v = value.trim();
                    let v = (!v.is_empty()).then(|| v.to_string());
                    match field {
                        FIELD_NAME => d.name = v,
                        FIELD_COLOR => d.color = v,
                        _ => {}
                    }
                }
            }
            UiEvent::ModalAction {
                modal: DIALOG,
                action,
            } => {
                if self.pick(action) {
                    return Verdict::Pass;
                }
                let (named, color) = self
                    .dialog()
                    .as_ref()
                    .map_or((false, None), |d| (d.name.is_some(), d.color.clone()));
                host.log(&format!(
                    "pin_dms: dialog {action}: name given: {named}, colour {color:?}"
                ));
                self.press(host, action);
            }
            UiEvent::ModalAction {
                modal: LIST,
                action,
            } => self.list_pressed(host, action),
            UiEvent::ModalClosed {
                modal: DIALOG,
                reason,
            } if reason != CloseReason::Replaced => *self.dialog() = None,
            _ => {}
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    const NEW: &str = MENU_NEW;
    const TO0: &str = "pin_dm_to_0";
    const TO1: &str = "pin_dm_to_1";

    /// A `READY` with the one-to-one DMs `open` (channel, user), their users listed apart as
    /// Phoenix's `READY` has them.
    fn ready(open: &[(u64, u64)]) -> Val {
        let channels: Vec<String> = open
            .iter()
            .map(|(c, u)| format!(r#"{{"id":"{c}","type":1,"recipient_ids":["{u}"]}}"#))
            .collect();
        let users: Vec<String> = open
            .iter()
            .map(|(_, u)| format!(r#"{{"id":"{u}","username":"user{u}","email":"x"}}"#))
            .collect();
        j(&format!(
            r#"{{"op":0,"s":1,"t":"READY","d":{{"private_channels":[{}],"users":[{}]}}}}"#,
            channels.join(","),
            users.join(",")
        ))
    }

    fn feed_ready(p: &PinDms, h: &mut Rec, payload: &mut Val) -> Vec<Val> {
        let mut extra = Vec::new();
        p.on_event(
            h,
            Event::Dispatch {
                name: "READY",
                payload,
                extra: &mut extra,
            },
        );
        extra
    }

    fn click(p: &PinDms, h: &mut Rec, entry: &str, guild: Option<u64>, channel: Option<u64>) {
        p.on_event(
            h,
            Event::Ui(UiEvent::UserMenuAction {
                entry,
                user_id: 7,
                guild_id: guild,
                channel_id: channel,
            }),
        );
    }

    fn ui(p: &PinDms, h: &mut Rec, event: UiEvent<'_>) {
        assert_eq!(p.on_event(h, Event::Ui(event)), Verdict::Pass);
    }

    fn stored(h: &Rec) -> Vec<Category> {
        categories::categories_of(&h.kv_get(KV_CATEGORIES).expect("categories written")).unwrap()
    }

    fn modal_host() -> Rec {
        Rec {
            draws_modals: true,
            ..Rec::default()
        }
    }

    #[test]
    fn a_closed_pinned_dm_comes_back_as_a_channel_create_after_ready() {
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["10","20"]"#));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        // Both pinned DMs open: their recipients are kept, nothing is added.
        let extra = feed_ready(&p, &mut h, &mut ready(&[(10, 1), (20, 2), (30, 3)]));
        assert!(extra.is_empty());
        let saved = h.kv_get(KV_SAVED).unwrap();
        assert_eq!(saved.str_at(&["10", "username"]), Some("user1"));
        assert_eq!(saved.str_at(&["20", "id"]), Some("2"));
        assert!(saved.get("30").is_none(), "not pinned");
        assert!(
            saved.get("10").unwrap().get("email").is_none(),
            "only what a row draws"
        );
        // A new run: DM 20 was closed, so READY lacks it.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        let extra = feed_ready(&p, &mut h, &mut ready(&[(10, 1)]));
        assert_eq!(extra.len(), 1);
        let back = &extra[0];
        assert_eq!(back.str_at(&["t"]), Some("CHANNEL_CREATE"));
        assert_eq!(back.get("s").and_then(Val::as_i64), Some(1));
        assert_eq!(back.str_at(&["d", "id"]), Some("20"));
        assert_eq!(back.at(&["d", "type"]).and_then(Val::as_i64), Some(1));
        assert_eq!(
            back.at(&["d", "recipients"])
                .map(|r| r.as_list()[0].str_at(&["username"])),
            Some(Some("user2"))
        );
        // Its recipient is still kept for the next run.
        assert!(h.kv_get(KV_SAVED).unwrap().get("20").is_some());
    }

    /// A `READY` of `account`.
    fn ready_of(account: u64, open: &[(u64, u64)]) -> Val {
        let mut r = ready(open);
        let user = j(&format!(r#"{{"id":"{account}"}}"#));
        r.get_mut("d").unwrap().set("user", user);
        r
    }

    fn brought(frames: &[Val]) -> Vec<u64> {
        assert!(
            frames
                .iter()
                .all(|f| f.str_at(&["t"]) == Some("CHANNEL_CREATE"))
        );
        frames
            .iter()
            .filter_map(|f| f.id_at(&["d", "id"]))
            .collect()
    }

    #[test]
    fn a_closed_pinned_dm_comes_back_only_on_the_account_that_has_it() {
        let mut h = Rec::default();
        let p = PinDms::with_model(Arc::new(Pins::default()));
        for (account, channel, user) in [(1, 10, 7), (2, 20, 8)] {
            h.self_id = Some(account);
            feed_ready(&p, &mut h, &mut ready_of(account, &[(channel, user)]));
            click(&p, &mut h, NEW, None, Some(channel));
        }
        // The next start, both DMs closed.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        for (account, channel) in [(1, 10), (2, 20)] {
            h.self_id = Some(account);
            let extra = feed_ready(&p, &mut h, &mut ready_of(account, &[]));
            assert_eq!(brought(&extra), [channel], "account {account}");
        }
        assert!(h.scheduled.is_empty(), "nothing to ask");
        assert_eq!(p.pins.pinned(), [10, 20], "both stay pinned");
        // Unpinned: forgotten.
        click(&p, &mut h, MENU_UNPIN, None, Some(20));
        assert!(h.kv_get(KV_OWNERS).unwrap().get("20").is_none());
        assert!(h.kv_get(KV_OWNERS).unwrap().get("10").is_some());
    }

    /// The pins of a PhoeCord before 1.4.4, of accounts 1 and 2 in one list.
    #[test]
    fn the_pins_of_before_go_to_the_account_that_has_the_dm_and_none_is_lost() {
        let mut h = Rec::default();
        let mut cat = Category::new("1", "Work");
        cat.color = 0x123456;
        cat.channels = vec![10, 11, 20, 21];
        let before = categories::categories_value(&[cat]);
        h.kv_set(KV_CATEGORIES, before.clone());
        h.kv_set(
            KV_SAVED,
            j(r#"{"10":{"id":"7"},"11":{"id":"6"},"20":{"id":"8"},"21":{"id":"9"}}"#),
        );
        // 10 and 20 are open; 11 is account 1's and closed, 21 account 2's.
        let of = |c: u64| format!("/channels/{c}");
        let body = |c: u64, u: u64| {
            format!(r#"{{"id":"{c}","type":1,"recipients":[{{"id":"{u}","username":"n"}}]}}"#)
        };
        let mut h = h
            .answer_once("GET", &of(11), 200, &body(11, 6))
            .answer_once("GET", &of(20), 403, "{}")
            .answer_once("GET", &of(21), 404, "{}")
            .answer_once("GET", &of(21), 200, &body(21, 9));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        for (account, open, back) in [(1, (10, 7), 11), (2, (20, 8), 21)] {
            h.self_id = Some(account);
            h.scheduled.clear();
            h.dispatched.clear();
            let extra = feed_ready(&p, &mut h, &mut ready_of(account, &[open]));
            assert!(extra.is_empty(), "whose they are is not known yet");
            assert_eq!(h.scheduled, [(OWNERS_MS, OWNERS_TAG.to_string())]);
            let mut tick = Rec::timer_frame(OWNERS_TAG);
            p.on_event(
                &mut h,
                Event::Dispatch {
                    name: TIMER_EVENT,
                    payload: &mut tick,
                    extra: &mut Vec::new(),
                },
            );
            assert_eq!(brought(&h.dispatched), [back], "account {account}");
        }
        assert_eq!(h.rest_calls.len(), 4, "{:?}", h.rest_calls);
        assert_eq!(h.kv_get(KV_CATEGORIES), Some(before), "as it was");
        // From the next start on nothing is asked.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        h.scheduled.clear();
        for (account, open, back) in [(1, (10, 7), 11), (2, (20, 8), 21)] {
            h.self_id = Some(account);
            let extra = feed_ready(&p, &mut h, &mut ready_of(account, &[open]));
            assert_eq!(brought(&extra), [back]);
        }
        assert!(h.scheduled.is_empty());
    }

    #[test]
    fn a_question_that_fails_loses_no_pin_and_is_asked_again_after_the_next_ready() {
        let mut h = Rec::default().answer("GET", "/channels/10", 500, "{}");
        h.self_id = Some(1);
        h.kv_set(KV_PINNED, j(r#"["10"]"#));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        feed_ready(&p, &mut h, &mut ready_of(1, &[]));
        p.ask_owners(&mut h);
        assert_eq!(p.pins.pinned(), [10]);
        assert_eq!(h.scheduled.len(), 1, "no loop");
        feed_ready(&p, &mut h, &mut ready_of(1, &[]));
        assert_eq!(h.scheduled.len(), 2);
    }

    /// A friend of both accounts has a DM with each, and the user menu may name only the friend.
    #[test]
    fn a_menu_without_a_channel_means_the_dm_of_the_account_it_was_opened_on() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        feed_ready(&p, &mut h, &mut ready_of(1, &[(10, 7)]));
        feed_ready(&p, &mut h, &mut ready_of(2, &[(20, 7)]));
        h.self_id = Some(1);
        click(&p, &mut h, NEW, None, None);
        assert_eq!(pins.pinned(), [10]);
        // The loader goes by the list on screen.
        let loader = Pins::default();
        loader.refresh_dms(h.kv_get(KV_DMS));
        loader.note_listed(&[5, 10]);
        assert_eq!(loader.dm_of(7), Some(10));
        loader.note_listed(&[5, 20]);
        assert_eq!(loader.dm_of(7), Some(20));
    }

    fn feed_supplemental(p: &PinDms, h: &mut Rec, d: &str) {
        assert!(p.wants(&EventKind::Dispatch {
            name: "READY_SUPPLEMENTAL"
        }));
        let mut payload = j(&format!(
            r#"{{"op":0,"s":2,"t":"READY_SUPPLEMENTAL","d":{d}}}"#
        ));
        let mut extra = Vec::new();
        p.on_event(
            h,
            Event::Dispatch {
                name: "READY_SUPPLEMENTAL",
                payload: &mut payload,
                extra: &mut extra,
            },
        );
        assert!(extra.is_empty());
    }

    /// Discord may leave `READY`'s list empty (or short) and send the rest right after it.
    #[test]
    fn dms_that_come_after_ready_are_known_beside_readys() {
        let mut h = Rec {
            self_id: Some(1),
            ..Rec::default()
        };
        h.kv_set(KV_PINNED, j(r#"["20"]"#));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        // `READY` names the user of DM 20, but not the DM.
        let mut first = ready_of(1, &[(10, 7)]);
        first.get_mut("d").unwrap().set(
            "users",
            j(r#"[{"id":"7","username":"user7"},{"id":"8","username":"user8","email":"x"}]"#),
        );
        feed_ready(&p, &mut h, &mut first);
        assert_eq!(p.pins.dm_of(8), None);
        feed_supplemental(
            &p,
            &mut h,
            r#"{"lazy_private_channels":[
                {"id":"20","type":1,"recipient_ids":["8"]},
                {"id":"21","type":1,"recipients":["9"]},
                {"id":"22","type":3,"recipient_ids":["8","9"]}]}"#,
        );
        assert_eq!(p.pins.dm_of(7), Some(10), "READY's stay");
        assert_eq!(p.pins.dm_of(8), Some(20));
        assert_eq!(p.pins.dm_of(9), Some(21));
        // The loader's copy learns them too, and the pinned one is this account's, its user kept.
        let loader = Pins::default();
        loader.refresh_dms(h.kv_get(KV_DMS));
        assert_eq!(loader.dm_of(8), Some(20));
        assert!(owners(&h)[&20][&1]);
        let saved = h.kv_get(KV_SAVED).unwrap();
        assert_eq!(saved.str_at(&["20", "username"]), Some("user8"));
        assert!(saved.get("20").unwrap().get("email").is_none());
        // Without a list it changes nothing.
        feed_supplemental(&p, &mut h, r#"{"guilds":[]}"#);
        assert_eq!(p.pins.dm_of(8), Some(20));
    }

    #[test]
    fn an_unpinned_dm_is_not_brought_back_and_its_recipient_is_dropped() {
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["10"]"#));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        feed_ready(&p, &mut h, &mut ready(&[(10, 1)]));
        assert!(h.kv_get(KV_SAVED).unwrap().get("10").is_some());
        click(&p, &mut h, MENU_UNPIN, None, Some(10));
        assert!(h.kv_get(KV_SAVED).unwrap().get("10").is_none());
        let p = PinDms::with_model(Arc::new(Pins::default()));
        assert!(feed_ready(&p, &mut h, &mut ready(&[])).is_empty());
    }

    #[test]
    fn an_empty_category_is_reached_from_every_menu_and_can_be_deleted() {
        let mut h = modal_host();
        let p = PinDms::with_model(Arc::new(Pins::default()));
        click(&p, &mut h, NEW, None, Some(10));
        click(&p, &mut h, MENU_UNPIN, None, Some(10));
        assert_eq!(stored(&h).len(), 1, "unpinning keeps the empty category");
        assert!(p.pins.shows(MENU_MANAGE, 7, None, Some(11)));
        assert!(p.pins.shows(MENU_MANAGE, 7, None, Some(10)));
        click(&p, &mut h, MENU_MANAGE, None, Some(11));
        let list = h.modals.last().unwrap();
        assert_eq!(list.id, LIST);
        assert!(list.buttons.iter().any(|b| b.id == "edit_0"));
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: LIST,
                action: "edit_0",
            },
        );
        assert_eq!(h.modals.last().unwrap().id, DIALOG);
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: DELETE,
            },
        );
        assert!(stored(&h).is_empty());
    }

    /// A plugin with one new category, its dialog open.
    fn dialog_open() -> (PinDms, Rec) {
        let mut h = modal_host();
        let p = PinDms::with_model(Arc::new(Pins::default()));
        click(&p, &mut h, NEW, None, Some(10));
        (p, h)
    }

    fn action(p: &PinDms, h: &mut Rec, action: &str) {
        ui(
            p,
            h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action,
            },
        );
    }

    fn typed(p: &PinDms, h: &mut Rec, value: &str) {
        ui(
            p,
            h,
            UiEvent::ModalField {
                modal: DIALOG,
                field: FIELD_COLOR,
                value,
            },
        );
    }

    fn swatches_of(h: &Rec) -> (Vec<u32>, Option<usize>) {
        let modal = h.modals.last().unwrap();
        modal
            .body
            .iter()
            .find_map(|item| match item {
                ModalItem::Swatches { colors, picked, .. } => Some((colors.clone(), *picked)),
                _ => None,
            })
            .expect("the dialog has colour boxes")
    }

    #[test]
    fn a_clicked_colour_is_stored_by_save() {
        let (p, mut h) = dialog_open();
        let (colors, picked) = swatches_of(&h);
        assert_eq!(colors, categories::SWATCHES);
        assert_eq!(picked, None, "the default colour is none of the boxes");
        let before = stored(&h)[0].color;
        action(&p, &mut h, "swatch:11");
        assert_eq!(stored(&h)[0].color, before, "nothing is kept before Save");
        action(&p, &mut h, SAVE);
        assert_eq!(stored(&h)[0].color, 0x1F8B4C);
        // Opened again, the category's colour is the marked box.
        click(&p, &mut h, MENU_EDIT, None, Some(10));
        assert_eq!(swatches_of(&h).1, Some(11));
    }

    #[test]
    fn a_clicked_colour_stays_marked_when_the_dialog_is_drawn_again() {
        let (p, mut h) = dialog_open();
        click(&p, &mut h, NEW, None, Some(20));
        action(&p, &mut h, "swatch:3");
        action(&p, &mut h, UP);
        assert_eq!(swatches_of(&h).1, Some(3));
    }

    #[test]
    fn a_typed_hex_wins_over_a_clicked_colour() {
        let (p, mut h) = dialog_open();
        action(&p, &mut h, "swatch:0");
        typed(&p, &mut h, "#123456");
        action(&p, &mut h, SAVE);
        assert_eq!(stored(&h)[0].color, 0x123456);
    }

    #[test]
    fn a_bad_hex_keeps_the_colour_and_says_so() {
        let (p, mut h) = dialog_open();
        let before = stored(&h)[0].color;
        action(&p, &mut h, "swatch:0");
        typed(&p, &mut h, "green");
        action(&p, &mut h, SAVE);
        assert_eq!(stored(&h)[0].color, before);
        assert!(
            h.notes.iter().any(|n| n.1.contains("is not a colour")),
            "{:?}",
            h.notes
        );
    }

    #[test]
    fn a_recipient_comes_from_the_channel_or_readys_users() {
        let full = j(r#"{"id":"5","type":1,"recipients":[{"id":"7","username":"bo"}]}"#);
        assert_eq!(
            recipient(&full, &[]).unwrap().str_at(&["username"]),
            Some("bo")
        );
        let group = j(r#"{"id":"5","type":3,"recipients":[{"id":"7"}]}"#);
        assert_eq!(recipient(&group, &[]), None, "a group DM is not one-to-one");
        let bare = j(r#"{"id":"5","type":1,"recipient_ids":["7"]}"#);
        assert_eq!(recipient(&bare, &[]), None, "no user to take it from");
        let users = [j(r#"{"id":"7","username":"bo"}"#)];
        assert_eq!(recipient(&bare, &users).unwrap().str_at(&["id"]), Some("7"));
    }

    #[test]
    fn pinned_dms_go_first_in_pin_order_and_the_rest_keep_theirs() {
        let ids = [1, 2, 3, 4, 5];
        assert_eq!(order(&ids, &[4, 2]), Some(vec![4, 2, 1, 3, 5]));
        // A pin the list does not hold is left out; nothing to move gives `None`.
        assert_eq!(order(&ids, &[9, 3]), Some(vec![3, 1, 2, 4, 5]));
        assert_eq!(order(&ids, &[9]), None);
        assert_eq!(order(&ids, &[]), None);
        assert_eq!(order(&ids, &[1, 2]), None, "already first");
        assert_eq!(order(&[], &[1]), None);
    }

    #[test]
    fn the_menu_is_vencords_submenu() {
        let mut cats = vec![Category::new("1", "Test"), Category::new("2", "Two")];
        cats[0].channels.push(10);
        assert_eq!(
            menu_lines(&cats, Some(30), MENU_CATEGORIES),
            [Line::New, Line::To(0), Line::To(1), Line::Manage]
        );
        assert_eq!(
            menu_lines(&cats, None, MENU_CATEGORIES),
            [Line::New, Line::To(0), Line::To(1), Line::Manage],
            "a DM not known reads as not pinned"
        );
        assert_eq!(
            menu_lines(&cats, Some(10), MENU_CATEGORIES),
            [Line::Unpin, Line::Edit, Line::Manage]
        );
        assert_eq!(
            menu_lines(&[], Some(30), MENU_CATEGORIES),
            [Line::New, Line::Manage]
        );
        let many: Vec<Category> = (0..20).map(|i| Category::new(i.to_string(), "c")).collect();
        assert_eq!(
            menu_lines(&many, Some(30), MENU_CATEGORIES).len(),
            2 + MENU_CATEGORIES
        );
        // A user's ten categories: all in the submenu, the first five in a flat menu.
        let ten = &many[..10];
        assert_eq!(menu_lines(ten, Some(30), MENU_CATEGORIES).len(), 12);
        assert_eq!(
            menu_lines(ten, Some(30), FLAT_CATEGORIES),
            [
                Line::New,
                Line::To(0),
                Line::To(1),
                Line::To(2),
                Line::To(3),
                Line::To(4),
                Line::Manage
            ]
        );
        assert!(menu_lines(ten, Some(30), 99).len() <= 2 + MENU_CATEGORIES);
        // Every line's entry is declared, and reads back as the same line.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        for line in [
            Line::New,
            Line::To(4),
            Line::Unpin,
            Line::Edit,
            Line::Manage,
            Line::Collapse,
            Line::Expand,
        ] {
            assert_eq!(Line::of(&line.entry()), Some(line));
            assert!(
                p.manifest()
                    .menu
                    .iter()
                    .any(|e| e.id == line.entry() && e.menu == MenuKind::User)
            );
        }
        assert_eq!(Line::of("pin_dm_to_14"), Some(Line::To(14)));
        assert_eq!(Line::of("pin_dm_to_15"), None, "past the menu's lines");
        assert_eq!(Line::of("pin_dm"), None);
    }

    #[test]
    fn a_category_line_is_labelled_with_its_name() {
        let pins = Pins::default();
        pins.update(|c| categories::new_category(c, 10, "Test").is_some());
        assert_eq!(
            pins.menu_label(TO0, "Pin DMs ›"),
            Some("Pin DMs › Test".into())
        );
        assert_eq!(pins.menu_label(TO1, "Pin DMs ›"), None, "no such category");
        assert_eq!(pins.menu_label(NEW, "x"), None);
    }

    #[test]
    fn new_category_pins_the_dm_and_opens_vencords_dialog() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = modal_host();
        click(&p, &mut h, NEW, None, Some(30));
        let cats = stored(&h);
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].name, "Pin Category 1");
        assert_eq!(cats[0].channels, [30]);
        assert_eq!(
            h.kv_get(KV_PINNED),
            Some(j(r#"["30"]"#)),
            "the flat list too"
        );
        let dialog = h.modals.last().expect("the dialog");
        assert_eq!(dialog.id, DIALOG);
        assert_eq!(dialog.title, "New Category");
        // Typed name and colour, then Save.
        ui(
            &p,
            &mut h,
            UiEvent::ModalField {
                modal: DIALOG,
                field: FIELD_NAME,
                value: " Work ",
            },
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalField {
                modal: DIALOG,
                field: FIELD_COLOR,
                value: "#5865F2",
            },
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: SAVE,
            },
        );
        let cats = stored(&h);
        assert_eq!((cats[0].name.as_str(), cats[0].color), ("Work", 0x5865F2));
        // A second new category takes the next number; a menu applied twice adds none.
        click(&p, &mut h, NEW, None, Some(40));
        click(&p, &mut h, NEW, None, Some(40));
        assert_eq!(pins.categories().len(), 2);
        assert_eq!(pins.categories()[1].name, "Pin Category 2");
    }

    #[test]
    fn without_modals_a_new_category_keeps_its_default_name() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        click(&p, &mut h, NEW, None, Some(30));
        assert_eq!(stored(&h)[0].name, "Pin Category 1");
        assert!(h.logs.iter().any(|l| l.contains("no category dialog")));
        // A late button press of no dialog does nothing.
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: DELETE,
            },
        );
        assert_eq!(pins.categories().len(), 1);
    }

    #[test]
    fn the_dialog_moves_deletes_and_keeps_a_bad_colour_out() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = modal_host();
        click(&p, &mut h, NEW, None, Some(10));
        click(&p, &mut h, NEW, None, Some(20));
        // The second one's dialog: up, then a bad colour.
        let buttons: Vec<&str> = h
            .modals
            .last()
            .unwrap()
            .buttons
            .iter()
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(
            buttons,
            [SAVE, UP, DELETE, CANCEL],
            "the last one cannot move down"
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: UP,
            },
        );
        assert_eq!(pins.pinned(), [20, 10]);
        assert_eq!(stored(&h)[0].channels, [20], "written at once");
        let buttons: Vec<&str> = h
            .modals
            .last()
            .unwrap()
            .buttons
            .iter()
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(
            buttons,
            [SAVE, DOWN, DELETE, CANCEL],
            "drawn again in its new place"
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalField {
                modal: DIALOG,
                field: FIELD_COLOR,
                value: "blue",
            },
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: SAVE,
            },
        );
        assert_eq!(pins.categories()[0].color, categories::DEFAULT_COLOR);
        assert_eq!(h.notes.len(), 1, "told the colour was kept");
        // "Edit category" on a pinned DM, then Delete: its pins go with it.
        assert!(pins.shows(MENU_EDIT, 7, None, Some(20)));
        click(&p, &mut h, MENU_EDIT, None, Some(20));
        assert_eq!(h.modals.last().unwrap().title, "Edit Category");
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: DELETE,
            },
        );
        assert_eq!(pins.pinned(), [10]);
        assert_eq!(stored(&h).len(), 1);
        // Closed by the user: a late field goes nowhere.
        click(&p, &mut h, MENU_EDIT, None, Some(10));
        ui(
            &p,
            &mut h,
            UiEvent::ModalClosed {
                modal: DIALOG,
                reason: CloseReason::Escape,
            },
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalField {
                modal: DIALOG,
                field: FIELD_NAME,
                value: "x",
            },
        );
        ui(
            &p,
            &mut h,
            UiEvent::ModalAction {
                modal: DIALOG,
                action: SAVE,
            },
        );
        assert_ne!(pins.categories()[0].name, "x");
    }

    #[test]
    fn the_menu_pins_into_a_category_and_unpins() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        click(&p, &mut h, NEW, None, Some(30));
        click(&p, &mut h, NEW, None, Some(31));
        let v0 = pins.version();
        click(&p, &mut h, TO0, None, Some(10));
        click(&p, &mut h, TO1, None, Some(11));
        assert_eq!(pins.pinned(), [30, 10, 31, 11]);
        assert!(pins.version() > v0);
        assert_eq!(stored(&h)[1].channels, [31, 11], "kept for the next start");
        click(&p, &mut h, MENU_UNPIN, None, Some(30));
        assert_eq!(pins.pinned(), [10, 31, 11]);
        assert_eq!(
            pins.categories().len(),
            2,
            "the category stays, as Vencord's"
        );
    }

    #[test]
    fn a_menu_outside_a_dm_or_of_another_plugin_changes_nothing() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        click(&p, &mut h, NEW, Some(5), Some(30));
        click(&p, &mut h, NEW, None, None);
        assert!(pins.pinned().is_empty());
        assert_eq!(h.notes.len(), 2, "told why");
        click(&p, &mut h, MENU_UNPIN, Some(5), Some(30));
        assert_eq!(h.notes[2].1, h.t("pin-dms-not-a-dm-unpin", &[]));
        h.notes.truncate(2);
        click(&p, &mut h, "copy_user_url", None, Some(30));
        assert!(pins.pinned().is_empty());
        assert_eq!(h.notes.len(), 2);
    }

    #[test]
    fn a_user_menu_without_a_channel_pins_the_users_dm() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        let mut ready = j(r#"{"d":{"private_channels":[
            {"id":"30","type":1,"recipient_ids":["7"]},
            {"id":"31","type":3,"recipient_ids":["8"]}]}}"#);
        p.on_event(
            &mut h,
            Event::Dispatch {
                name: "READY",
                payload: &mut ready,
                extra: &mut Vec::new(),
            },
        );
        assert!(pins.shows(NEW, 7, None, None));
        assert!(!pins.shows(MENU_UNPIN, 7, None, None));
        click(&p, &mut h, NEW, None, None);
        assert_eq!(pins.pinned(), [30], "user 7's DM");
        assert!(!pins.shows(NEW, 7, None, None));
        assert!(pins.shows(MENU_UNPIN, 7, None, None));
        assert!(!pins.shows(NEW, 8, Some(5), None), "not on a server");
        assert!(!pins.shows(MENU_COLLAPSE, 7, None, None), "never in a menu");
        // A user with no one-to-one DM seen: told why.
        let mut created = j(r#"{"d":{"id":"40","type":1,"recipients":[{"id":"9"}]}}"#);
        p.on_event(
            &mut h,
            Event::Dispatch {
                name: "CHANNEL_CREATE",
                payload: &mut created,
                extra: &mut Vec::new(),
            },
        );
        assert_eq!(pins.dm_of(9), Some(40));
        assert_eq!(pins.dm_of(8), None, "a group is not a one-to-one DM");
    }

    #[test]
    fn the_loader_learns_the_dms_from_the_store_and_applies_a_click() {
        let proxy = Arc::new(Pins::default());
        proxy.see_dm(Some(1), 7, 30);
        let loader = Pins::default();
        loader.update(|c| {
            c.push(Category::new("1", "A"));
            true
        });
        assert!(!loader.click_now(TO0, 7, None, None), "DM unknown");
        loader.refresh_dms(Some(proxy.dms_value()));
        assert_eq!(loader.dm_of(7), Some(30));
        assert!(!loader.click_now(TO0, 7, Some(5), None), "on a server");
        assert!(loader.click_now(TO0, 7, None, None));
        assert!(loader.shows(MENU_UNPIN, 7, None, None));
        assert!(!loader.click_now(TO0, 7, None, None), "already");
        assert!(
            !loader.click_now(NEW, 7, None, None),
            "the plugin's to make"
        );
        assert!(loader.click_now(MENU_COLLAPSE, 7, None, None));
        assert!(
            !loader.click_now(MENU_COLLAPSE, 7, None, None),
            "idempotent"
        );
        assert!(loader.click_now(MENU_EXPAND, 7, None, None));
        assert!(loader.click_now(MENU_UNPIN, 7, None, None));
        assert!(loader.pinned().is_empty());
        assert!(!loader.click_now(MENU_UNPIN, 7, None, None), "twice");
    }

    #[test]
    fn a_click_the_loader_applied_first_is_still_written_by_the_plugin() {
        // In an in-process launch both share one model.
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        click(&p, &mut h, NEW, None, Some(30));
        assert!(pins.click_now(MENU_COLLAPSE, 0, None, Some(30)));
        click(&p, &mut h, MENU_COLLAPSE, None, Some(30));
        assert!(stored(&h)[0].collapsed);
    }

    #[test]
    fn a_refresh_takes_the_stores_categories_else_its_flat_pins() {
        let pins = Pins::default();
        pins.refresh(None, Some(j(r#"["5"]"#)));
        assert_eq!(pins.pinned(), [5]);
        assert_eq!(pins.categories()[0].name, categories::MIGRATED_NAME);
        let v = pins.version();
        pins.refresh(None, None);
        assert_eq!((pins.pinned(), pins.version()), (vec![5], v));
        let mut cat = Category::new("3", "B");
        cat.channels = vec![8, 9];
        pins.refresh(
            Some(categories::categories_value(&[cat])),
            Some(j(r#"["5"]"#)),
        );
        assert_eq!(pins.pinned(), [8, 9], "the categories win");
        pins.refresh(Some(j("[]")), None);
        assert!(pins.pinned().is_empty());
    }

    #[test]
    fn the_flat_pins_of_before_become_the_category_pinned_and_are_written() {
        let ready = |p: &PinDms, h: &mut Rec| {
            let mut payload = j(r#"{"op":0,"t":"READY","d":{}}"#);
            feed_ready(p, h, &mut payload);
        };
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default().with(SETTING_PINNED, Val::Str("12, 34,12".into()));
        ready(&p, &mut h);
        assert_eq!(pins.pinned(), [12, 34]);
        let cats = stored(&h);
        assert_eq!(cats[0].name, categories::MIGRATED_NAME);
        assert_eq!(cats[0].channels, [12, 34]);

        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default().with(SETTING_PINNED, Val::Str("12".into()));
        h.kv_set(KV_PINNED, j(r#"["56"]"#));
        ready(&p, &mut h);
        assert_eq!(pins.pinned(), [56], "the store wins");

        // Nothing pinned: nothing written.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        let mut h = Rec::default();
        ready(&p, &mut h);
        assert_eq!(h.kv_get(KV_CATEGORIES), None);
    }

    #[test]
    fn saved_pins_are_taken_once_before_any_event() {
        let pins = Pins::default();
        assert!(pins.load_saved(None, Some(j(r#"["56","78"]"#)), Some(Val::Str("12".into()))));
        assert_eq!(pins.pinned(), [56, 78], "the store wins");
        let version = pins.version();
        assert!(
            !pins.load_saved(None, Some(j(r#"["90"]"#)), None),
            "read once"
        );
        assert_eq!(pins.version(), version);

        let pins = Arc::new(Pins::default());
        assert!(pins.load_saved(None, None, Some(Val::Str("12".into()))));
        // The plugin's own first read then keeps them, whatever its host says.
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["34"]"#));
        click(&p, &mut h, "copy_user_url", None, Some(30));
        assert_eq!(pins.pinned(), [12]);
    }

    #[test]
    fn a_header_goes_above_each_categorys_first_listed_dm() {
        let pins = Pins::default();
        pins.update(|c| {
            let mut a = Category::new("1", "A");
            a.channels = vec![10, 11];
            let mut b = Category::new("2", "B");
            b.channels = vec![20, 21];
            b.collapsed = true;
            b.color = 0x123456;
            c.extend([a, b]);
            true
        });
        let header = |ch| pins.row(ch).and_then(|r| r.header);
        assert_eq!(header(10).unwrap().name, "A");
        assert_eq!(header(11), None);
        let b = pins.row(20).unwrap();
        assert_eq!((b.index, b.hidden), (1, true));
        assert_eq!(
            b.header,
            Some(Header {
                name: "B".into(),
                color: 0x123456,
                collapsed: true
            })
        );
        assert!(pins.row(21).unwrap().hidden);
        assert_eq!(pins.row(99), None, "not pinned");
        // DM 10 is not in the list: the header moves to 11.
        pins.note_listed(&[11, 20, 21, 5]);
        assert_eq!(header(10), None);
        assert_eq!(header(11).unwrap().name, "A");
        assert_eq!(pins.header_channel(0), Some(11));
        assert_eq!(pins.header_channel(1), Some(20));
        assert_eq!(pins.header_channel(2), None);
    }

    /// Live, Stable 2.0.101321: an opened category showed its other DMs seconds late, since the
    /// loader's store reads put the collapsed category back until the proxy wrote the click.
    #[test]
    fn a_store_read_older_than_a_click_is_skipped_until_it_shows_the_click() {
        let pins = Pins::default();
        pins.update(|c| {
            let mut a = Category::new("1", "A");
            a.channels = vec![10, 11];
            a.collapsed = true;
            c.push(a);
            true
        });
        let stored = |collapsed: bool| {
            let mut a = Category::new("1", "A");
            a.channels = vec![10, 11];
            a.collapsed = collapsed;
            Some(categories::categories_value(&[a]))
        };
        assert!(pins.click_now(MENU_EXPAND, 0, None, Some(10)));
        let v = pins.version();
        let now = Instant::now();
        assert_eq!(
            pins.refresh_at(stored(true), None, now),
            Refreshed::KeptClick
        );
        assert!(!pins.categories()[0].collapsed);
        assert_eq!(pins.version(), v);
        // The store catches up: the hold ends, nothing changes.
        assert_eq!(pins.refresh_at(stored(false), None, now), Refreshed::Took);
        assert_eq!(pins.version(), v);
        // Later edits from the store (the dialog) are taken at once.
        assert_eq!(pins.refresh_at(stored(true), None, now), Refreshed::Took);
        assert!(pins.categories()[0].collapsed);
        // A click the store never shows gives way after HOLD.
        assert!(pins.click_now(MENU_EXPAND, 0, None, Some(10)));
        assert_eq!(
            pins.refresh_at(stored(true), None, now),
            Refreshed::KeptClick
        );
        assert_eq!(
            pins.refresh_at(stored(true), None, now + 2 * HOLD),
            Refreshed::ClickExpired
        );
        assert!(pins.categories()[0].collapsed);
    }

    #[test]
    fn a_collapsed_categorys_rows_but_its_header_go_to_the_end() {
        let mut a = Category::new("1", "A");
        a.channels = vec![10, 11, 12];
        a.collapsed = true;
        let mut b = Category::new("2", "B");
        b.channels = vec![20, 21];
        let cats = vec![a.clone(), b.clone()];
        // DM 10 is not listed: the header is on 11, 12 goes after the unpinned 5 and 6.
        assert_eq!(
            section_order(&[5, 21, 6, 12, 20, 11], &cats),
            Some(vec![11, 20, 21, 5, 6, 12])
        );
        // Same length, same ids, whatever moves.
        let ids = [1, 10, 2, 11, 12, 20, 21, 3];
        let mut out = section_order(&ids, &cats).unwrap();
        assert_eq!(out, [10, 20, 21, 1, 2, 3, 11, 12]);
        out.sort_unstable();
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        assert_eq!(out, sorted);
        // Open categories: the plain pin order.
        a.collapsed = false;
        let open = vec![a, b];
        assert_eq!(
            section_order(&ids, &open),
            order(&ids, &[10, 11, 12, 20, 21])
        );
        // Nothing to move.
        assert_eq!(section_order(&[10, 11, 12, 20, 21, 1], &open), None);
        assert_eq!(section_order(&[1, 2], &cats), None);
        // A collapsed category with one listed DM keeps it in place under its header.
        assert_eq!(section_order(&[11, 20, 21, 1], &cats), None);
    }

    /// One event of the gateway, as the account of `h`.
    fn feed(p: &PinDms, h: &mut Rec, name: &'static str, d: &str) {
        let mut payload = j(&format!(r#"{{"op":0,"s":2,"t":"{name}","d":{d}}}"#));
        p.on_event(
            h,
            Event::Dispatch {
                name,
                payload: &mut payload,
                extra: &mut Vec::new(),
            },
        );
    }

    fn tick(p: &PinDms, h: &mut Rec) {
        let mut tick = Rec::timer_frame(OWNERS_TAG);
        p.on_event(
            h,
            Event::Dispatch {
                name: TIMER_EVENT,
                payload: &mut tick,
                extra: &mut Vec::new(),
            },
        );
    }

    /// A `READY` of `account` with the DM 10 and the group chats `groups`.
    fn ready_with_groups(account: u64, groups: &[u64]) -> Val {
        let mut r = ready_of(account, &[(10, 7)]);
        let d = r.get_mut("d").unwrap();
        let mut channels = d.get("private_channels").unwrap().as_list().to_vec();
        channels.extend(groups.iter().map(|g| {
            j(&format!(
                r#"{{"id":"{g}","type":3,"recipient_ids":["7","8"]}}"#
            ))
        }));
        d.set("private_channels", Val::List(channels));
        r
    }

    /// A click in a group chat's menu, which names no user.
    fn group_click(p: &PinDms, h: &mut Rec, entry: &str, group: u64) {
        p.on_event(
            h,
            Event::Ui(UiEvent::UserMenuAction {
                entry,
                user_id: 0,
                guild_id: None,
                channel_id: Some(group),
            }),
        );
    }

    /// The DM 10 and the group 50 of account 1, in one category.
    fn dm_and_group() -> (PinDms, Rec) {
        let mut h = Rec {
            self_id: Some(1),
            ..Rec::default()
        };
        let p = PinDms::with_model(Arc::new(Pins::default()));
        feed_ready(&p, &mut h, &mut ready_with_groups(1, &[50]));
        click(&p, &mut h, NEW, None, Some(10));
        group_click(&p, &mut h, TO0, 50);
        assert_eq!(p.pins.pinned(), [10, 50]);
        (p, h)
    }

    #[test]
    fn a_group_chat_is_pinned_moved_and_unpinned_like_a_dm() {
        let (p, mut h) = dm_and_group();
        assert_eq!(stored(&h)[0].channels, [10, 50], "one category for both");
        assert_eq!(h.kv_get(KV_GROUPS), Some(j(r#"["50"]"#)), "the DM is none");
        assert!(h.kv_get(KV_SAVED).unwrap().get("50").is_none());
        // Its row, its header and its menu are a DM's.
        p.pins.note_listed(&[30, 50]);
        let row = p.pins.row(50).unwrap();
        assert!(row.header.is_some(), "the first listed one of its category");
        assert_eq!(p.pins.header_channel(0), Some(50));
        assert_eq!(p.pins.section_order(&[30, 50]), Some(vec![50, 30]));
        assert!(p.pins.shows(MENU_UNPIN, 0, None, Some(50)));
        assert!(!p.pins.shows(MENU_NEW, 0, None, Some(50)));
        assert!(p.pins.shows(MENU_NEW, 0, None, Some(51)), "another group");
        // Moved: out, then into a category of its own.
        group_click(&p, &mut h, MENU_UNPIN, 50);
        assert_eq!(p.pins.pinned(), [10]);
        assert_eq!(h.kv_get(KV_GROUPS), Some(j("[]")));
        group_click(&p, &mut h, NEW, 50);
        let cats = stored(&h);
        assert_eq!(
            (&cats[0].channels[..], &cats[1].channels[..]),
            (&[10][..], &[50][..])
        );
        assert_eq!(h.rest_calls.len(), 0, "no DM is looked up for a group");
    }

    #[test]
    fn a_group_left_loses_its_pin_and_a_closed_dm_keeps_it() {
        let (p, mut h) = dm_and_group();
        feed(&p, &mut h, "CHANNEL_DELETE", r#"{"id":"10","type":1}"#);
        assert_eq!(p.pins.pinned(), [10, 50], "a DM is only closed");
        feed(&p, &mut h, "CHANNEL_DELETE", r#"{"id":"51","type":3}"#);
        assert_eq!(p.pins.pinned(), [10, 50], "a group that is not pinned");
        feed(&p, &mut h, "CHANNEL_DELETE", r#"{"id":"50","type":3}"#);
        assert_eq!(p.pins.pinned(), [10]);
        assert_eq!(stored(&h)[0].channels, [10]);
        assert_eq!(h.kv_get(KV_GROUPS), Some(j("[]")));
        assert!(h.kv_get(KV_OWNERS).unwrap().get("50").is_none());
        // The next start brings the DM back, never the group.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        let extra = feed_ready(&p, &mut h, &mut ready_of(1, &[]));
        assert_eq!(brought(&extra), [10]);
    }

    #[test]
    fn a_group_left_while_phoecord_was_off_loses_its_pin_once_discord_says_so() {
        for (status, body, pinned) in [
            (404, "{}", &[10][..]),
            (403, "{}", &[10]),
            (500, "{}", &[10, 50]),
            (200, r#"{"id":"50","type":3}"#, &[10, 50]),
        ] {
            let (_, h) = dm_and_group();
            let mut h = h.answer("GET", "/channels/50", status, body);
            let p = PinDms::with_model(Arc::new(Pins::default()));
            let extra = feed_ready(&p, &mut h, &mut ready_with_groups(1, &[]));
            assert!(extra.is_empty(), "a group is never brought back");
            assert_eq!(p.pins.pinned(), [10, 50], "a short list proves nothing");
            assert_eq!(h.scheduled, [(OWNERS_MS, OWNERS_TAG.to_string())]);
            tick(&p, &mut h);
            assert_eq!(p.pins.pinned(), pinned, "status {status}");
            assert!(h.dispatched.is_empty());
        }
    }

    #[test]
    fn a_group_ready_supplemental_names_is_not_asked_about() {
        let (_, mut h) = dm_and_group();
        let p = PinDms::with_model(Arc::new(Pins::default()));
        feed_ready(&p, &mut h, &mut ready_with_groups(1, &[]));
        feed(
            &p,
            &mut h,
            "READY_SUPPLEMENTAL",
            r#"{"lazy_private_channels":[{"id":"50","type":3,"recipient_ids":["7"]}]}"#,
        );
        tick(&p, &mut h);
        assert!(h.rest_calls.is_empty(), "{:?}", h.rest_calls);
        assert_eq!(p.pins.pinned(), [10, 50]);
    }

    #[test]
    fn a_group_another_account_is_still_in_stays_pinned() {
        let (p, mut h) = dm_and_group();
        h.self_id = Some(2);
        feed_ready(&p, &mut h, &mut ready_with_groups(2, &[50]));
        h.self_id = Some(1);
        feed(&p, &mut h, "CHANNEL_DELETE", r#"{"id":"50","type":3}"#);
        assert_eq!(p.pins.pinned(), [10, 50]);
        h.self_id = Some(2);
        feed(&p, &mut h, "CHANNEL_DELETE", r#"{"id":"50","type":3}"#);
        assert_eq!(p.pins.pinned(), [10]);
    }
}
