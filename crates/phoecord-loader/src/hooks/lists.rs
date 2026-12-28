//! The DM list (task 2.3.19): the order PinDMs gives it, and PinDMs' pin on a DM row (the rail's
//! order, BetterFolders', was removed with the plugin, 2026-12-13). What is reordered and why there is in
//! [`crate::ui::lists`]; the addresses are in the private recon note
//! `re-2-3-19-list-ids-2026-12-05.md` (live probe runs 4 to 12 on 0.1.0.2208).
//!
//! # The DM list
//!
//! A detour on the function that returns the DM list's channel ids
//! ([`crate::hooks::found::DmListIds`], `(state, cx) -> &[u64]`, returned in `rax:rdx`): it calls
//! the original and returns a reordered copy, kept alive in a [`DmCache`]. Every row reads its id
//! from that slice by index, so the rows follow it. An exit stub in module assembly, with its own
//! unwind info, carries the 16-byte return, which a Rust function cannot declare.
//!
//! The client hands the list its rows (their order) only in a forced sync, which it runs when
//! its DM data changes (static, Stable 2.0.101321; a frame, a row's notify, the ids model's
//! notify (#786, live) or a width change do not). A new order made between two such changes (a
//! header click) showed only at the next one, 5 to 25 s later. So an entry stub on the sync step
//! ([`crate::hooks::found::DmListSync`]) sets its `force` byte once after a change of the
//! categories ([`force_next_sync`]): the list syncs on the next layout, asks for the ids, and
//! takes the new order.
//!
//! # The pin, or the categories
//!
//! On the view-render wrap of `DmRowView` ([`crate::found::View::DmRow`]): a pinned DM's row gets
//! a pin glyph pinned at its right. The row is pinned when a pinned channel id is among the
//! words of its state ([`crate::ui::lists::DM_ROW_STATE`]); its element is at [`DM_ELEMENT`].
//!
//! With PinDMs' `categoryHeaders` on (the default), the glyph gives way to Vencord's sections:
//! the first listed DM of each category gets the category's header above it
//! ([`crate::ui::lists::dm_header`], [`Composed::above`]), and the DMs of a collapsed category are
//! left out ([`Composed::hide`]: the row's root keeps no child). The DM list gives every row the
//! same height and indexes the ids with its own row count, so a hidden row still takes its place:
//! the list hook moves a collapsed category's rows, but the one its header is drawn on, to the end
//! of the list ([`SECTIONS`], [`crate::ui::lists::dm_section_order`]), where their empty space is
//! below the last DM instead of a gap under the header (a user's report, 2026-12-13). A click on a
//! header (keys from [`DM_HEADER_KEYS`])
//! collapses or opens the category, or opens its dialog: applied to the shared pins at once and
//! sent to the plugin as the user-menu entry it stands for ([`route_headers`]), then the row is
//! drawn again.
//!
//! # The header's line
//!
//! The list places its rows, their clicks and its scrolling by each row's height: first the one
//! its sync asks a function for ([`crate::hooks::found::DmListRowHeight`]), then, once the row is
//! drawn, the drawn one's. So the row of an open category's first DM is made taller in both
//! places: one detour adds [`crate::ui::kit::LIST_LINE`] to the answer ([`line_room`]), another
//! on the function that draws a row ([`crate::hooks::found::DmListRow`]) puts the header's line
//! above the finished row ([`draw_line`]). A line inside the DM's own view is not enough: the
//! row around it has a fixed height, and the next row was drawn over the DM (live, 2026-12-27).
//! No row is added, so every row keeps its index and its DM. The
//! client scrolls to a DM just selected as if all rows were alike, so a second detour
//! ([`crate::hooks::found::DmListScrollTo`]) counts the lines above it. A row that was given no
//! room (a function not found, Linux) keeps the header as a chip over its right.
//!
//! Each detour catches a panic and then leaves the client's own answer. Checked live on
//! 0.1.0.2208 (in-process, test account): "Pin
//! DM" from a DM row's menu, pinned DMs first with the pin. The element offset of the DM row
//! (static) holds: the pin is drawn there.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, Placement};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::kit::{Node, Size, Tone};
use crate::ui::lists::{
    DM_ROW_CHANNEL, DM_ROW_STATE, KEY_EDIT, KEY_TOGGLE, Lines, On, dm_chip, dm_header, dm_line,
    dm_mark, header_click,
};
use phoecord_plugins::pin_dms::{MENU_COLLAPSE, MENU_EDIT, MENU_EXPAND, Pins};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Whether the DM rows draw PinDMs' sections (set by [`add`] with `categoryHeaders` on): the
/// list hook then moves a collapsed category's hidden rows to the end of the list.
pub static SECTIONS: AtomicBool = AtomicBool::new(false);

/// The click keys of PinDMs' category headers: a base of their own.
pub const DM_HEADER_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (11 << 20);

/// The entity whose render drew a pinned DM's row last, 0 before the first: what a header click
/// asks to draw again.
static DM_ROW: AtomicU64 = AtomicU64::new(0);
/// The window the last pinned DM row was drawn in, 0 before the first.
static DM_WINDOW: AtomicUsize = AtomicUsize::new(0);
/// What asks the DM list's window for a frame after a header click ([`set_frames`]).
static FRAMES: std::sync::OnceLock<crate::hooks::frames::Frames> = std::sync::OnceLock::new();

/// A header click also asks the window for a frame: a notify only marks the rows dirty, and on
/// 2.0.x the window drew them at the next mouse move (as message rows' clicks, #752).
pub fn set_frames(frames: crate::hooks::frames::Frames) {
    let _ = FRAMES.set(frames);
}

/// The entities of the pinned DM rows drawn so far (a few dozen at most): what a change of the
/// categories asks to draw again, since a row is only rendered when something marks it dirty.
static DM_ROWS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
/// The pins' version the rows were last asked to draw again for.
static REPAINTED: AtomicU64 = AtomicU64::new(0);
const MAX_ROWS: usize = 256;

/// How long after a click on a dialog or a header the store is re-read fast ([`FAST_EVERY`]).
const FAST_FOR: std::time::Duration = std::time::Duration::from_secs(4);
/// How often the store is re-read while a click's change may be on its way, and otherwise.
pub const FAST_EVERY: std::time::Duration = std::time::Duration::from_millis(100);
pub const SLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// When the fast re-reads end, in [`std::time::Instant`] terms since [`started`]; 0 for none.
static FAST_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn started() -> std::time::Instant {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *START.get_or_init(std::time::Instant::now)
}

/// A click that may change PinDMs' categories on the plugin's side (a dialog's Delete or Save, a
/// header's ✎): the loader re-reads the plugin's store every 100 ms for a few seconds instead of
/// every second, so its copy follows at once (a deleted category's DMs came back 5 to 10 s late
/// in a collapsed list, seen live 2026-12-11).
pub fn expect_change() {
    let until = started().elapsed() + FAST_FOR;
    FAST_UNTIL_MS.fetch_max(until.as_millis() as u64, Ordering::AcqRel);
}

/// How long the store's reader sleeps before the next read.
pub fn read_every() -> std::time::Duration {
    if (started().elapsed().as_millis() as u64) < FAST_UNTIL_MS.load(Ordering::Acquire) {
        FAST_EVERY
    } else {
        SLOW_EVERY
    }
}

fn remember_row(entity: u64) {
    let mut rows = DM_ROWS.lock().unwrap_or_else(|e| e.into_inner());
    if !rows.contains(&entity) && rows.len() < MAX_ROWS {
        rows.push(entity);
    }
}

/// The view whose rows the DM list draws ([`row_drawn`]); 0 before the first one. A category that
/// opens or closes changes what is drawn around a DM's own view, and the client draws the list's
/// rows again only when this view is dirty: marking the DMs' views left an opened category
/// without its header until the mouse moved (live, 2026-12-28).
static LIST_VIEW: AtomicU64 = AtomicU64::new(0);
/// Draws a category's header line above the DM list's row in `out`: `(out, dm)`.
type DrawLine = Box<dyn Fn(usize, u64) + Send + Sync>;
/// Set by [`add`] with the categories' headers on.
static DRAW_LINE: std::sync::OnceLock<DrawLine> = std::sync::OnceLock::new();
/// Whether the detours that make a row taller are in ([`set_line_hooked`]).
static LINE_HOOKED: AtomicBool = AtomicBool::new(false);

/// Marks the detours on the DM list's row height and row as placed: from its next sync, which
/// this asks for, an open category's header is a line of its own.
pub fn set_line_hooked() {
    LINE_HOOKED.store(true, Ordering::Release);
    // The rows the client made before this have no room for a line.
    force_next_sync();
}

/// Which rows of the DM list draw which DMs.
static LINES: std::sync::Mutex<Lines> = std::sync::Mutex::new(Lines::new());

fn lines() -> std::sync::MutexGuard<'static, Lines> {
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether an open category's header is drawn on a line of its own: the detours are in and the
/// list has told them its rows. Read from the categories each time a row is drawn, not kept by
/// row: a row may be drawn before the sync of the same frame.
fn lines_on() -> bool {
    SECTIONS.load(Ordering::Acquire)
        && LINE_HOOKED.load(Ordering::Acquire)
        && DRAW_LINE.get().is_some()
        && lines().known()
}

/// Whether the row of `dm` starts with a header line: an open category's first DM.
fn has_line(pins: &Pins, dm: u64) -> bool {
    pins.row(dm)
        .is_some_and(|r| r.header.is_some() && !r.hidden)
}

/// What the DM list's row `row` of `rows` gets on top of its own height: the header line's, for
/// an open category's first DM.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn line_room(pins: &Pins, row: usize, rows: usize) -> f32 {
    let dm = lines().dm_of(row, rows);
    match dm {
        Some(dm) if lines_on() && has_line(pins, dm) => crate::ui::kit::LIST_LINE,
        _ => 0.0,
    }
}

/// How many header lines are above the list's DM number `at`, its own included.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn lines_above(pins: &Pins, at: usize) -> usize {
    if !lines_on() {
        return 0;
    }
    let dms = lines().down_to(at).to_vec();
    dms.into_iter().filter(|&dm| has_line(pins, dm)).count()
}

/// The view being drawn: the last id of the `Vec` whose pointer and length are at `views`.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn drawn_view(mem: &dyn Memory, views: usize) -> Option<u64> {
    /// More views inside one another than a window has.
    const DEEPEST: usize = 256;
    let len = mem.word(views.checked_add(8)?)?;
    if !(1..=DEEPEST).contains(&len) {
        return None;
    }
    let id = mem.word(mem.word(views)?.checked_add((len - 1) * 8)?)? as u64;
    // A slotmap key's version is never zero.
    (id >> 32 != 0).then_some(id)
}

/// The DM list drew its row `row` into `out`, a row of the view `view`: the header's line goes above it when it is an open
/// category's first DM.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn row_drawn(row: usize, out: usize, view: Option<u64>) {
    if let Some(view) = view {
        LIST_VIEW.store(view, Ordering::Release);
    }
    if !lines_on() {
        return;
    }
    let dm = lines().drawn(row);
    if let (Some(dm), Some(draw)) = (dm, DRAW_LINE.get()) {
        draw(out, dm);
    }
}

/// Puts the header's line above the element at `out`, the DM list's row of `dm`.
///
/// # Safety
/// As [`DmPinHook::new`], with `out` where the client's row function just left its element.
unsafe fn draw_line(memory: &dyn Memory, builders: &Builders, pins: &Pins, out: usize, dm: u64) {
    let Some(row) = pins.row(dm).filter(|r| !r.hidden) else {
        return;
    };
    let Some(header) = row.header else {
        return;
    };
    let kit = KitDraw {
        builders,
        key_base: DM_HEADER_KEYS,
        secondary: None,
    };
    // SAFETY: forwarded from the caller's contract.
    let Some(line) = (unsafe { kit.draw(&dm_line(row.index, &header)) }) else {
        return;
    };
    let composed = Composed {
        above: &[line],
        ..Composed::default()
    };
    // SAFETY: as above. A refusal leaves the row as the client drew it.
    let _ = unsafe { builders.compose(memory, out, &composed) };
}

/// Whether the DM list's next sync is to be forced ([`force_next_sync`]): read by the sync
/// step's entry stub (`phoecord_dm_sync_entry`), which sets the step's `force` byte and clears
/// this only on a call that syncs (the list shown and idle, see [`PHOECORD_DM_SYNC_WAITED`]).
///
/// The client keeps the DM list's rows (their order) from its last forced sync, and forces one
/// only when its DM data changes (a new message, a read state): a frame, a row's notify, the
/// notify of the ids' model (#786, live: the list asked 23.6 s later) or a width change do not.
/// So a new order PinDMs hands the ids function waited for the next such change, 5 to 25 s.
/// The sections' framework calls the step each time it lays the list out, with `force` 0 and an
/// unchanged layout key it returns at once; with `force` set it syncs as after a data change.
pub static PHOECORD_DM_SYNC_PENDING: AtomicU8 = AtomicU8::new(0);
/// How many syncs the stub forced, bumped by the stub itself.
pub static PHOECORD_DM_SYNC_FORCED: AtomicU64 = AtomicU64::new(0);
/// How many step calls the stub let pass with a sync pending: calls whose `visible` byte is 0
/// or whose third argument's first word is not 0. The step does not sync on those; with
/// `force` set it only resets the list's state (and the next calls sync unforced, which does
/// not hand the virtual list its rows). Forcing such a call used up the one force of #790: an
/// opened category (a click inside a DM row) kept its DMs at the end of the list (live,
/// 2026-12-13).
pub static PHOECORD_DM_SYNC_WAITED: AtomicU64 = AtomicU64::new(0);
/// Whether the sync step's stub is in ([`set_sync_hooked`]).
static SYNC_HOOKED: AtomicBool = AtomicBool::new(false);

/// When the last change of the categories was handed to the client ([`repaint_if_changed`]), in
/// [`started`] milliseconds; 0 when the list has asked for its ids since.
static CHANGED_AT_MS: AtomicU64 = AtomicU64::new(0);

/// Marks the sync step's stub as placed: from then on a change of the categories forces a sync.
pub fn set_sync_hooked() {
    SYNC_HOOKED.store(true, Ordering::Release);
}

/// Asks the stub to force the DM list's next sync. `false` when the stub is not in.
pub fn force_next_sync() -> bool {
    if !SYNC_HOOKED.load(Ordering::Acquire) {
        return false;
    }
    PHOECORD_DM_SYNC_PENDING.store(1, Ordering::Release);
    true
}

/// How many changes of the categories log their lines ([`log_change`]).
const CHANGES_LOGGED: u32 = 20;
/// How many changes logged so far.
static CHANGES: AtomicU32 = AtomicU32::new(0);

/// Logs a line of a change of the categories, for the first [`CHANGES_LOGGED`] changes.
fn log_change(line: &str) {
    if CHANGES.load(Ordering::Relaxed) <= CHANGES_LOGGED {
        crate::log::Logger::from_env().log(line);
    }
}

/// The DM list asked for its ids: logs how long after a change of the categories it did, with
/// the stub's counts (first [`CHANGES_LOGGED`] changes).
pub fn note_asked() {
    let at = CHANGED_AT_MS.swap(0, Ordering::AcqRel);
    if at == 0 {
        return;
    }
    let ms = (started().elapsed().as_millis() as u64).saturating_sub(at);
    let forced = PHOECORD_DM_SYNC_FORCED.load(Ordering::Acquire);
    let waited = PHOECORD_DM_SYNC_WAITED.load(Ordering::Acquire);
    let pending = PHOECORD_DM_SYNC_PENDING.load(Ordering::Acquire) != 0;
    log_change(&format!(
        "pin_dms: the DM list asked for its ids {ms} ms after the categories changed \
         ({forced} syncs forced, {waited} calls waited, force still pending: {pending})"
    ));
}

/// Marks the DM rows dirty when PinDMs' categories changed since the last time (a dialog's Save
/// is applied by the plugin on its own thread, after the click): without it the list shows the
/// old names until something else repaints it. Also forces the DM list's next sync
/// ([`force_next_sync`]), so it takes the new order on the next frame. `true` when it asked.
///
/// # Safety
/// On the client's UI thread with its own `app`, outside a draw.
pub unsafe fn repaint_if_changed(app: usize) -> bool {
    let version = phoecord_plugins::pin_dms::shared_pins().version();
    if REPAINTED.swap(version, Ordering::AcqRel) == version {
        return false;
    }
    CHANGED_AT_MS.store(
        (started().elapsed().as_millis() as u64).max(1),
        Ordering::Release,
    );
    CHANGES.fetch_add(1, Ordering::Relaxed);
    let forced = force_next_sync();
    // Taken: a row that draws again registers itself again.
    let rows: Vec<u64> = std::mem::take(&mut *DM_ROWS.lock().unwrap_or_else(|e| e.into_inner()));
    let count = rows.len();
    for entity in rows {
        // SAFETY: the caller's contract; ids the client gave PhoeCord's renders.
        unsafe { crate::hooks::frames::notify(app, entity) };
    }
    let list = LIST_VIEW.load(Ordering::Acquire);
    if list != 0 {
        // SAFETY: as above; the id the client gave the list's row function.
        unsafe { crate::hooks::frames::notify(app, list) };
    }
    let what = if forced {
        "the DM list's next sync forced"
    } else {
        "no forced sync (dm_list_sync not hooked)"
    };
    log_change(&format!(
        "pin_dms: categories changed (version {version}): {what}, {count} DM rows marked dirty"
    ));
    true
}

/// Where the element sits in what `DmRowView`'s render leaves in `out`: `+0x40`, as for the
/// member row (`hooks::member_row::MEMBER_ELEMENT`, live) and the root view. All three renders
/// end in the same call (`0x6427030` on 0.1.0.2208, static) that builds `out`.
pub const DM_ELEMENT: usize = 0x40;

/// At the row's right, clear of the close button the client shows on hover.
const AT: Placement = Placement {
    top: 2.0,
    right: 28.0,
    from_bottom: false,
    from_left: false,
};

/// The DM row's channel id at 0.1.0.2208's offset, if it reads.
pub fn dm_row_channel(mem: &dyn Memory, state: usize) -> Option<u64> {
    let at = state.checked_add(DM_ROW_CHANNEL)?;
    mem.word(at).map(|w| w as u64).filter(|&id| id != 0)
}

/// The pinned channel id the DM row's state holds, if any.
pub fn pinned_row(mem: &dyn Memory, state: usize, pinned: &[u64]) -> Option<u64> {
    if pinned.is_empty() {
        return None;
    }
    (0..DM_ROW_STATE)
        .step_by(8)
        .filter_map(|off| mem.word(state.checked_add(off)?))
        .map(|w| w as u64)
        .find(|id| *id != 0 && pinned.contains(id))
}

/// PinDMs' pin, or its category sections, on a DM row.
pub struct DmPinHook<M> {
    memory: M,
    builders: Builders,
    pins: Arc<Pins>,
    on: On,
    /// Draw the categories' headers and collapse them (PinDMs' `categoryHeaders`, at start).
    headers: bool,
}

impl<M: Memory + Send + Sync + 'static> DmPinHook<M> {
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `DmRowView`'s render, on the thread that drew it,
    /// with the [`RenderCall`] of that render.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        pins: Arc<Pins>,
        on: On,
        headers: bool,
    ) -> Self {
        DmPinHook {
            memory,
            builders,
            pins,
            on,
            headers,
        }
    }

    /// The category's header above the row, the row left out when its category is collapsed.
    fn section(&self, call: &RenderCall, channel: u64) {
        let Some(row) = self.pins.row(channel) else {
            return;
        };
        if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
            DM_ROW.store(entity, Ordering::Release);
            remember_row(entity);
        }
        if call.window != 0 {
            DM_WINDOW.store(call.window, Ordering::Release);
        }
        if row.header.is_none() && !row.hidden {
            return;
        }
        // The header is on a line above this row ([`draw_line`]).
        if !row.hidden && lines_on() {
            return;
        }
        let kit = KitDraw {
            builders: &self.builders,
            key_base: DM_HEADER_KEYS,
            secondary: None,
        };
        // A row with no room for a line: one here would push the row's content onto the next row
        // (seen live, 2026-12-11), so an open category's header is a chip pinned over the right
        // of the row, which moves nothing. A collapsed one replaces its (hidden) first row.
        let chip = row.header.is_some() && !row.hidden;
        let node = row.header.as_ref().map(|h| {
            if chip {
                dm_chip(row.index, h)
            } else {
                dm_header(row.index, h)
            }
        });
        // SAFETY: what `new` requires of the builders and of when this runs.
        let header = node.and_then(|n| unsafe { kit.draw(&n) });
        // A header that could not be drawn keeps its DMs shown: nothing is hidden without one.
        if row.header.is_some() && header.is_none() {
            return;
        }
        let made: Vec<_> = header.into_iter().collect();
        let composed = if chip {
            Composed {
                pinned: Some((&made, AT)),
                ..Composed::default()
            }
        } else {
            Composed {
                above: &made,
                hide: row.hidden,
                ..Composed::default()
            }
        };
        let Some(out) = call.out.checked_add(DM_ELEMENT) else {
            return;
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for DmPinHook<M> {
    fn after(&self, call: &RenderCall) {
        if self.headers && self.on.pin_dms {
            // Every DM row, pinned or not: after a change of the categories a row may have to
            // show another DM than the one it drew last.
            if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
                remember_row(entity);
            }
        }
        let pinned = self.pins.pinned();
        let Some(channel) = pinned_row(&self.memory, call.state, &pinned) else {
            return;
        };
        if self.headers && self.on.pin_dms {
            return self.section(call, channel);
        }
        let Some(glyph) = dm_mark(channel, &pinned, self.on) else {
            return;
        };
        let kit = KitDraw {
            builders: &self.builders,
            // Nothing here is clickable; keep it clear of the routed ranges.
            key_base: 0,
            secondary: None,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(pinned) = (unsafe { kit.draw(&Node::text(glyph, Tone::Text, Size::Caption)) })
        else {
            return;
        };
        let children = [pinned];
        let composed = Composed {
            pinned: Some((&children, AT)),
            ..Composed::default()
        };
        let Some(out) = call.out.checked_add(DM_ELEMENT) else {
            return;
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

/// Registers the pin, or the category sections, on [`View::DmRow`].
///
/// # Safety
/// As [`DmPinHook::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    pins: Arc<Pins>,
    on: On,
    headers: bool,
) {
    if headers && on.pin_dms {
        let (lines, pins) = (builders, pins.clone());
        let _ = DRAW_LINE.set(Box::new(move |out, dm| {
            // SAFETY: the caller's contract; the row's detour runs this with the slot the
            // client's function just filled, on the thread that draws.
            unsafe { draw_line(&crate::hooks::ProcessMemory, &lines, &pins, out, dm) };
        }));
    }
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { DmPinHook::new(memory, builders, pins, on, headers) };
    hooks.add(View::DmRow, hook);
    SECTIONS.store(headers && on.pin_dms, Ordering::Release);
    // The rows the client made before this have no room for a header line.
    force_next_sync();
}

/// What a click on a category's header does: the user-menu entry it stands for and the channel
/// it names (the category's first listed DM); `None` for a category that is gone or empty.
pub fn header_action(pins: &Pins, key: usize) -> Option<(&'static str, u64)> {
    let (index, action) = header_click(key);
    let channel = pins.header_channel(index)?;
    let collapsed = pins.categories().get(index)?.collapsed;
    match action {
        KEY_TOGGLE if collapsed => Some((MENU_EXPAND, channel)),
        KEY_TOGGLE => Some((MENU_COLLAPSE, channel)),
        KEY_EDIT => Some((MENU_EDIT, channel)),
        _ => None,
    }
}

/// Asks the clicked window (else the DM rows' last one) for the next frame, drawing the row of
/// `entity` again: the rows a click marked dirty are drawn at once, not at the next mouse move.
/// Logs once how it went.
fn ask_frame(entity: u64) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let window = crate::hooks::click::window_or(DM_WINDOW.load(Ordering::Acquire));
    let line = match FRAMES.get() {
        None => "pin_dms: header click: no frame requests located (redraw waits for input)".into(),
        Some(_) if window == 0 || entity == 0 => {
            "pin_dms: header click: no DM row drawn yet".into()
        }
        Some(frames) => {
            // SAFETY: the client's own functions; a click handler runs on its UI thread outside
            // a draw, and `window` is the clicked one, live while its handler runs.
            let asked =
                unsafe { frames.request_entity(&crate::hooks::ProcessMemory, window, entity) };
            match asked {
                Ok(()) => "pin_dms: header click: next frame asked".into(),
                Err(e) => format!("pin_dms: header click: no frame ({e:?})"),
            }
        }
    };
    if !LOGGED.swap(true, Ordering::Relaxed) {
        crate::log::Logger::from_env().log(&line);
    }
}

/// Routes the headers' clicks: each is applied to `pins` at once (collapse, open) and handed to
/// `send(entry, channel)`, which delivers it to the plugin as that user-menu entry of that
/// channel (on a thread of its own: never the UI thread); then the DM rows are drawn again.
/// `false` when the route could not be made.
pub fn route_headers(
    pins: Arc<Pins>,
    send: impl Fn(&'static str, u64) + Send + Sync + 'static,
) -> bool {
    crate::hooks::click::route(DM_HEADER_KEYS, move |key, app| {
        let Some((entry, channel)) = header_action(&pins, key) else {
            return;
        };
        let changed = pins.click_now(entry, 0, None, Some(channel));
        log_change(&format!(
            "pin_dms: header click: {entry} (DM {channel}), pins changed: {changed}"
        ));
        expect_change();
        send(entry, channel);
        if entry == MENU_EDIT {
            // The plugin opens its dialog on another thread: watch the next frames for it.
            let window = crate::hooks::click::last_context().map_or(0, |(w, _)| w);
            // SAFETY: a click handler runs on the client's UI thread, outside a draw, with the
            // window the client passed it.
            unsafe { crate::hooks::modal::watch(window) };
        }
        let entity = DM_ROW.load(Ordering::Acquire);
        // SAFETY: as below, a click handler on the UI thread with the client's app.
        if !unsafe { repaint_if_changed(app) } && entity != 0 {
            // SAFETY: a click handler runs on the client's UI thread with its own app, outside a
            // draw; the id is one the client gave a render.
            unsafe { crate::hooks::frames::notify(app, entity) };
        }
        ask_frame(entity);
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{
    early_dm, early_install, early_status, enable, prepare_dm_order, prepare_dm_row,
    prepare_dm_row_height, prepare_dm_scroll_to, prepare_dm_sync, same_as_placed, settle,
};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use crate::found::DM_LIST_IDS;
    use crate::hook::{HookError, HookSet};
    use crate::hooks::early;
    use crate::signatures::Signature;
    use crate::ui::lists::{
        DmCache, MAX_ENTRIES, On, dm_order, dm_section_order, scroll_with_lines,
    };
    use phoecord_plugins::pin_dms::shared_pins;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    /// The relocated originals, set before the hook set is installed.
    static DM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Which lists are reordered ([`On`] as bits: 1 PinDMs). Until the worker
    /// sets it, the detour passes the client's answer through.
    static ON: AtomicU8 = AtomicU8::new(0);
    static DM_CACHE: Mutex<Option<DmCache>> = Mutex::new(None);
    /// Whether the detour went in from `DllMain`.
    static EARLY_DM: AtomicBool = AtomicBool::new(false);
    /// What each early detour was placed by, as [`early::placed_by`] gives it.
    static PLACED: OnceLock<Vec<(&'static str, early::Placed)>> = OnceLock::new();
    static STATUS: OnceLock<String> = OnceLock::new();

    fn on() -> On {
        let bits = ON.load(Ordering::Relaxed);
        On {
            pin_dms: bits & 1 != 0,
        }
    }

    /// Whether the worker has set [`ON`] through [`enable`] after checking the build.
    static CONFIRMED: AtomicBool = AtomicBool::new(false);

    pub(super) fn set_on(on: On) {
        let bits = u8::from(on.pin_dms);
        ON.store(bits, Ordering::Relaxed);
    }

    /// Sets which lists are reordered, exactly, once the worker has checked where the detours
    /// are: it confirms the ones the early install turned on or turns one off (its signature is
    /// not this build's).
    pub fn enable(on: On) {
        set_on(on);
        CONFIRMED.store(true, Ordering::Release);
    }

    /// Called when the worker is done, whichever way it went: an early order the worker never
    /// confirmed (an unknown build, a client it could not read, a failed install, a panic) is
    /// turned off. Returns whether it turned one off.
    pub fn settle() -> bool {
        if CONFIRMED.load(Ordering::Acquire) || ON.load(Ordering::Relaxed) == 0 {
            return false;
        }
        set_on(On::default());
        true
    }

    /// Places both detours from `DllMain` in an in-process launch and turns on the lists the
    /// config asks for at once: the rail builds its rows from the client's first frames, seconds
    /// before the worker has read anything (seen live), and does not build them again until its
    /// data changes. The worker then confirms each with the hashed build's table ([`enable`]).
    /// Never panics out; what it did is kept for [`early_status`].
    pub fn early_install() {
        let in_process = crate::choice::Launched::from_env()
            .is_some_and(|l| l.mode == crate::choice::Mode::InProcess);
        if !in_process {
            return;
        }
        let on = std::panic::catch_unwind(config_on).unwrap_or_default();
        if !on.pin_dms {
            return;
        }
        let line = match std::panic::catch_unwind(try_early) {
            Ok(Ok(placed)) => {
                // Not confirmed yet: [`settle`] turns it off if the worker never does.
                set_on(On {
                    pin_dms: on.pin_dms && early_dm(),
                });
                format!("lists: {placed} placed and on before the client started")
            }
            Ok(Err(e)) => format!("lists: not placed early ({e})"),
            Err(_) => "lists: not placed early (the install panicked)".into(),
        };
        let _ = STATUS.set(line);
    }

    /// Which list plugins the config turns on, read under the loader lock: the path from the
    /// environment only (`PHOECORD_CONFIG`, else `%APPDATA%\phoecord\config.toml`, which is where
    /// `Paths::resolve` puts it on Windows), so no shell call; a plain file read and a parse.
    fn config_on() -> On {
        let path = std::env::var_os("PHOECORD_CONFIG")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("APPDATA").map(|d| {
                    std::path::PathBuf::from(d)
                        .join("phoecord")
                        .join("config.toml")
                })
            });
        let Some(config) = path.and_then(|p| phoecord_transport::config::Config::load(&p).ok())
        else {
            return On::default();
        };
        On {
            pin_dms: config.is_enabled("pin_dms"),
        }
    }

    fn try_early() -> Result<String, String> {
        early::with_scan(|base, scan| {
            let mut set = crate::hook::global()
                .lock()
                .map_err(|_| "the hook set is poisoned")?;
            // Whatever goes wrong below, the set is left as it was: a hook prepared here and not
            // installed would be prepared again by the worker on the same target.
            let before = set.len();
            let result = place_early(&mut set, base, scan);
            if let Err(e) = &result
                && let Err(undo) = set.roll_back(before)
            {
                return Err(format!("{e}; and not rolled back ({undo})"));
            }
            result
        })
    }

    fn place_early(
        set: &mut HookSet,
        base: usize,
        scan: &crate::hooks::found::Scan<'_>,
    ) -> Result<String, String> {
        let mut placed = Vec::new();
        let mut names = Vec::new();
        if let Ok(found) = scan.dm_list_ids() {
            // SAFETY: the unique match of the `dm_list_ids` locator in this image, the entry
            // of that function (`sub rsp`, `add rcx`, then a call: relocatable).
            unsafe { prepare_dm_order(set, base + found.rva as usize) }
                .map_err(|e| e.to_string())?;
            placed.extend(early::placed_by(scan, DM_LIST_IDS).map(|p| (DM_LIST_IDS, p)));
            names.push("DM list");
        }
        if names.is_empty() {
            return Err("the locator did not match".into());
        }
        set.install_all().map_err(|e| e.to_string())?;
        EARLY_DM.store(names.contains(&"DM list"), Ordering::Release);
        let _ = PLACED.set(placed);
        Ok(names.join(" and "))
    }

    /// Whether the DM list's detour went in from `DllMain`.
    pub fn early_dm() -> bool {
        EARLY_DM.load(Ordering::Acquire)
    }

    /// What [`early_install`] did.
    pub fn early_status() -> Option<&'static str> {
        STATUS.get().map(String::as_str)
    }

    /// Whether the worker's view of the hashed build (its table and structural results) places
    /// `name` where the early detour went. Compared, not rescanned: the jump changed the first
    /// bytes.
    pub fn same_as_placed(
        sigs: &[Signature],
        structural: Option<&crate::structural::Structural>,
        name: &str,
    ) -> bool {
        let placed = PLACED
            .get()
            .and_then(|p| p.iter().find(|(n, _)| *n == name).map(|(_, p)| p));
        early::same_placement(sigs, structural, name, placed)
    }

    /// Prepares the DM list's detour over the ids function at `target`; it passes through until
    /// [`enable`].
    ///
    /// # Safety
    /// `target` must be the entry of that function, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_dm_order(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `phoecord_dm_ids_exit` calls the original
        // with the registers it was entered with and returns its 16 bytes, maybe replaced.
        let hook = unsafe { set.add(target as *const (), phoecord_dm_ids_exit as *const ()) }?;
        DM_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    /// Prepares the stub on the DM list section's sync step at `target`
    /// ([`crate::hooks::found::DmListSync`]): it sets the step's `force` byte when
    /// [`super::force_next_sync`] asked, else jumps on untouched.
    ///
    /// # Safety
    /// `target` must be the entry of that function, located structurally (its fifth argument is
    /// the `force` byte it hands the sync), with enough relocatable bytes at its start.
    pub unsafe fn prepare_dm_sync(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the stub changes nothing but the fifth
        // argument's byte, then jumps to the original with every register as it came.
        let hook = unsafe { set.add(target as *const (), phoecord_dm_sync_entry as *const ()) }?;
        SYNC_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    /// The relocated row height and scroll functions.
    static HEIGHT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static ROW_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Offset in a `Window` of its stack of views being drawn ([`prepare_dm_row`]).
    static VIEW_STACK: AtomicUsize = AtomicUsize::new(0);
    static SCROLL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    type RowHeight = unsafe extern "C-unwind" fn(usize, usize, usize) -> f32;
    type Row =
        unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) -> usize;
    type ScrollTo = unsafe extern "C-unwind" fn(f64, f64, usize, usize, usize) -> f64;

    /// Prepares the detour over the DM list's row height at `target`
    /// ([`crate::hooks::found::DmListRowHeight`]): the row of an open category's first DM gets
    /// room for the header's line.
    ///
    /// # Safety
    /// `target` must be the entry of that function, located structurally, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_dm_row_height(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the detour has the function's signature.
        let hook = unsafe { set.add(target as *const (), on_row_height as *const ()) }?;
        HEIGHT_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    /// Prepares the detour over the function that draws a row of the DM list at `target`
    /// ([`crate::hooks::found::DmListRow`]): the header's line goes above the finished row.
    /// `views` is where a `Window` keeps its stack of views being drawn.
    ///
    /// # Safety
    /// As [`prepare_dm_row_height`].
    pub unsafe fn prepare_dm_row(
        set: &mut HookSet,
        target: usize,
        views: usize,
    ) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the detour has the function's signature.
        let hook = unsafe { set.add(target as *const (), on_row as *const ()) }?;
        VIEW_STACK.store(views, Ordering::Release);
        ROW_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    unsafe extern "C-unwind" fn on_row(
        out: usize,
        state: usize,
        section: usize,
        row: usize,
        slots: usize,
        window: usize,
        cx: usize,
    ) -> usize {
        // SAFETY: the relocated original, stored before the detour went in, with the arguments
        // the client gave.
        let given = unsafe {
            std::mem::transmute::<usize, Row>(ROW_ORIGINAL.load(Ordering::Acquire))(
                out, state, section, row, slots, window, cx,
            )
        };
        if on().pin_dms {
            let _ = std::panic::catch_unwind(|| {
                let views = window.wrapping_add(VIEW_STACK.load(Ordering::Acquire));
                let view = super::drawn_view(&crate::hooks::ProcessMemory, views);
                super::row_drawn(row, out, view);
            });
        }
        given
    }

    /// Prepares the detour over the DM list's scroll to a selected DM at `target`
    /// ([`crate::hooks::found::DmListScrollTo`]): it counts the header lines above that DM.
    ///
    /// # Safety
    /// As [`prepare_dm_row_height`].
    pub unsafe fn prepare_dm_scroll_to(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the detour has the function's signature.
        let hook = unsafe { set.add(target as *const (), on_scroll_to as *const ()) }?;
        SCROLL_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    unsafe extern "C-unwind" fn on_row_height(row: usize, state: usize, rows: usize) -> f32 {
        // SAFETY: the relocated original, stored before the detour went in, with the arguments
        // the client gave.
        let height = unsafe {
            std::mem::transmute::<usize, RowHeight>(HEIGHT_ORIGINAL.load(Ordering::Acquire))(
                row, state, rows,
            )
        };
        if !on().pin_dms {
            return height;
        }
        height
            + std::panic::catch_unwind(|| super::line_room(&shared_pins(), row, rows))
                .unwrap_or(0.0)
    }

    unsafe extern "C-unwind" fn on_scroll_to(
        offset: f64,
        view: f64,
        some: usize,
        dm: usize,
        above: usize,
    ) -> f64 {
        // SAFETY: as in `on_row_height`; the function only computes, so it may be asked more
        // than once.
        let scroll = |offset: f64, dm: usize| unsafe {
            std::mem::transmute::<usize, ScrollTo>(SCROLL_ORIGINAL.load(Ordering::Acquire))(
                offset, view, some, dm, above,
            )
        };
        // No DM selected: the client goes to the top.
        if some != 1 || !on().pin_dms {
            return scroll(offset, dm);
        }
        let lines =
            std::panic::catch_unwind(|| super::lines_above(&shared_pins(), dm)).unwrap_or(0);
        scroll_with_lines(offset, dm, lines, scroll)
    }

    /// The relocated sync step.
    static SYNC_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    // `phoecord_dm_sync_entry`: when a forced sync is pending and the step is about to sync
    // (its `visible` byte, `r9b`, set and the first word at its third argument, `[r8]`, 0: the
    // step's own test, read in the same order, so `r8` is only read where the step reads it),
    // takes it and sets the step's fifth argument (Win64: entry `rsp + 0x28`, a byte the callee
    // owns) to 1, counting it. Otherwise it leaves the force pending and counts the wait. Then it
    // jumps to the original with every register and the stack as they came (flags aside). It
    // never moves `rsp` and calls nothing: a leaf for the unwinder (return address at `[rsp]`).
    std::arch::global_asm!(
        ".pushsection .text",
        ".p2align 4",
        ".globl phoecord_dm_sync_entry",
        "phoecord_dm_sync_entry:",
        "cmp byte ptr [rip + {pending}], 0",
        "je 2f",
        "test r9b, r9b",
        "je 3f",
        "cmp qword ptr [r8], 0",
        "jne 3f",
        "mov byte ptr [rip + {pending}], 0",
        "mov byte ptr [rsp + 0x28], 1",
        "lock inc qword ptr [rip + {forced}]",
        "jmp 2f",
        "3:",
        "lock inc qword ptr [rip + {waited}]",
        "2:",
        "jmp qword ptr [rip + {original}]",
        ".popsection",
        pending = sym super::PHOECORD_DM_SYNC_PENDING,
        forced = sym super::PHOECORD_DM_SYNC_FORCED,
        waited = sym super::PHOECORD_DM_SYNC_WAITED,
        original = sym SYNC_ORIGINAL,
    );

    // SAFETY: defined by the module assembly above; only its address is used, as a detour.
    unsafe extern "C" {
        fn phoecord_dm_sync_entry();
    }

    // `phoecord_dm_ids_exit`: calls the original with the registers it was entered with, then
    // lets [`on_dm_ids`] replace the returned `(rax, rdx)` pair. Written as module assembly, not
    // a naked function, so it carries its own unwind info (`.seh_*`): a panic or exception that
    // unwinds through it from the client's original reads its frame right.
    std::arch::global_asm!(
        ".pushsection .text",
        ".p2align 4",
        ".globl phoecord_dm_ids_exit",
        ".def phoecord_dm_ids_exit; .scl 2; .type 32; .endef",
        "phoecord_dm_ids_exit:",
        ".seh_proc phoecord_dm_ids_exit",
        // Entry: rsp = 8 mod 16. 0x38 keeps the calls aligned, with 0x20 of shadow space and the
        // pair at +0x20.
        "sub rsp, 0x38",
        ".seh_stackalloc 0x38",
        ".seh_endprologue",
        "call qword ptr [rip + {original}]",
        "mov qword ptr [rsp + 0x20], rax",
        "mov qword ptr [rsp + 0x28], rdx",
        "lea rcx, [rsp + 0x20]",
        "call {hook}",
        "mov rax, qword ptr [rsp + 0x20]",
        "mov rdx, qword ptr [rsp + 0x28]",
        "add rsp, 0x38",
        "ret",
        ".seh_endproc",
        ".popsection",
        hook = sym on_dm_ids,
        original = sym DM_ORIGINAL,
    );

    // SAFETY: the symbol is defined by the module assembly above, with this (empty) signature as
    // its entry; it is only ever used as a detour address, never called from Rust.
    unsafe extern "C" {
        fn phoecord_dm_ids_exit();
    }

    extern "C" fn on_dm_ids(pair: *mut [usize; 2]) {
        let _ = std::panic::catch_unwind(|| {
            // SAFETY: `pair` is the 16 bytes the naked exit saved on its own stack.
            let [ptr, len] = unsafe { *pair };
            let on = on();
            if !on.pin_dms || ptr == 0 || len == 0 || len > MAX_ENTRIES {
                super::lines().listed(&[]);
                return;
            }
            // SAFETY: the client's own slice of `len` ids, alive while this call returns.
            let ids = unsafe { std::slice::from_raw_parts(ptr as *const u64, len) };
            let pins = shared_pins();
            let mut cache = DM_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            let cache = cache.get_or_insert_with(DmCache::default);
            let pinned = pins.pinned();
            let sections = super::SECTIONS.load(Ordering::Acquire);
            super::note_asked();
            let reorder = |ids: &[u64]| {
                // Which pinned DMs the list holds: a category's header goes above the first.
                pins.note_listed(ids);
                if !sections {
                    return dm_order(ids, &pinned, on);
                }
                let out = dm_section_order(ids, &pins.categories(), on);
                log_moved(ids, out.as_deref(), &pins);
                out
            };
            // The sections' switch is part of the key: turned on after the first answers, it
            // makes a new copy.
            let key = pins.version().wrapping_mul(2) | u64::from(sections);
            let out = cache.answer(ids, key, reorder);
            super::lines().listed(out.unwrap_or(ids));
            if let Some(out) = out {
                // SAFETY: as above. The copy has the same ids and lives in the cache.
                unsafe { *pair = [out.as_ptr() as usize, out.len()] };
            }
        });
    }

    /// Once: how many hidden rows of collapsed categories went to the end of the list, and how
    /// long it is. Live, a collapsed category shows its header with the next one right below.
    fn log_moved(ids: &[u64], out: Option<&[u64]>, pins: &phoecord_plugins::pin_dms::Pins) {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let Some(out) = out else {
            return;
        };
        let hidden = out
            .iter()
            .rev()
            .take_while(|id| {
                pins.row(**id)
                    .is_some_and(|r| r.hidden && r.header.is_none())
            })
            .count();
        if hidden > 0 && !LOGGED.swap(true, Ordering::Relaxed) {
            crate::log::Logger::from_env().log(&format!(
                "pin_dms: {hidden} collapsed DM rows moved to the end of the DM list ({} rows)",
                ids.len()
            ));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        std::arch::global_asm!(
            ".pushsection .text",
            ".globl phoecord_test_pair",
            "phoecord_test_pair:",
            "mov rax, 0x1111",
            "mov rdx, 0x2222",
            "ret",
            ".popsection",
        );
        // SAFETY: defined by the module assembly above; only its address is used.
        unsafe extern "C" {
            fn phoecord_test_pair();
        }

        extern "C" fn sync_test_original(_: usize, _: usize, _: usize, _: u8, force: u8) -> u8 {
            force
        }

        /// P.84: the sync step's stub sets the fifth argument once when asked, else passes it.
        #[test]
        fn the_sync_stub_forces_only_a_call_that_syncs() {
            use super::super::{
                PHOECORD_DM_SYNC_FORCED as FORCED, PHOECORD_DM_SYNC_PENDING as PENDING,
                PHOECORD_DM_SYNC_WAITED as WAITED,
            };
            SYNC_ORIGINAL.store(sync_test_original as *const () as usize, Ordering::Release);
            // SAFETY: the stub jumps to `sync_test_original`, which has this signature; the stub
            // itself reads `[r8]` only when `r9b` is set and writes the fifth argument's byte.
            let stub: extern "C" fn(usize, usize, usize, u8, u8) -> u8 =
                unsafe { std::mem::transmute(phoecord_dm_sync_entry as *const ()) };
            let idle = 0u64;
            let busy = 1u64;
            let at = |w: &u64| w as *const u64 as usize;
            assert_eq!(
                stub(1, 2, at(&idle), 1, 0),
                0,
                "nothing pending: passed through"
            );
            let (forced, waited) = (
                FORCED.load(Ordering::Acquire),
                WAITED.load(Ordering::Acquire),
            );
            PENDING.store(1, Ordering::Release);
            assert_eq!(stub(1, 2, 0, 0, 0), 0, "hidden: waits, `r8` not read");
            assert_eq!(stub(1, 2, at(&busy), 1, 0), 0, "busy: waits");
            assert_eq!(PENDING.load(Ordering::Acquire), 1, "still pending");
            assert_eq!(stub(1, 2, at(&idle), 1, 0), 1, "shown and idle: forced");
            assert_eq!(stub(1, 2, at(&idle), 1, 0), 0, "once");
            assert_eq!(
                stub(1, 2, at(&idle), 1, 1),
                1,
                "the client's own force stays"
            );
            assert_eq!(FORCED.load(Ordering::Acquire), forced + 1);
            assert_eq!(WAITED.load(Ordering::Acquire), waited + 2);
        }

        /// 2.4.25: the exit stub has unwind info, and passes the original's `(rax, rdx)` through
        /// while the DM order is off.
        #[test]
        fn the_dm_exit_stub_unwinds_and_returns_the_pair() {
            use windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry;
            let stub = phoecord_dm_ids_exit as *const () as usize;
            let mut base = 0u64;
            // SAFETY: a lookup in this process's own function tables; no history table.
            let entry =
                unsafe { RtlLookupFunctionEntry(stub as u64 + 4, &mut base, std::ptr::null_mut()) };
            assert!(!entry.is_null(), "the stub has a runtime function entry");

            DM_ORIGINAL.store(phoecord_test_pair as *const () as usize, Ordering::Release);
            let (rax, rdx): (usize, usize);
            // SAFETY: the stub calls `phoecord_test_pair` (two register moves) and `on_dm_ids`,
            // which leaves the pair alone while `ON` is 0; it follows the C ABI.
            unsafe {
                std::arch::asm!(
                    "call {stub}",
                    stub = in(reg) stub,
                    out("rax") rax,
                    out("rdx") rdx,
                    clobber_abi("C"),
                );
            }
            assert_eq!((rax, rdx), (0x1111, 0x2222));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;

    const STATE: usize = 0x4000;
    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];
    const WORDS: usize = DM_ELEMENT / 8;
    const PINS: On = On { pin_dms: true };

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|w| {
                    chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    /// The window a DM row was last drawn in may be closed by the time a header is clicked: the
    /// frame is asked of the clicked one.
    #[cfg(native_hooks)]
    #[test]
    fn a_header_click_asks_the_window_it_was_made_in() {
        use crate::hooks::{click, frames::tests as stand_in};
        set_frames(stand_in::frames());
        let (clicked, asked) = stand_in::kept_window();
        let base = click::ROUTED_KEYS + (202 << 20);
        assert!(click::route(base, |_, _| ask_frame(5 << 32 | 3)));
        click::stand_in::press(base, clicked, 0xA9);
        assert_eq!(asked(), 1);
    }

    /// Pins channel 30 through the plugin into a new category, as a click in the menu does.
    fn pins() -> Arc<Pins> {
        use phoecord_core::{Event, Plugin, UiEvent};
        let pins = Arc::new(Pins::default());
        let plugin = phoecord_plugins::pin_dms::PinDms::with_model(pins.clone());
        let mut host = Host;
        plugin.on_event(
            &mut host,
            Event::Ui(UiEvent::UserMenuAction {
                entry: "pin_dm_new",
                user_id: 1,
                guild_id: None,
                channel_id: Some(30),
            }),
        );
        assert_eq!(pins.pinned(), [30]);
        pins
    }

    /// The least host the plugin's click needs.
    struct Host;
    impl phoecord_core::Host for Host {
        fn setting(&self, _: &str) -> Option<phoecord_core::Val> {
            None
        }
        fn kv_get(&self, _: &str) -> Option<phoecord_core::Val> {
            None
        }
        fn kv_set(&mut self, _: &str, _: phoecord_core::Val) {}
        fn self_id(&self) -> Option<u64> {
            None
        }
        fn notify(&mut self, _: &str, _: &str) {}
        fn log(&mut self, _: &str) {}
        fn emit_send(&mut self, _: i64, _: phoecord_core::Val) {}
        fn guild_emojis(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn channel_guild(&self, _: u64) -> Option<u64> {
            None
        }
    }

    fn run(on: On, channel: u64) -> ([u64; 4], Vec<String>) {
        run_with(on, channel, false, pins())
    }

    fn run_with(on: On, channel: u64, headers: bool, pins: Arc<Pins>) -> ([u64; 4], Vec<String>) {
        let mut out = [0u64; WORDS + 4];
        out[WORDS..].copy_from_slice(&ORIGINAL);
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + 0x60, channel);
        for (i, w) in out.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let hook = unsafe { DmPinHook::new(words, stand_in::BUILDERS, pins, on, headers) };
        hook.after(&RenderCall {
            view: View::DmRow,
            out: at,
            state: STATE,
            window: 0,
            cx: 0,
        });
        assert_eq!(
            out[..WORDS],
            [0u64; WORDS],
            "the words before the element stay"
        );
        let glyphs = stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        (out[WORDS..].try_into().unwrap(), glyphs)
    }

    #[test]
    fn the_drawn_view_is_the_last_of_the_windows_stack() {
        let stack = |len: u64, last: u64| {
            let words = [
                (0x100, 0x900),
                (0x108, len),
                (0x900, 1 << 32),
                (0x908, last),
            ];
            drawn_view(&Words(words.into_iter().collect()), 0x100)
        };
        assert_eq!(stack(2, 3 << 32 | 7), Some(3 << 32 | 7));
        // None is drawn, no id, and not a list at all.
        assert_eq!([stack(0, 1 << 32), stack(2, 7)], [None; 2]);
        assert_eq!(stack(u64::MAX, 1 << 32), None);
    }

    /// Held by the tests that read whether headers are lines, which one of them switches.
    static HEADERS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// #1526: the header is a line above the DM only in a row that was given the room.
    #[test]
    fn an_open_categorys_first_dm_gets_a_line_once_its_row_has_the_room() {
        let _alone = HEADERS.lock().unwrap_or_else(|e| e.into_inner());
        let pins = pins();
        assert!(pins.click_now("pin_dm_to_0", 0, None, Some(60)));
        assert!(pins.click_now("unpin_dm", 0, None, Some(30)));
        pins.click_now("pin_dm_to_0", 0, None, Some(61));
        SECTIONS.store(true, Ordering::Release);
        LINE_HOOKED.store(true, Ordering::Release);
        let _ = DRAW_LINE.set(Box::new(|_, _| {}));
        lines().listed(&[60, 61, 50]);
        // Two rows above the DMs and the space after them.
        let heights = |pins: &Pins| [0, 1, 2, 3, 4, 5].map(|row| line_room(pins, row, 6));
        let line = crate::ui::kit::LIST_LINE;
        assert_eq!(heights(&pins), [0.0, 0.0, line, 0.0, 0.0, 0.0]);
        assert_eq!([0, 9].map(|at| lines_above(&pins, at)), [1, 1]);
        // The DM's own view leaves the header to the list's row.
        let (out, texts) = run_with(PINS, 60, true, pins.clone());
        assert_eq!((out, texts.len()), (ORIGINAL, 0));
        let drawn = |pins: &Pins| {
            let mut out = ORIGINAL;
            let at = (&raw mut out) as usize;
            let words = ORIGINAL.iter().enumerate();
            let words = Words(words.map(|(i, w)| (at + i * 8, *w)).collect());
            stand_in::take();
            // SAFETY: the stand-in builders over a buffer of this test.
            unsafe { draw_line(&words, &stand_in::BUILDERS, pins, at, 60) };
            let texts = stand_in::take().into_iter().filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            });
            (out, texts.collect::<Vec<_>>())
        };
        let (out, texts) = drawn(&pins);
        assert_ne!(out, ORIGINAL, "the row was composed");
        // The whole name, where the chip cuts it.
        assert!(!texts[0].ends_with('\u{2026}'), "{texts:?}");
        assert_eq!(texts[1..], ["\u{25be}", "\u{270e}"]);
        // Collapsed: the header takes the hidden row's place, and the room is taken back.
        assert!(pins.click_now(MENU_COLLAPSE, 0, None, Some(60)));
        assert_eq!(heights(&pins), [0.0; 6]);
        assert_eq!(lines_above(&pins, 9), 0);
        assert_eq!(drawn(&pins), (ORIGINAL, Vec::new()));
        // Without the detours no row gets the room.
        assert!(pins.click_now(MENU_EXPAND, 0, None, Some(60)));
        assert_eq!(heights(&pins)[2], line);
        LINE_HOOKED.store(false, Ordering::Release);
        assert_eq!(heights(&pins), [0.0; 6]);
        SECTIONS.store(false, Ordering::Release);
    }

    #[test]
    fn a_change_forces_the_next_sync_only_once_the_stub_is_in() {
        assert!(!force_next_sync(), "no stub: nothing asked");
        set_sync_hooked();
        assert!(force_next_sync());
        assert_eq!(PHOECORD_DM_SYNC_PENDING.swap(0, Ordering::AcqRel), 1);
        SYNC_HOOKED.store(false, Ordering::Release);
    }

    #[test]
    fn a_click_speeds_up_the_stores_re_reads_for_a_while() {
        assert_eq!(read_every(), SLOW_EVERY);
        expect_change();
        assert_eq!(read_every(), FAST_EVERY);
    }

    #[test]
    fn it_registers_on_the_dm_row_only() {
        let mut hooks = ViewHooks::new();
        // SAFETY: stand-in builders, nothing runs the hook.
        unsafe {
            add(
                &mut hooks,
                Words::default(),
                stand_in::BUILDERS,
                pins(),
                PINS,
                true,
            )
        };
        assert_eq!(hooks.views(), [View::DmRow]);
    }

    #[test]
    fn a_pinned_dm_gets_the_pin() {
        let (out, glyphs) = run(PINS, 30);
        assert_ne!(out, ORIGINAL, "the row was composed");
        assert_eq!(glyphs, ["📌"]);
    }

    #[test]
    fn other_dms_and_the_plugin_off_leave_the_row() {
        for (on, channel) in [(PINS, 31), (PINS, 0), (On::default(), 30)] {
            let (out, glyphs) = run(on, channel);
            assert_eq!(out, ORIGINAL);
            assert!(glyphs.is_empty());
        }
    }

    #[test]
    fn a_categorys_first_dm_gets_its_header_and_a_collapsed_ones_rows_go() {
        let _alone = HEADERS.lock().unwrap_or_else(|e| e.into_inner());
        let pins = pins();
        pins.click_now("pin_dm_to_0", 0, None, Some(31));
        let (out, texts) = run_with(PINS, 30, true, pins.clone());
        assert_ne!(out, ORIGINAL, "the row was composed");
        // The test host answers a string with its key; the chip cuts a long name.
        assert_eq!(texts, ["pin-dms-categ\u{2026}", "\u{25be}", "\u{270e}"]);
        // The second DM of the category: no header, nothing to do while it is open.
        let (out, texts) = run_with(PINS, 31, true, pins.clone());
        assert_eq!((out, texts.len()), (ORIGINAL, 0));
        // A click on the header collapses it: the first row keeps the header, the second goes.
        assert_eq!(header_action(&pins, KEY_TOGGLE), Some((MENU_COLLAPSE, 30)));
        assert_eq!(header_action(&pins, KEY_EDIT), Some((MENU_EDIT, 30)));
        assert!(pins.click_now(MENU_COLLAPSE, 0, None, Some(30)));
        assert_eq!(header_action(&pins, KEY_TOGGLE), Some((MENU_EXPAND, 30)));
        let (_, texts) = run_with(PINS, 30, true, pins.clone());
        assert_eq!(texts[1], "\u{25b8}");
        let (out, texts) = run_with(PINS, 31, true, pins.clone());
        assert_ne!(out, ORIGINAL, "left out");
        assert!(texts.is_empty());
        assert_eq!(
            header_action(&pins, 2 * crate::ui::lists::HEADER_KEYS),
            None
        );
    }

    /// 2.4.25: an order the early install turned on stays on only once the worker confirmed it.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn an_early_order_the_worker_never_confirmed_is_turned_off() {
        use super::install::{enable, set_on, settle};
        set_on(PINS);
        assert!(settle(), "not confirmed: turned off");
        assert!(!settle(), "already off");
        enable(PINS);
        assert!(!settle(), "confirmed: kept");
        enable(On::default());
    }
}
