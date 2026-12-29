//! An open server folder's servers in a column of their own beside the server list
//! (BetterFolders).
//!
//! The client's list stays where it is, half as wide as its box, and shows an open folder like a
//! closed one. The other half is a `div` of PhoeCord's that scrolls and holds each open folder
//! drawn once more by the client's own drawer ([`crate::hooks::server_list`]), so clicks, menus,
//! drags, tooltips and badges are the client's own.
//!
//! - In the list an open folder is drawn as closed: the drawer is told so ([`contains`]), or,
//!   without `keepIcons`, draws it open with the area its servers are in hidden ([`area`]).
//! - The folder opens at once in both places ([`transition`]): they share the client's animation,
//!   which would start over for each.
//! - The room comes from [`sidebar_widths`]: the list's box and what lies beside it are told of a
//!   list twice as wide while a folder is open. The column is drawn from the frame on in which
//!   the box is that wide.
//! - The settings that open and close folders by themselves
//!   ([`phoecord_plugins::better_folders::Settings::toggles`]) run what a click on the folder
//!   runs (`locate::folder_switch`), before the list's render ([`follow`]).
//!
//! - With `serverColumns` above 1 the list itself is a grid of that many columns
//!   ([`crate::hooks::server_grid`]), and the open folders' column lies right of it.
//!
//! With the list in a row (HorizontalServerList) an open folder has its servers beside it
//! already: there is no column and no grid, the settings that open and close folders work.
//!
//! All of the column is put in at start with the plugin on, or none. What fails later turns it
//! off for the run ([`give_up`]): the list draws its folders as before with the next frame.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.

use crate::hooks::element::{Builders, Child, intern};
use crate::hooks::element_rules::layout::{Style, base_of, children, gpui_px, zoomed};
use crate::hooks::element_rules::{FOUND, refresh};
use crate::hooks::folder_nodes::Part;
use crate::hooks::server_grid;
use crate::hooks::server_row::{self, AreaFn, Captures, ContainsFn, Element, TransitionFn};
use crate::hooks::sidebar_widths;
use crate::log::Logger;
use phoecord_plugins::better_folders::{Folder, PLUGIN_ID, Seen, Settings};
use phoecord_sigs::locate::folder_switch::FolderSwitch;
use phoecord_sigs::locate::server_row::Folders;
use phoecord_sigs::targets::ServerRow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The plugin's id.
pub const PLUGIN: &str = PLUGIN_ID;
/// The id of the column, for theme rules too.
pub const ID: &str = "phoecord-folder-column";

const POSITION_ABSOLUTE: u8 = 1;
const DISPLAY_FLEX: u8 = 1;
const DISPLAY_NONE: u8 = 3;
const FLEX_COLUMN: u8 = 1;
const OVERFLOW_SCROLL: u8 = 3;

/// A click on a folder: `fn(&&u64, &mut Rail, window, &mut Context<Rail>)`; the first is the
/// closure's captures, which hold a reference to the id.
type ToggleFn = unsafe extern "C-unwind" fn(*const *const u64, usize, usize, usize);

/// What the settings that open and close folders run on.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// The click, as an address of this process, and where a server keeps its id.
    pub switch: FolderSwitch,
    /// Where `Rail` keeps the open server: a tag, then its id.
    pub open_server: isize,
}

/// What the column runs on, as addresses of this process.
struct Live {
    builders: Builders,
    folders: Folders,
    settings: Settings,
    rules: Option<Rules>,
    /// Whether the column's own detours are prepared.
    column: bool,
}

static LIVE: OnceLock<Live> = OnceLock::new();
/// Whether what [`prepare`] prepared is in.
static ON: AtomicBool = AtomicBool::new(false);
/// Whether something failed: the list draws its folders itself for the rest of the run.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// The same for the settings that open and close folders.
static RULES_BROKEN: AtomicBool = AtomicBool::new(false);

static CONTAINS: AtomicUsize = AtomicUsize::new(0);
static AREA: AtomicUsize = AtomicUsize::new(0);
static TRANSITION: AtomicUsize = AtomicUsize::new(0);

/// What is being drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Drawing {
    /// Nothing of the list.
    #[default]
    Nothing,
    /// The list itself, or an entry of it, of the `Rail` whose set of open folders is at `open`.
    List { open: usize },
    /// A folder of the column.
    Column,
}

thread_local! {
    static DRAWING: Cell<Drawing> = const { Cell::new(Drawing::Nothing) };
    /// The boxed `Interactivity` of the server area last made for the column, which stays where
    /// it is as the `Div` is moved into an element.
    static AREA_MADE: Cell<usize> = const { Cell::new(0) };
    /// Whether the folder drawn for the column shows its servers alone, for [`hide_part`].
    static ONLY_SERVERS: Cell<bool> = const { Cell::new(false) };
    /// The number and the mark the list last handed its drawer for each folder.
    static BADGES: RefCell<HashMap<u64, [usize; 2]>> = RefCell::new(HashMap::new());
    /// The folders and the server at the last render, for the rules.
    static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) };
    /// Whether the list's last render was with the column.
    static WAS: Cell<bool> = const { Cell::new(false) };
}

/// Puts what was being drawn back, when the client's drawer unwinds, too.
pub struct Drawn(Drawing);

impl Drawn {
    fn now(drawing: Drawing) -> Drawn {
        Drawn(DRAWING.replace(drawing))
    }
}

impl Drop for Drawn {
    fn drop(&mut self) {
        let _ = DRAWING.try_with(|drawing| drawing.set(self.0));
    }
}

/// The plugin's settings when it is on.
pub fn configured(config: &phoecord_transport::config::Config) -> Option<Settings> {
    use phoecord_core::Val;
    config.is_enabled(PLUGIN).then(|| {
        let table = config.plugins.get(PLUGIN);
        Settings::read(|key| {
            let value = table?.get(key)?;
            value
                .as_bool()
                .map(Val::Bool)
                .or_else(|| value.as_integer().map(Val::Int))
        })
    })
}

/// Whether open folders are drawn in the column.
fn active() -> bool {
    ON.load(Ordering::Relaxed)
        && !BROKEN.load(Ordering::Relaxed)
        && LIVE.get().is_some_and(|live| live.column)
        && FOUND.get().is_some()
        && sidebar_widths::can_widen()
}

/// Turns the column off for the rest of the run, with one line in the log.
fn give_up(why: &str) {
    if BROKEN.swap(true, Ordering::AcqRel) {
        return;
    }
    sidebar_widths::widen(0);
    Logger::from_env().log(&format!(
        "{PLUGIN}: no column for this run ({why}); a folder opens in the server list"
    ));
    refresh::want();
}

/// Runs the column's own work, and turns it off if it panics: a panic must not reach the client.
fn guard<T>(what: &str, work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work))
        .map_err(|_| give_up(&format!("a panic while {what}")))
        .ok()
}

/// Prepares the column's detours in `set` when `column`, not active until the set is installed
/// and [`installed`] says so. On an error the caller rolls the set back.
///
/// # Safety
/// `found` and `rules` are what the structural locators found in this image, their code as
/// addresses of this process, and `builders` the client's own functions.
pub unsafe fn prepare(
    set: &mut crate::hook::HookSet,
    found: &ServerRow,
    rules: Option<Rules>,
    builders: Builders,
    settings: Settings,
    column: bool,
) -> Result<(), String> {
    if column {
        let hooks: [(usize, usize, &AtomicUsize); 3] = [
            (
                found.folders.contains,
                contains as ContainsFn as usize,
                &CONTAINS,
            ),
            (
                found.area,
                if found.area_node {
                    area_node as server_row::AreaNodeFn as usize
                } else {
                    area as AreaFn as usize
                },
                &AREA,
            ),
            (
                found.transition,
                transition as TransitionFn as usize,
                &TRANSITION,
            ),
        ];
        for (target, detour, original) in hooks {
            // SAFETY: forwarded from the caller's contract; each detour has its target's
            // signature and passes every argument on.
            let hook = unsafe { set.add(target as *const (), detour as *const ()) }
                .map_err(|e| format!("{target:#x}: {e}"))?;
            // Before the set is installed, so a detour never runs without it.
            original.store(hook.original() as usize, Ordering::Release);
        }
    }
    let live = Live {
        builders,
        folders: found.folders,
        settings,
        rules,
        column,
    };
    LIVE.set(live).map_err(|_| "prepared twice".to_owned())
}

/// Said once the set the hooks were prepared in is installed.
pub fn installed() {
    ON.store(LIVE.get().is_some(), Ordering::Release);
    if let Some(live) = LIVE.get().filter(|live| live.column) {
        crate::hooks::server_grid::set_columns(live.settings.server_columns);
    }
    refresh::want();
}

/// One line in the log on whether open folders get a column, once everything it needs was tried.
pub fn report(log: &Logger) {
    let Some(live) = LIVE
        .get()
        .filter(|live| ON.load(Ordering::Acquire) && live.column)
    else {
        return;
    };
    let why = if FOUND.get().is_none() {
        "the elements' styles were not found"
    } else if !sidebar_widths::can_widen() {
        "the server list cannot be made wider"
    } else {
        let rules = match live.rules {
            Some(_) => "with",
            None => "without",
        };
        let columns = live.settings.server_columns;
        if columns > 1 {
            log.log(&format!("{PLUGIN}: the server list has {columns} columns"));
        }
        if !live.settings.sidebar {
            return;
        }
        return log.log(&format!(
            "{PLUGIN}: an open folder has its own column, {rules} folders that open and close by \
             themselves"
        ));
    };
    log.log(&format!(
        "{PLUGIN}: no column ({why}); a folder opens in the server list"
    ));
}

/// The client's own `contains(&set, &id)`.
///
/// # Safety
/// `set` is the live set of open folders, on the thread that owns it.
unsafe fn is_open(live: &Live, set: usize, id: u64) -> bool {
    let own = match CONTAINS.load(Ordering::Acquire) {
        0 => live.folders.contains,
        original => original,
    };
    // SAFETY: forwarded; the client's function or its trampoline.
    unsafe { std::mem::transmute::<usize, ContainsFn>(own)(set, &raw const id) }
}

/// Whether a folder is open, which the list is told it is not while it draws with `keepIcons`
/// and while it reckons with its entries' heights.
unsafe extern "C-unwind" fn contains(set: usize, id: *const u64) -> bool {
    let hidden = DRAWING.try_with(Cell::get).unwrap_or_default() == Drawing::List { open: set };
    if hidden {
        return false;
    }
    // SAFETY: the client's own call.
    unsafe { std::mem::transmute::<usize, ContainsFn>(CONTAINS.load(Ordering::Acquire))(set, id) }
}

/// Hides a folder's backdrop and tile in a column that shows the servers alone, as the drawer adds
/// the node `child` ([`crate::hooks::folder_nodes`]): what [`only_servers`] does for `Div`s.
///
/// # Safety
/// `child` is a live node handle the drawer is building, on its UI thread.
pub(crate) unsafe fn hide_part(part: Part, child: &mut usize) {
    if !matches!(part, Part::Backdrop | Part::Tile)
        || !ONLY_SERVERS.try_with(Cell::get).unwrap_or_default()
        || DRAWING.try_with(Cell::get).unwrap_or_default() != Drawing::Column
        || !active()
    {
        return;
    }
    guard("hiding a folder's part", || {
        // SAFETY: the caller's handle.
        if let Some(style) = unsafe { server_row::node_style(child) } {
            style.set(style.at.display, DISPLAY_NONE);
        }
    });
}

/// [`area`] where the area is a node (Canary 2.0.102272 and later): hidden as it is made where the
/// folder is drawn open without its servers.
unsafe extern "C-unwind" fn area_node(node: usize, args: *const Captures) -> usize {
    let drawing = DRAWING.try_with(Cell::get).unwrap_or_default();
    let ours = drawing != Drawing::Nothing && active();
    let rest = Captures::rest();
    let args = if ours { &raw const rest } else { args };
    // SAFETY: the client's own call, or live references read during it.
    let mut returned = unsafe {
        std::mem::transmute::<usize, server_row::AreaNodeFn>(AREA.load(Ordering::Acquire))(
            node, args,
        )
    };
    if ours && returned != 0 && drawing != Drawing::Column {
        guard("placing a folder's servers", || {
            // SAFETY: the node the closure just returned to its drawer.
            if let Some(style) = unsafe { server_row::node_style(&mut returned) } {
                style.set(style.at.display, DISPLAY_NONE);
            }
        });
    }
    returned
}

unsafe extern "C-unwind" fn area(out: usize, div: usize, args: *const Captures) -> usize {
    let drawing = DRAWING.try_with(Cell::get).unwrap_or_default();
    let ours = drawing != Drawing::Nothing && active();
    // At rest the closure looks at nothing but the first flag.
    let rest = Captures::rest();
    let args = if ours { &raw const rest } else { args };
    // SAFETY: the client's own call, or live references read during it.
    let returned = unsafe {
        std::mem::transmute::<usize, AreaFn>(AREA.load(Ordering::Acquire))(out, div, args)
    };
    if ours && returned != 0 {
        guard("placing a folder's servers", || {
            let Some(found) = FOUND.get() else {
                return;
            };
            // SAFETY: the closure just returned the live server area to its drawer, a `Div`,
            // which boxes its `Interactivity`.
            unsafe {
                if drawing == Drawing::Column {
                    let at = (returned + found.rules.div.interactivity) as *const usize;
                    AREA_MADE.set(at.read_unaligned());
                } else if let Some(style) = base_of(returned, found) {
                    style.set(style.at.display, DISPLAY_NONE);
                }
            }
        });
    }
    returned
}

/// Where the transition says whether the folder's servers are drawn at all, after its two progress
/// values.
const SHOWN: usize = 8;

/// The folder's open transition, settled at its end. The client keeps one for the folder in the
/// list and in the column, so it is always told that the folder is open, and each drawer gets what
/// it asked for.
unsafe extern "C-unwind" fn transition(
    out: usize,
    id: usize,
    open: usize,
    cx: usize,
    window: usize,
    config: usize,
) -> usize {
    let ours = DRAWING.try_with(Cell::get).unwrap_or_default() != Drawing::Nothing && active();
    let told = if ours { 1 } else { open };
    // SAFETY: the client's own call; `open` is a `bool` in the low byte.
    let returned = unsafe {
        std::mem::transmute::<usize, TransitionFn>(TRANSITION.load(Ordering::Acquire))(
            out, id, told, cx, window, config,
        )
    };
    if ours && returned != 0 {
        // SAFETY: the locator found the transition writing these fields of what it returns.
        unsafe {
            server_row::settle(returned, open & 0xFF != 0);
            // The client draws a server's icon in one place: small in a closed folder or in an open
            // folder's server area. It goes by the first progress value of whoever drew the folder
            // last, which is the list. So the list says the icons are in the area, which it makes
            // too and `area` hides, and only its second value has the folder closed.
            (returned as *mut f32).write_unaligned(1.0);
            ((returned + SHOWN) as *mut u8).write(1);
        }
    }
    returned
}

/// Before the list's render: opens and closes the folders the settings say, as a click would.
/// Whether the list has to measure its entries anew, as open folders are drawn otherwise now.
///
/// # Safety
/// `rail`, `window` and `cx` are the ones the list is rendered with now, on the UI thread, before
/// the render.
pub unsafe fn follow(rail: usize, window: usize, cx: usize) -> bool {
    let Some(live) = LIVE.get().filter(|_| ON.load(Ordering::Acquire)) else {
        return false;
    };
    if let Some(rules) = live
        .rules
        .filter(|_| rail != 0 && live.settings.has_rules() && !RULES_BROKEN.load(Ordering::Relaxed))
    {
        // SAFETY: forwarded from the caller's contract.
        let ran = catch_unwind(AssertUnwindSafe(|| unsafe {
            obey(live, rules, rail, window, cx);
        }));
        if ran.is_err() {
            RULES_BROKEN.store(true, Ordering::Release);
            Logger::from_env().log(&format!(
                "{PLUGIN}: folders do not open and close by themselves for this run (a panic)"
            ));
        }
    }
    let now = active();
    WAS.replace(now) != now
}

/// # Safety
/// As [`follow`], with `rules` found in this image.
unsafe fn obey(live: &Live, rules: Rules, rail: usize, window: usize, cx: usize) {
    // SAFETY: the live list; its folders are read before any is toggled.
    let (Some(folders), Some(server)) = (unsafe {
        (
            folders_of(live, rail, Some(rules.switch.server_id)),
            server_of(rail, rules.open_server),
        )
    }) else {
        return;
    };
    if folders.is_empty() {
        // Not signed in yet, or an account without folders.
        return;
    }
    let before = SEEN.with_borrow(Clone::clone);
    let folders: Vec<Folder> = folders.into_iter().map(|(_, folder)| folder).collect();
    let toggles = live.settings.toggles(before.as_ref(), server, &folders);
    let open = folders
        .iter()
        .filter(|folder| folder.open != toggles.contains(&folder.id))
        .map(|folder| folder.id)
        .collect();
    let ids = folders.iter().map(|folder| folder.id).collect();
    // Kept first: what a toggle does must not be answered with another.
    SEEN.set(Some(Seen {
        folders: ids,
        open,
        server,
    }));
    for id in toggles {
        let captures = &raw const id;
        // SAFETY: the click's own arguments: captures that refer to the id, both alive during the
        // call, the list, and the window and context its render has now.
        unsafe {
            std::mem::transmute::<usize, ToggleFn>(rules.switch.toggle)(
                &raw const captures,
                rail,
                window,
                cx,
            );
        }
    }
}

/// The server on screen, as the list at `rail` keeps it: `Some(None)` at home.
///
/// # Safety
/// `rail` is live, with an `Option<u64>` at `field`.
unsafe fn server_of(rail: usize, field: isize) -> Option<Option<u64>> {
    let at = rail.checked_add_signed(field)? as *const u64;
    // SAFETY: the caller's list.
    let [tag, id] = unsafe { at.cast::<[u64; 2]>().read_unaligned() };
    match tag {
        0 => Some(None),
        1 => Some(Some(id)),
        _ => None,
    }
}

/// The folders of the list at `rail` with their entries' places, and their servers when the
/// place of a server's id is given.
///
/// # Safety
/// `rail` is the live list, on the UI thread.
unsafe fn folders_of(
    live: &Live,
    rail: usize,
    server_id: Option<isize>,
) -> Option<Vec<(usize, Folder)>> {
    // SAFETY: forwarded; every read is bounded by the vectors' own counts.
    unsafe {
        let (_, count) = server_row::vec_of(rail, live.folders.entries)?;
        let mut found = Vec::new();
        for index in 0..count {
            let Some((tile, (id, set))) = server_row::folder_of(rail, &live.folders, index) else {
                continue;
            };
            let mut servers = Vec::new();
            if let Some(server_id) = server_id {
                let (at, count) = server_row::vec_of(tile, live.folders.servers + 8)?;
                for server in 0..count {
                    let server = *((at + server * 8) as *const usize);
                    let id = server
                        .checked_add_signed(server_id)
                        .filter(|_| server != 0)?;
                    servers.push((id as *const u64).read_unaligned());
                }
            }
            found.push((
                index,
                Folder {
                    id,
                    open: is_open(live, set, id),
                    servers,
                },
            ));
        }
        Some(found)
    }
}

/// Said before the client's own drawing of the list at `rail`, until the value is dropped.
pub fn list(rail: usize) -> Option<Drawn> {
    let live = LIVE
        .get()
        .filter(|live| rail != 0 && live.settings.sidebar && active())?;
    let open = rail.checked_add_signed(live.folders.open)?;
    Some(Drawn::now(Drawing::List { open }))
}

/// As [`list`], before entry `index` is drawn with a number and a mark, which the column shows on
/// the folder too: whether they changed comes with it.
///
/// # Safety
/// `rail` is the live list, on the UI thread inside the drawer's call.
pub unsafe fn entry(
    rail: usize,
    index: usize,
    count: usize,
    marked: usize,
) -> Option<(Drawn, bool)> {
    let live = LIVE
        .get()
        .filter(|live| rail != 0 && live.settings.sidebar && active())?;
    if DRAWING.get() == Drawing::Column {
        return None;
    }
    // The small arguments ride in whole registers, their rest stale.
    let badges = [count & 0xFFFF_FFFF, marked & 0xFF];
    let changed = guard("reading a folder's badges", || {
        // SAFETY: forwarded from the caller's contract.
        let folder = unsafe { server_row::folder_of(rail, &live.folders, index) };
        let Some((_, (id, _))) = folder else {
            return false;
        };
        let old = BADGES.with_borrow_mut(|kept| kept.insert(id, badges));
        old.unwrap_or_default() != badges
    })?;
    let open = if live.settings.keep_icons {
        rail.checked_add_signed(live.folders.open)?
    } else {
        // It is drawn open, and `area` hides its servers.
        0
    };
    Some((Drawn::now(Drawing::List { open }), changed))
}

/// Adds the column to the finished `Div` of the list at `out`, inside its render, each open folder
/// drawn by `draw` as the list would; with `serverColumns` puts the list in a grid first.
///
/// # Safety
/// `out` holds the render's finished `Div` of the list at `rail`, drawn in `window`, on the
/// drawing thread; `draw` runs the client's drawer with an entry's place, its number, mark and
/// media state, and hands back the element it made.
pub unsafe fn wrap(
    out: usize,
    rail: usize,
    window: usize,
    draw: impl Fn(usize, [usize; 3]) -> Option<Element>,
) {
    let Some(live) = LIVE.get().filter(|_| out != 0 && rail != 0 && active()) else {
        return;
    };
    guard("building the column", || {
        let open: Vec<_> = if live.settings.sidebar {
            // SAFETY: forwarded from the caller's contract.
            let Some(folders) = (unsafe { folders_of(live, rail, None) }) else {
                return give_up("the server list could not be read");
            };
            folders
                .into_iter()
                .filter(|(_, folder)| folder.open)
                .map(|(index, folder)| (index, folder.id))
                .collect()
        } else {
            Vec::new()
        };
        let columns = u32::from(server_grid::columns());
        let extra = columns - 1 + u32::from(!open.is_empty());
        if sidebar_widths::widen(extra) {
            // The list's box and the lists beside it are made anew with the next frame.
            refresh::want_frame();
        }
        if sidebar_widths::boxed() != extra {
            return;
        }
        let grid = columns > 1
            && sidebar_widths::rail().is_some_and(|px| {
                // SAFETY: as above.
                unsafe {
                    server_grid::wrap(&live.builders, &live.folders, out, rail, window, px, &draw)
                }
            });
        if open.is_empty() || (columns > 1 && !grid) {
            return;
        }
        let folder = |index, [count, marked]: [usize; 2]| draw(index, [count, marked, 0]);
        // SAFETY: as above.
        if unsafe { build(live, out, &open, &folder, grid) }.is_none() {
            give_up("the column could not be built");
        }
    });
}

/// # Safety
/// As [`wrap`].
unsafe fn build(
    live: &Live,
    out: usize,
    open: &[(usize, u64)],
    draw: &impl Fn(usize, [usize; 2]) -> Option<Element>,
    grid: bool,
) -> Option<()> {
    let found = FOUND.get()?;
    let at = &found.rules.style;
    let rail = sidebar_widths::rail()?;
    let id = intern(ID)?;
    // SAFETY: the render's `Div`.
    let list = unsafe { base_of(out, found) }?;
    let with_folder = live.settings.show_folder_icon.shown(open.len());
    let mut cells = Vec::with_capacity(open.len());
    for &(index, folder) in open {
        let badges = BADGES.with_borrow(|kept| kept.get(&folder).copied().unwrap_or_default());
        AREA_MADE.set(0);
        let element = {
            let _drawing = Drawn::now(Drawing::Column);
            ONLY_SERVERS.set(!with_folder);
            let element = draw(index, badges);
            ONLY_SERVERS.set(false);
            element
        };
        let Some(element) = element else {
            continue;
        };
        if !with_folder {
            // SAFETY: the element just drawn, which nothing else holds.
            unsafe { only_servers(live, &element, AREA_MADE.get()) };
        }
        let cell = |style: *mut u8| {
            // SAFETY: the fresh `div`'s own refinement.
            unsafe { Style::at(style, at) }.float(at.flex_shrink, 0.0);
        };
        // SAFETY: the client's builders, during its render; the element is used once.
        cells.push(unsafe { live.builders.framed(cell, None, &[element]) }?);
    }
    let column = |style: *mut u8| {
        // SAFETY: the fresh `div`'s own refinement.
        let s = unsafe { Style::at(style, at) };
        s.set(at.position, POSITION_ABSOLUTE);
        let [top, right, bottom, _] = at.inset;
        for side in [top, right, bottom] {
            s.length(side, gpui_px(0.0));
        }
        s.length(at.size[0], zoomed(rail));
        s.set(at.display, DISPLAY_FLEX);
        s.set(at.flex_direction, FLEX_COLUMN);
        s.set(at.overflow_y, OVERFLOW_SCROLL);
    };
    // SAFETY: as above.
    let column = unsafe { live.builders.framed(column, Some(id), &cells) }?;
    if grid {
        // The grid's frame is as wide as the box, the grid in its own columns at the left.
        // SAFETY: the frame the grid put in place of the render's `Div`, not laid out yet.
        unsafe { live.builders.push_into(out, Child::Ready(column)) }.ok()?;
        return Some(());
    }
    make_room(&list, rail);
    // SAFETY: the render's `Div` and its children, all live and not laid out yet; the column is
    // used once.
    unsafe {
        for child in children(out as *mut u8).into_iter().flatten() {
            let over = server_row::div_in(&live.builders, child);
            if let Some(over) = over.and_then(|over| base_of(over, found)) {
                keep_left(&over, rail);
            }
        }
        live.builders.push_into(out, Child::Ready(column)).ok()?;
    }
    Some(())
}

/// Makes the list's own `Div` twice as wide as the list, its second half empty. A theme's width
/// for the list is one for a list without the column.
fn make_room(list: &Style, rail: f32) {
    let at = list.at;
    list.length(at.size[0], zoomed(2.0 * rail));
    list.length(at.min_size[0], zoomed(2.0 * rail));
    list.length(at.padding[1], zoomed(rail));
}

/// Keeps what lies over the list (its scroll bar, the marks of unread servers further up or down)
/// off the column: such a layer reaches to the right edge of the list's `Div`.
fn keep_left(over: &Style, rail: f32) {
    let at = over.at;
    if over.read::<u8>(at.position) == Some(POSITION_ABSOLUTE)
        && over.read::<u64>(at.inset[1]) == Some(gpui_px(0.0))
    {
        over.length(at.inset[1], zoomed(rail));
    }
}

/// Hides all of the folder `element` but its server area, whose boxed `Interactivity` is `area`.
/// The drawer stacks a backdrop, the folder's tile and the area in a column inside the entry. The
/// area lies there itself or wrapped in the column's one part that is not a `Div`.
///
/// # Safety
/// `element` is live and no one else touches it during the call.
unsafe fn only_servers(live: &Live, element: &Element, area: usize) -> Option<()> {
    let found = FOUND.get()?;
    // SAFETY: the caller's element and its children, all live.
    unsafe {
        let div = |element: &Element| server_row::div_in(&live.builders, element);
        let interactivity =
            |div: usize| ((div + found.rules.div.interactivity) as *const usize).read_unaligned();
        let entry = div(element)?;
        let column = div(children(entry as *mut u8)?.first()?)?;
        let all = children(column as *mut u8)?;
        let parts: Vec<usize> = all.iter().filter_map(div).collect();
        let bare = parts.iter().any(|&part| interactivity(part) == area);
        // Without it in sight the folder stays: nothing must hide the servers.
        if area == 0 || !(bare || all.len() == parts.len() + 1) {
            return None;
        }
        for part in parts {
            if interactivity(part) != area
                && let Some(style) = base_of(part, found)
            {
                style.set(style.at.display, DISPLAY_NONE);
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element_rules::layout::tests::offsets;

    #[test]
    fn the_list_makes_room_and_its_layers_stay_over_it() {
        let at = offsets();
        let mut bytes = [0xAAu8; 0x280];
        // SAFETY: the buffer above, as long as `at` says.
        let style = unsafe { Style::at(bytes.as_mut_ptr(), at) };
        make_room(&style, 72.0);
        assert_eq!(style.read::<u64>(at.size[0]), Some(zoomed(144.0)));
        assert_eq!(style.read::<u64>(at.min_size[0]), Some(zoomed(144.0)));
        assert_eq!(style.read::<u64>(at.padding[1]), Some(zoomed(72.0)));

        style.set(at.position, POSITION_ABSOLUTE);
        style.length(at.inset[1], gpui_px(0.0));
        keep_left(&style, 72.0);
        assert_eq!(style.read::<u64>(at.inset[1]), Some(zoomed(72.0)));
        // One that ends elsewhere, or lies in the flow, is left alone.
        style.length(at.inset[1], gpui_px(4.0));
        keep_left(&style, 72.0);
        assert_eq!(style.read::<u64>(at.inset[1]), Some(gpui_px(4.0)));
        style.length(at.inset[1], gpui_px(0.0));
        style.set(at.position, 0);
        keep_left(&style, 72.0);
        assert_eq!(style.read::<u64>(at.inset[1]), Some(gpui_px(0.0)));
    }

    #[test]
    fn what_is_drawn_comes_back_after_each_part() {
        let list = Drawing::List { open: 0x10 };
        {
            let _outer = Drawn::now(list);
            {
                let _inner = Drawn::now(Drawing::Column);
                assert_eq!(DRAWING.get(), Drawing::Column);
            }
            assert_eq!(DRAWING.get(), list);
        }
        assert_eq!(DRAWING.get(), Drawing::Nothing);
    }

    #[test]
    fn the_server_on_screen_is_a_tag_and_an_id() {
        let of = |words: [u64; 3]| {
            // SAFETY: the words above, read at the second.
            unsafe { server_of(words.as_ptr() as usize, 8) }
        };
        assert_eq!(of([9, 1, 42]), Some(Some(42)));
        assert_eq!(of([9, 0, 42]), Some(None));
        assert_eq!(of([9, 7, 42]), None);
    }
}
