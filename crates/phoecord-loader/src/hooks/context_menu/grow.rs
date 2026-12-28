//! The menus of a build whose builders inline `Vec<MenuItem>::push` (Stable 2.0.101652, task
//! 2.4.34): there is no append helper to detour, so PhoeCord's records go into the finished
//! `Vec<MenuItem>` instead, right after the menu's anchor record:
//! - the message menu: after its build call returns (the patched `call` lands in
//!   [`build_entry_after`], which runs the builder and then [`on_built`] on its return slot);
//! - the user and channel menus: at the entry of the pass each builder hands its finished Vec to
//!   (`user_menu_rows`, `channel_menu_rows`; a detour, [`rows_entry_0`]/[`rows_entry_1`]), before
//!   the pass copies it into the Vec the menu is drawn from.
//!
//! A record is appended as the builder's own inlined push does it ([`grow_push`]): the client's
//! `RawVec<MenuItem>::grow_one` when the Vec is full (so the buffer stays the client's, from its
//! allocator), a copy into the next slot, the length counted. The appended records are then moved
//! right after the anchor ([`move_after`]), as Rust moves values: their bytes are copied, nothing
//! is dropped.
// macOS has no grow-mode entries yet (`prepare` refuses its targets there).
#![cfg_attr(target_os = "macos", allow(dead_code))]

use super::place::{self, Native, Place, Step};
use super::{Menu, STATE, State};
use crate::hooks::ProcessMemory;
#[cfg(windows)]
use crate::hooks::abi::Memory;
use crate::ui::context_menu::{self as layout, ITEM_MAX};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// The client's `RawVec<MenuItem>::grow_one(vec)`, set once by `prepare`.
pub(super) static GROW: AtomicUsize = AtomicUsize::new(0);
/// The record size it grows by (the build's `MenuItem`, checked by `phoecord-sigs`).
pub(super) static GROW_SIZE: AtomicUsize = AtomicUsize::new(0);
/// The originals of the two rows pass detours.
pub(super) static ROWS_ORIGINAL_0: AtomicUsize = AtomicUsize::new(0);
pub(super) static ROWS_ORIGINAL_1: AtomicUsize = AtomicUsize::new(0);
/// How many rows passes can be detoured (the user menu's and the channel menu's).
pub const MAX_PASSES: usize = 2;

/// Where a grow-mode menu's PhoeCord records go: after the anchor record, told by its element id
/// (the first of `ids` the Vec holds) or by its click handler's vtable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Ids(&'static [&'static str]),
    Vtable(usize),
}

/// The index of the anchor among `records` (each `shape.size` bytes, read in turn by `read`).
pub fn anchor_index(
    shape: &crate::ui::context_menu::RecordShape,
    len: usize,
    anchor: Anchor,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
) -> Option<usize> {
    let mut record = [0u8; ITEM_MAX];
    let record = &mut record[..shape.size];
    let mut by_id: Option<(usize, usize)> = None;
    for i in 0..len.min(super::SCAN_MAX) {
        if !read(i, record) {
            return None;
        }
        match anchor {
            Anchor::Vtable(vtable) => {
                let (_, at) = shape.handler?;
                let word = u64::from_le_bytes(record[at..at + 8].try_into().ok()?);
                if word as usize == vtable {
                    return Some(i);
                }
            }
            Anchor::Ids(ids) => {
                // The earliest id in `ids` wins, wherever it is in the menu.
                if let Some(rank) = shape
                    .id_of(record)
                    .and_then(|id| ids.iter().position(|x| *x == id))
                    && by_id.is_none_or(|(best, _)| rank < best)
                {
                    by_id = Some((rank, i));
                }
            }
        }
    }
    by_id.map(|(_, i)| i)
}

/// Appends the record at `item` (`size` bytes) to the `Vec` header at `vec` (capacity, pointer,
/// length) as the builder's inlined push does: `grow(vec)` first when it is full.
///
/// # Safety
/// `vec` must be a live `Vec` header whose buffer holds `size`-byte records, `grow` its
/// `RawVec::grow_one` (room for at least one more record after it returns), and `item` readable
/// for `size` bytes, outside the Vec's buffer.
pub unsafe fn push_with(
    vec: usize,
    item: *const u8,
    size: usize,
    grow: unsafe extern "C" fn(usize),
) {
    let header = vec as *mut usize;
    // SAFETY: forwarded from the caller's contract; the buffer is read after the grow, which may
    // move it.
    unsafe {
        let len = *header.add(2);
        if len == *header {
            grow(vec);
        }
        let end = (*header.add(1) + len * size) as *mut u8;
        std::ptr::copy_nonoverlapping(item, end, size);
        *header.add(2) = len + 1;
    }
}

/// Moves the last `n` records of the `Vec` header at `vec` (`size` bytes each) to right after the
/// record at `anchor`, the records between moving back by `n`.
///
/// # Safety
/// `vec` must be a live `Vec` header whose buffer holds `size`-byte records, with `anchor + 1 + n`
/// at most its length.
pub unsafe fn move_after(vec: usize, anchor: usize, n: usize, size: usize) {
    let header = vec as *const usize;
    // SAFETY: forwarded from the caller's contract: `len * size` bytes of the buffer are the
    // records, all of them initialised.
    unsafe {
        let (ptr, len) = (*header.add(1), *header.add(2));
        let from = (anchor + 1) * size;
        let bytes = std::slice::from_raw_parts_mut(ptr as *mut u8, len * size);
        bytes[from..].rotate_right(n * size);
    }
}

/// Puts the records of the `Vec` header at `vec` (`size` bytes each) in `order`: record `order[i]`
/// comes to index `i`. `false`, with nothing moved, when `order` does not name each record once.
///
/// # Safety
/// `vec` must be a live `Vec` header whose buffer holds `size`-byte records.
pub unsafe fn reorder(vec: usize, order: &[usize], size: usize) -> bool {
    let header = vec as *const usize;
    // SAFETY: forwarded from the caller's contract.
    let (ptr, len) = unsafe { (*header.add(1), *header.add(2)) };
    let mut named = vec![false; len];
    if order.len() != len
        || !order
            .iter()
            .all(|&i| i < len && !std::mem::replace(&mut named[i], true))
    {
        return false;
    }
    // SAFETY: as in `move_after`: `len * size` bytes of the buffer are the records. Each is
    // written back once, so they are moved as Rust moves values and none is dropped or doubled.
    let bytes = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, len * size) };
    let before = bytes.to_vec();
    for (to, &from) in order.iter().enumerate() {
        bytes[to * size..][..size].copy_from_slice(&before[from * size..][..size]);
    }
    true
}

/// The append function grow-mode menus get as their `append`: [`push_with`] through the client's
/// grow, `(vec, item)` as a push helper is called.
pub(super) extern "C" fn grow_push(vec: usize, item: *const u8) {
    let (grow, size) = (
        GROW.load(Ordering::Acquire),
        GROW_SIZE.load(Ordering::Acquire),
    );
    if grow == 0 || size == 0 || size > ITEM_MAX {
        return;
    }
    // SAFETY: `grow` is the client's `RawVec<MenuItem>::grow_one` (`phoecord-sigs` checked it grows
    // records of `size` bytes, the size the builders copy); `vec` is the finished menu Vec the hook
    // was handed on the client's UI thread; `item` is one of PhoeCord's records of that size.
    unsafe {
        let grow: unsafe extern "C" fn(usize) = std::mem::transmute(grow);
        push_with(vec, item, size, grow);
    }
}

/// Why [`insert_finished`] left a finished Vec as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Skip {
    /// The menu has no grow-mode hook.
    NotGrow,
    /// A user menu Vec while no user builder ran since the last insert (another place's menu).
    NoUserBuild,
    /// The Vec's header is not readable.
    Unreadable,
    /// The Vec holds no anchor record.
    NoAnchor,
}

impl Skip {
    pub(super) fn name(self) -> &'static str {
        match self {
            Skip::NotGrow => "no grow-mode hook",
            Skip::NoUserBuild => "no user builder ran since the last menu (another place's Vec)",
            Skip::Unreadable => "the Vec is not readable",
            Skip::NoAnchor => "the Vec holds no anchor record",
        }
    }
}

/// Puts PhoeCord's records for `menu` into the finished `Vec<MenuItem>` at `vec`, right after the
/// anchor: they are appended as copies of it (the same as at a push helper, [`super::append_from`])
/// and then moved there. Nothing when the Vec holds no anchor or PhoeCord's records already.
pub(super) fn insert_finished(state: &State, menu: &Menu, vec: usize) -> Result<(), Skip> {
    // The user menu's ids are the ones its builder was entered with (`on_user`): a pass another
    // builder hands a Vec with the same anchor gets no entries, which would act on a stale user.
    if menu.kind == phoecord_core::MenuKind::User
        && menu.grow.is_some()
        && !super::USER_PENDING.swap(false, Ordering::Relaxed)
    {
        return Err(Skip::NoUserBuild);
    }
    let short = menu.kind == phoecord_core::MenuKind::User
        && vec_ids(menu, vec).is_some_and(|(_, ids)| {
            !is_user_menu(ids.iter().cloned(), false) && is_user_menu(ids, true)
        });
    insert_at_anchor(state, menu, vec)?;
    if short {
        SHORT_MENU_OF.store(super::USER.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    Ok(())
}

/// The user whose menu, handed over by the user menu's own build, held `user-profile` and none of
/// [`USER_MENU_IDS`] (your own menu in the member list: you cannot message yourself or add a note).
/// 0: none yet.
static SHORT_MENU_OF: AtomicU64 = AtomicU64::new(0);

/// Whether the menu of `user` is known to have no more than its profile entry to tell it by
/// (`short_of` is [`SHORT_MENU_OF`]).
fn short_menu(user: u64, short_of: u64) -> bool {
    user != 0 && user == short_of
}

/// The element ids only a DM row's menu holds (Stable 2.0.101989, #1136): its Vec is told by them
/// at any rows pass. The DM builder hands its Vec to the user menu's pass itself
/// (`0x14125fb01` calls `user_menu_rows`), which is taken without them.
pub const DM_ROW_IDS: &[&str] = &["close-dm", "pin-dm"];

/// Whether `ids` (a finished Vec's element ids, in order) are a DM row's menu ([`DM_ROW_IDS`]).
pub fn is_dm_row(ids: impl IntoIterator<Item = Option<String>>) -> bool {
    ids.into_iter()
        .flatten()
        .any(|id| DM_ROW_IDS.contains(&id.as_str()))
}

/// A DM row's menu (Stable 2.0.101989, #1136) was built ([`super::DM_PENDING`]) and the finished
/// Vec at `vec`, handed to rows pass `index`, is it (the user menu's pass, or a Vec with
/// [`DM_ROW_IDS`]): the user menu's entries go in after its anchor (Add Note), with the ids the DM
/// builder was entered with. `false` when no DM row menu is pending or `vec` is not one.
fn insert_dm(state: &State, index: usize, vec: usize) -> bool {
    if !super::DM_PENDING.load(Ordering::Relaxed) {
        return false;
    }
    let Some(menu) = super::grow_user_menu(state) else {
        return false;
    };
    let mem = ProcessMemory;
    let Some((len, ids)) = vec_ids(menu, vec) else {
        return false;
    };
    let user_pass = menu.grow.as_ref().and_then(|g| g.pass) == Some(index);
    if !user_pass && !is_dm_row(ids) {
        return false;
    }
    super::DM_PENDING.store(false, Ordering::Relaxed);
    super::USER_PENDING.store(false, Ordering::Relaxed);
    match insert_at_anchor(state, menu, vec) {
        Ok(()) => {
            if DM_SAID.fetch_add(1, Ordering::Relaxed) < 3 {
                (state.log)(&format!(
                    "context menu: DM row menu: PhoeCord's user menu entries put in at rows pass {index} (length {len} -> {})",
                    mem.word(vec + 0x10)
                        .map_or("?".to_owned(), |l| l.to_string())
                ));
            }
        }
        Err(why) => say_skip(state, menu, vec, why),
    }
    true
}

/// How many DM row menu inserts were logged.
static DM_SAID: AtomicUsize = AtomicUsize::new(0);

/// The element ids only a user menu holds: its profile entry, with its message or note entry
/// beside it (a server member, a voice channel member, a DM row, the member list alike). A channel,
/// server or message menu holds no `user-profile`.
pub const USER_MENU_IDS: &[&str] = &["message-user", "note"];

/// Whether `ids` (a finished Vec's element ids) are a user menu's: `user-profile` and one of
/// [`USER_MENU_IDS`]. Your own menu has neither: while the menu built last is known to be one
/// (`short`: a voice row's, or a [`short_menu`]), its `user-profile` is enough.
pub fn is_user_menu(ids: impl IntoIterator<Item = Option<String>>, short: bool) -> bool {
    let (mut profile, mut other) = (false, false);
    for id in ids.into_iter().flatten() {
        profile |= id == "user-profile";
        other |= USER_MENU_IDS.contains(&id.as_str());
    }
    profile && (other || short)
}

/// The element ids of the records of the Vec at `vec` (`None` per record without one or not
/// readable), as the user menu's shape reads them; `None` when the header is not readable.
fn vec_ids(menu: &Menu, vec: usize) -> Option<(usize, Vec<Option<String>>)> {
    let mem = ProcessMemory;
    let (ptr, len) = (mem.word(vec + 8)?, mem.word(vec + 0x10)?);
    let size = menu.shape.size;
    let mut record = [0u8; ITEM_MAX];
    let record = &mut record[..size];
    let ids = (0..len.min(super::SCAN_MAX))
        .map(|i| {
            mem.read(ptr + i * size, record)
                .then(|| menu.shape.id_of(record).map(str::to_owned))
                .flatten()
        })
        .collect();
    Some((len, ids))
}

/// Rows passes (by index) whose user menu insert by ids was logged, and how many such inserts.
static USER_SAID: AtomicUsize = AtomicUsize::new(0);
static USER_SAID_COUNT: AtomicUsize = AtomicUsize::new(0);

/// A user menu Vec, told by its ids ([`is_user_menu`]), reached rows pass `index` while the user
/// menu's builder ran lately ([`super::user_menu_fresh`]): the user menu's entries go in after its
/// anchor (Add Note), with the ids of the menu that is open. Every Vec the open menu is (re)built
/// into gets them, at whichever pass (2.0.101989 converts a voice channel member's menu again at
/// the generic rows pass, and rebuilds it on every redraw while the pointer moves over it), so
/// the menu never shows a frame without them; a Vec that holds them already gets none again.
/// `false` when `vec` is no user menu or no user menu is open.
fn insert_user(state: &State, index: usize, vec: usize) -> bool {
    if !super::user_menu_fresh() {
        return false;
    }
    let Some(menu) = state
        .menus
        .iter()
        .find(|m| m.kind == phoecord_core::MenuKind::User && m.grow.is_some())
    else {
        return false;
    };
    let Some((len, ids)) = vec_ids(menu, vec) else {
        return false;
    };
    let short = super::voice_menu_open()
        || short_menu(
            super::USER.load(Ordering::Relaxed),
            SHORT_MENU_OF.load(Ordering::Relaxed),
        );
    if !is_user_menu(ids, short) {
        return false;
    }
    super::USER_PENDING.store(false, Ordering::Relaxed);
    match insert_at_anchor(state, menu, vec) {
        Ok(()) => {
            let after = ProcessMemory.word(vec + 0x10).unwrap_or(len);
            let bit = 1 << index.min(usize::BITS as usize - 1);
            let first = USER_SAID.fetch_or(bit, Ordering::Relaxed) & bit == 0;
            if after > len && (first || USER_SAID_COUNT.fetch_add(1, Ordering::Relaxed) < 3) {
                (state.log)(&format!(
                    "context menu: user menu Vec told by its ids at rows pass {index}: PhoeCord's entries put in (length {len} -> {after})"
                ));
            }
        }
        Err(why) => say_skip(state, menu, vec, why),
    }
    true
}

/// [`insert_finished`] past the user menu's build check.
fn insert_at_anchor(state: &State, menu: &Menu, vec: usize) -> Result<(), Skip> {
    let Some(grow) = &menu.grow else {
        return Err(Skip::NotGrow);
    };
    insert_at(state, menu, vec, grow.anchor).map(|_| ())
}

/// Puts `menu`'s records into the finished Vec at `vec`, right after the record `anchor` names;
/// how many went in.
pub(super) fn insert_at(
    state: &State,
    menu: &Menu,
    vec: usize,
    anchor: Anchor,
) -> Result<usize, Skip> {
    let mem = ProcessMemory;
    let (Some(ptr), Some(len)) = (mem.word(vec + 8), mem.word(vec + 0x10)) else {
        return Err(Skip::Unreadable);
    };
    let size = menu.shape.size;
    let Some(anchor) = anchor_index(&menu.shape, len, anchor, |i, buf| {
        mem.read(ptr + i * size, buf)
    }) else {
        return Err(Skip::NoAnchor);
    };
    super::append_from(state, menu, vec, Some(anchor));
    let after = mem.word(vec + 0x10).unwrap_or(len);
    let n = after.saturating_sub(len);
    if n > 0 && after > anchor + 1 && !place_user_rows(state, menu, vec, len, anchor) {
        // SAFETY: `vec` is the finished menu Vec the hook was handed on the client's UI thread;
        // its last `n` records are the ones just appended, after the anchor at `anchor < len`.
        unsafe { move_after(vec, anchor, n, size) };
    }
    Ok(n)
}

/// Puts the rows PhoeCord just appended to the user menu Vec at `vec` (after its `len` own records)
/// where Vencord has them ([`place::arrange`]), with the separators that takes. `false`, with the
/// Vec as it was, where nothing goes elsewhere than after the anchor, or this build's separator
/// record is not known ([`super::section_boundary`]).
fn place_user_rows(state: &State, menu: &Menu, vec: usize, len: usize, anchor: usize) -> bool {
    if menu.kind != phoecord_core::MenuKind::User {
        return false;
    }
    let mem = ProcessMemory;
    let size = menu.shape.size;
    let (Some(ptr), Some(after)) = (mem.word(vec + 8), mem.word(vec + 0x10)) else {
        return false;
    };
    if after > super::SCAN_MAX {
        return false;
    }
    let Ok(shown) = state.shown.try_read() else {
        return false;
    };
    let mut record = [0u8; ITEM_MAX];
    let record = &mut record[..size];
    let mut own = Vec::with_capacity(after - len);
    for i in len..after {
        if !mem.read(ptr + i * size, record) {
            return false;
        }
        // A submenu row of PhoeCord's has its id elsewhere: it stays at the anchor.
        let id = menu.shape.id_of(record);
        own.push(
            shown
                .iter()
                .find(|s| id.is_some() && layout::inline_id(id.unwrap_or_default()) == Some(s.id))
                .map_or(Place::Anchor, |s| place::place_of(&s.plugin, &s.entry)),
        );
    }
    drop(shown);
    if own.iter().all(|p| *p == Place::Anchor) {
        return false;
    }
    let Some(tags) = (0..len)
        .map(|i| mem.word(ptr + i * size))
        .collect::<Option<Vec<usize>>>()
    else {
        return false;
    };
    let Some((separator, _)) = super::section_boundary(&tags, anchor, size) else {
        return false;
    };
    // `section_boundary` checked that the anchor is a plain entry: every other kind of record but
    // the separator opens a submenu ("Roles" is of another kind than PhoeCord's submenu rows).
    let plain = tags[anchor];
    let native: Vec<Native> = tags
        .iter()
        .map(|&t| match t {
            t if t == phoecord_sigs::layout::MENU_ITEM_SEPARATOR_TAG as usize => Native::Separator,
            t if t == plain => Native::Entry,
            _ => Native::Submenu,
        })
        .collect();
    let steps = place::arrange(&native, anchor, &own);
    let mut lines = after;
    let order: Vec<usize> = steps
        .iter()
        .map(|step| match step {
            Step::Native(i) => *i,
            Step::Own(k) => len + k,
            Step::Separator => {
                grow_push(vec, separator.as_ptr());
                lines += 1;
                lines - 1
            }
        })
        .collect();
    // SAFETY: `vec` is the finished menu Vec the hook was handed on the client's UI thread; its
    // records are the menu's own, PhoeCord's rows and the separators just pushed.
    let placed = unsafe { reorder(vec, &order, size) };
    if PLACED_SAID.fetch_add(1, Ordering::Relaxed) == 0 {
        (state.log)(&format!(
            "context menu: user menu rows put in Vencord's places: {placed} ({steps:?})"
        ));
    }
    // With separators pushed the rows cannot go back to one place after the anchor.
    placed || lines > after
}

/// How often [`place_user_rows`] placed rows, for its one log line.
static PLACED_SAID: AtomicUsize = AtomicUsize::new(0);

/// The (menu, reason) pairs whose skip was logged ([`say_skip`]).
static SKIPS_SAID: Mutex<Vec<(phoecord_core::MenuKind, Skip)>> = Mutex::new(Vec::new());

/// Says once per menu and reason why a finished Vec got no PhoeCord entries, with what the Vec
/// holds (the length, each record's element id, and for an anchor told by its handler, the
/// handler vtables as RVAs), so a live check names the cause at once.
fn say_skip(state: &State, menu: &Menu, vec: usize, why: Skip) {
    let Ok(mut said) = SKIPS_SAID.try_lock() else {
        return;
    };
    if said.contains(&(menu.kind, why)) {
        return;
    }
    said.push((menu.kind, why));
    drop(said);
    let what = match why {
        Skip::NoAnchor => describe_vec(menu, vec),
        _ => String::new(),
    };
    let anchor = match menu.grow.as_ref().map(|g| g.anchor) {
        Some(Anchor::Ids(ids)) => format!("anchor ids {ids:?}"),
        Some(Anchor::Vtable(v)) => format!("anchor handler vtable {}", place(v)),
        None => "no anchor".to_owned(),
    };
    (state.log)(&format!(
        "context menu: {} menu: a finished Vec {vec:#x} got no PhoeCord entries: {} ({anchor}){what}",
        menu.kind.name(),
        why.name()
    ));
}

/// The length of the Vec at `vec` and, per record, its element id (`-`: none) and its handler
/// vtable (as a place in the client), for the line of [`say_skip`].
fn describe_vec(menu: &Menu, vec: usize) -> String {
    let mem = ProcessMemory;
    let (Some(ptr), Some(len)) = (mem.word(vec + 8), mem.word(vec + 0x10)) else {
        return "; the Vec is not readable".into();
    };
    let shape = &menu.shape;
    let mut record = [0u8; ITEM_MAX];
    let record = &mut record[..shape.size];
    let mut ids = Vec::new();
    let mut vtables: Vec<usize> = Vec::new();
    for i in 0..len.min(40) {
        if !mem.read(ptr + i * shape.size, record) {
            ids.push("?".to_owned());
            continue;
        }
        ids.push(shape.id_of(record).unwrap_or("-").to_owned());
        if let Some((_, at)) = shape.handler {
            let word = u64::from_le_bytes(record[at..at + 8].try_into().unwrap_or([0; 8])) as usize;
            if word != 0 && !vtables.contains(&word) {
                vtables.push(word);
            }
        }
    }
    let vtables: Vec<String> = vtables.into_iter().map(place).collect();
    format!(
        "; length {len}, ids [{}], handler vtables [{}]",
        ids.join(" "),
        vtables.join(" ")
    )
}

/// `addr` as an RVA of the client's image (`rva 0x...`), or as an address outside it.
pub(super) fn place(addr: usize) -> String {
    match image_range() {
        Some((base, len)) if addr >= base && addr < base + len => {
            format!("rva {:#x}", addr - base)
        }
        _ => format!("{addr:#x} (outside the client's image)"),
    }
}

/// The client exe's base and image size.
#[cfg(windows)]
fn image_range() -> Option<(usize, usize)> {
    use std::sync::OnceLock;
    static RANGE: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    *RANGE.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        if base == 0 {
            return None;
        }
        let mem = ProcessMemory;
        // `e_lfanew`, then `SizeOfImage` in the optional header (PE32+: +0x18 + 0x38).
        let mut b = [0u8; 4];
        if !mem.read(base + 0x3c, &mut b) {
            return None;
        }
        let nt = base + u32::from_le_bytes(b) as usize;
        if !mem.read(nt + 0x18 + 0x38, &mut b) {
            return None;
        }
        Some((base, u32::from_le_bytes(b) as usize))
    })
}

#[cfg(not(windows))]
fn image_range() -> Option<(usize, usize)> {
    None
}

/// The function `addr` is in, by the image's unwind table (Windows), as a place.
#[cfg(windows)]
fn function_of(addr: usize) -> String {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry;
    let mut base = 0u64;
    // SAFETY: a lookup in the loaded modules' function tables; `base` receives the module's base,
    // no history table.
    let entry = unsafe { RtlLookupFunctionEntry(addr as u64, &mut base, std::ptr::null_mut()) };
    if entry.is_null() {
        return "no function entry".into();
    }
    // SAFETY: a non-null result points at the module's `RUNTIME_FUNCTION` for `addr`.
    let begin = unsafe { (*entry).BeginAddress } as usize;
    place(base as usize + begin)
}

#[cfg(not(windows))]
fn function_of(_addr: usize) -> String {
    "function unknown".into()
}

/// Rows passes (by index) whose first call was logged.
static ROWS_SAID: AtomicUsize = AtomicUsize::new(0);

/// The rows pass `index` was entered with the finished `Vec<MenuItem>` at `vec`.
extern "C" fn on_rows(index: usize, vec: usize) {
    super::count_call(super::CALL_ROWS);
    let Some(state) = STATE.get() else { return };
    state.breaker.guard(
        &state.log,
        || (),
        || {
            let bit = 1 << index.min(usize::BITS as usize - 1);
            if ROWS_SAID.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
                let menus: Vec<&str> = state
                    .menus
                    .iter()
                    .filter(|m| m.grow.as_ref().and_then(|g| g.pass) == Some(index))
                    .map(|m| m.kind.name())
                    .collect();
                (state.log)(&format!(
                    "context menu: rows pass {index} ({}) first entered, Vec {vec:#x} of length {}",
                    menus.join(", "),
                    ProcessMemory
                        .word(vec + 0x10)
                        .map_or("?".to_owned(), |l| l.to_string())
                ));
            }
            // A DM row's menu (2.0.101989) gets the user menu's entries at whichever pass it
            // reaches.
            if insert_dm(state, index, vec) {
                return;
            }
            // A user menu, at any pass and on every rebuild of the open menu.
            if insert_user(state, index, vec) {
                return;
            }
            for menu in &state.menus {
                if menu.grow.as_ref().and_then(|g| g.pass) != Some(index) {
                    continue;
                }
                match insert_finished(state, menu, vec) {
                    Ok(()) => return,
                    Err(why) => say_skip(state, menu, vec, why),
                }
            }
        },
    );
}

/// The distinct places the message menu's builder returned to (its callers), logged once each.
static BUILT_FROM: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

/// Whether `ret` is new among `seen` (taken into a free slot); `false` when seen or full.
fn first_seen(seen: &[AtomicUsize], ret: usize) -> bool {
    for slot in seen {
        match slot.compare_exchange(0, ret, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(v) if v == ret => return false,
            Err(_) => {}
        }
    }
    false
}

/// The message menu's builder returned its `Vec<MenuItem>` in `out`, to `ret` in its caller.
extern "C" fn on_built(out: usize, ret: usize) {
    let Some(state) = STATE.get() else { return };
    state.breaker.guard(
        &state.log,
        || (),
        || {
            if first_seen(&BUILT_FROM, ret) {
                (state.log)(&format!(
                    "context menu: message menu built, returned to {} (in {}), Vec of length {}",
                    place(ret),
                    function_of(ret),
                    ProcessMemory
                        .word(out + 0x10)
                        .map_or("?".to_owned(), |l| l.to_string())
                ));
            }
            if let Some(menu) = state.menus.iter().find(|m| {
                m.kind == phoecord_core::MenuKind::Message
                    && m.grow.as_ref().is_some_and(|g| g.pass.is_none())
            }) && let Err(why) = insert_finished(state, menu, out)
            {
                say_skip(state, menu, out, why);
            }
        },
    );
    super::BUILD_TARGET.set(None);
}

/// The client's `RawVec<MenuItem>::grow_one` original, behind the trace detour ([`grow_trace_entry`]).
pub(super) static GROW_TRACE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// The distinct callers of the grow seen ([`on_grow`]).
#[cfg_attr(not(windows), allow(dead_code))]
static GROWN_FROM: [AtomicUsize; 16] = [const { AtomicUsize::new(0) }; 16];

/// A diagnostic: every menu builder of a grow-mode build calls `RawVec<MenuItem>::grow_one` at its
/// first push (an empty Vec is full), so the functions it is called from are the builders that
/// really run on a right click; each is logged once, with where it is. Windows only.
#[cfg_attr(not(windows), allow(dead_code))]
extern "C" fn on_grow(ret: usize) {
    super::count_call(super::CALL_GROW);
    let Some(state) = STATE.get() else { return };
    state.breaker.guard(
        &state.log,
        || (),
        || {
            if first_seen(&GROWN_FROM, ret) {
                (state.log)(&format!(
                    "context menu: a menu Vec grows from {} (in {})",
                    place(ret),
                    function_of(ret)
                ));
            }
        },
    );
}

/// The trace detour on `RawVec<MenuItem>::grow_one(vec)`: [`on_grow`] with the return address,
/// then the grow with `rcx` as it came. Alignment: one push and `0x20`.
#[cfg(windows)]
#[unsafe(naked)]
pub(super) unsafe extern "C" fn grow_trace_entry() {
    std::arch::naked_asm!(
        "push rcx",
        "sub rsp, 0x20",
        "mov rcx, [rsp + 0x28]",
        "call {hook}",
        "add rsp, 0x20",
        "pop rcx",
        "jmp qword ptr [rip + {original}]",
        hook = sym on_grow,
        original = sym GROW_TRACE_ORIGINAL,
    );
}

/// The two rows pass detours: [`on_rows`] with the pass's index and the Vec (`rdx`), then the
/// pass with every register and the stack as they came. Alignment: four pushes and `0x28`.
#[cfg(windows)]
macro_rules! rows_slot {
    ($entry:ident, $original:ident, $index:literal) => {
        #[unsafe(naked)]
        pub(super) unsafe extern "C" fn $entry() {
            std::arch::naked_asm!(
                "push rcx",
                "push rdx",
                "push r8",
                "push r9",
                "sub rsp, 0x28",
                concat!("mov ecx, ", $index),
                "call {hook}",
                "add rsp, 0x28",
                "pop r9",
                "pop r8",
                "pop rdx",
                "pop rcx",
                "jmp qword ptr [rip + {original}]",
                hook = sym on_rows,
                original = sym $original,
            );
        }
    };
}
#[cfg(windows)]
rows_slot!(rows_entry_0, ROWS_ORIGINAL_0, "0");
#[cfg(windows)]
rows_slot!(rows_entry_1, ROWS_ORIGINAL_1, "1");

/// Linux (System V): the rows pass takes `(out, &Vec)`, so the Vec is in `rsi`, which
/// [`on_rows`] takes as it comes; `rdi`..`r9` and `xmm0`..`xmm7` are kept around the hook
/// (`sysv_saved!`).
#[cfg(target_os = "linux")]
macro_rules! rows_slot {
    ($entry:ident, $original:ident, $index:literal) => {
        #[unsafe(naked)]
        pub(super) unsafe extern "C" fn $entry() {
            std::arch::naked_asm!(
                sysv_saved!($index; "{hook}"),
                "jmp qword ptr [rip + {original}]",
                hook = sym on_rows,
                original = sym $original,
            );
        }
    };
}
#[cfg(target_os = "linux")]
rows_slot!(rows_entry_0, ROWS_ORIGINAL_0, "mov edi, 0");
#[cfg(target_os = "linux")]
rows_slot!(rows_entry_1, ROWS_ORIGINAL_1, "mov edi, 1");

/// Grow mode has no arm64 entries yet: `prepare` refuses its targets on macOS.
#[cfg(target_os = "macos")]
pub(super) unsafe extern "C" fn rows_entry_0() {}
#[cfg(target_os = "macos")]
pub(super) unsafe extern "C" fn rows_entry_1() {}
#[cfg(target_os = "macos")]
pub(super) unsafe extern "C" fn build_entry_after() {}
/// The grow trace is Windows only (it names places by the unwind table).
#[cfg(not(windows))]
pub(super) unsafe extern "C" fn grow_trace_entry() {}

/// The detour entry and original of rows pass `i`.
pub(super) fn rows_slot(i: usize) -> Option<(unsafe extern "C" fn(), &'static AtomicUsize)> {
    match i {
        0 => Some((rows_entry_0 as unsafe extern "C" fn(), &ROWS_ORIGINAL_0)),
        1 => Some((rows_entry_1 as unsafe extern "C" fn(), &ROWS_ORIGINAL_1)),
        _ => None,
    }
}

/// The detour on the message menu's builder on a grow-mode build (its entry, so every caller of
/// the builder goes through it: on 2.0.101652 the call the locator names showed no sign of running
/// on a right click, so the hook is no longer on one of the builder's two call sites): reads
/// the ids from the build context as [`super::build_entry`] does, then calls the builder itself
/// with the four argument registers and eight stack arguments as they came (2.0.101652's builder
/// takes three on the stack), then [`on_built`] with its return slot, and returns that slot as the
/// builder does ([`on_built`] also gets the caller's return address, at `[rsp + 0x88]` then).
/// `rbx`, `rsi`, `rdi` and `r12` (callee-saved) keep the arguments across the calls.
/// Alignment: four pushes and `0x68`; the caller's stack arguments start at `[rsp + 0xb0]` (0x68,
/// four pushes, the return address and the caller's home area).
#[cfg(windows)]
#[unsafe(naked)]
pub(super) unsafe extern "C" fn build_entry_after() {
    std::arch::naked_asm!(
        "push rbx",
        "push rsi",
        "push rdi",
        "push r12",
        "sub rsp, 0x68",
        "mov rbx, rcx",
        "mov rsi, rdx",
        "mov rdi, r8",
        "mov r12, r9",
        "mov rcx, rdx",
        "mov rdx, r8",
        "call {ids}",
        "mov rax, [rsp + 0xb0]",
        "mov [rsp + 0x20], rax",
        "mov rax, [rsp + 0xb8]",
        "mov [rsp + 0x28], rax",
        "mov rax, [rsp + 0xc0]",
        "mov [rsp + 0x30], rax",
        "mov rax, [rsp + 0xc8]",
        "mov [rsp + 0x38], rax",
        "mov rax, [rsp + 0xd0]",
        "mov [rsp + 0x40], rax",
        "mov rax, [rsp + 0xd8]",
        "mov [rsp + 0x48], rax",
        "mov rax, [rsp + 0xe0]",
        "mov [rsp + 0x50], rax",
        "mov rax, [rsp + 0xe8]",
        "mov [rsp + 0x58], rax",
        "mov rcx, rbx",
        "mov rdx, rsi",
        "mov r8, rdi",
        "mov r9, r12",
        "call qword ptr [rip + {builder}]",
        "mov rcx, rbx",
        "mov rdx, [rsp + 0x88]",
        "call {hook}",
        "mov rax, rbx",
        "add rsp, 0x68",
        "pop r12",
        "pop rdi",
        "pop rsi",
        "pop rbx",
        "ret",
        ids = sym super::on_build,
        builder = sym super::BUILDER,
        hook = sym on_built,
    );
}

/// Linux (System V): the detour on the message menu's builder on a grow-mode build. The
/// builder takes its return slot in `rdi`, the context in `rsi` and the weak pair in `rdx` (and a
/// float in `xmm0`), so [`super::on_build`] reads the ids from `rsi` and `rdx` with every argument
/// register kept; then the builder runs with them as they came and eight stack words copied from
/// the caller's (2.0.101652's builder reads none, older ones one), then [`on_built`] with the
/// return slot and the caller's return address (`[rsp + 0x48]` then), and the slot goes back in
/// `rax` as the builder does. `rbx` (callee-saved) keeps the slot.
/// Alignment: the save block sits on the entry's alignment (six pushes and `0x88`), the rest on
/// one push and `0x40`; the caller's stack words then start at `[rsp + 0x50]`.
#[cfg(target_os = "linux")]
#[unsafe(naked)]
pub(super) unsafe extern "C" fn build_entry_after() {
    std::arch::naked_asm!(
        sysv_saved!("mov rdi, rsi", "mov rsi, rdx"; "{ids}"),
        "push rbx",
        "sub rsp, 0x40",
        "mov rbx, rdi",
        "mov rax, [rsp + 0x50]",
        "mov [rsp], rax",
        "mov rax, [rsp + 0x58]",
        "mov [rsp + 0x8], rax",
        "mov rax, [rsp + 0x60]",
        "mov [rsp + 0x10], rax",
        "mov rax, [rsp + 0x68]",
        "mov [rsp + 0x18], rax",
        "mov rax, [rsp + 0x70]",
        "mov [rsp + 0x20], rax",
        "mov rax, [rsp + 0x78]",
        "mov [rsp + 0x28], rax",
        "mov rax, [rsp + 0x80]",
        "mov [rsp + 0x30], rax",
        "mov rax, [rsp + 0x88]",
        "mov [rsp + 0x38], rax",
        "call qword ptr [rip + {builder}]",
        "mov rdi, rbx",
        "mov rsi, [rsp + 0x48]",
        "call {hook}",
        "mov rax, rbx",
        "add rsp, 0x40",
        "pop rbx",
        "ret",
        ids = sym super::on_build,
        builder = sym super::BUILDER,
        hook = sym on_built,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::context_menu::{RecordShape, inline_id};

    const SIZE: usize = 0x40;

    fn shape() -> RecordShape {
        RecordShape {
            size: SIZE,
            handler: Some((0x10, 0x18)),
            label_ptr: 0x20,
            label_len: 0x28,
            element_id: 0x30,
            ..RecordShape::ITEM
        }
    }

    fn record(id: Option<&str>, vtable: usize) -> [u8; SIZE] {
        let mut r = [0u8; SIZE];
        r[0x18..0x20].copy_from_slice(&(vtable as u64).to_le_bytes());
        if let Some(id) = id {
            r[0x30..0x40].copy_from_slice(&inline_id(id).unwrap());
        }
        r
    }

    #[test]
    fn a_dm_row_menu_is_told_by_close_dm_or_pin_dm() {
        // 2.0.101989's DM row menu (#1136), as the live check read it.
        let dm = [
            None,
            None,
            Some("pin-dm"),
            Some("favorites-add"),
            Some("user-profile"),
            Some("note"),
            Some("close-dm"),
            Some("ignore"),
            Some("block"),
        ];
        assert!(is_dm_row(dm.map(|id| id.map(str::to_owned))));
        assert!(is_dm_row([Some("close-dm".to_owned())]));
        // A user menu elsewhere (the member list) has neither.
        let user = [
            Some("user-profile"),
            Some("note"),
            Some("message-user"),
            None,
        ];
        assert!(!is_dm_row(user.map(|id| id.map(str::to_owned))));
        assert!(!is_dm_row(Vec::<Option<String>>::new()));
        // And the DM row menu's records get the user menu's entries after Add Note.
        let records = dm.map(|id| record(id, 0));
        let at = anchor_index(
            &shape(),
            records.len(),
            Anchor::Ids(crate::ui::context_menu::USER_GROW_ANCHORS),
            |i, buf| {
                buf.copy_from_slice(&records[i]);
                true
            },
        );
        assert_eq!(at, Some(5));
    }

    fn owned<const N: usize>(ids: [Option<&str>; N]) -> [Option<String>; N] {
        ids.map(|id| id.map(str::to_owned))
    }

    #[test]
    fn a_user_menu_is_told_by_its_ids_at_any_pass_and_a_channel_menu_is_not() {
        // 2.0.101989's voice channel member menu as the generic rows pass gets it (live log).
        let voice = owned([
            Some("user-profile"),
            Some("row-mention"),
            Some("message-user"),
            None,
            Some("note"),
            None,
            Some("row-mute"),
            Some("ignore"),
            Some("block"),
            Some("row-server-mute"),
            Some("row-disconnect"),
        ]);
        assert!(is_user_menu(voice, false));
        // The user menu's own pass, and a DM row's.
        assert!(is_user_menu(
            owned([
                None,
                Some("user-profile"),
                None,
                Some("message-user"),
                None,
                Some("note"),
            ]),
            false
        ));
        assert!(is_user_menu(
            owned([
                Some("pin-dm"),
                Some("user-profile"),
                Some("note"),
                Some("close-dm"),
            ]),
            false
        ));
        // A channel menu, a message menu, a lone profile entry: not a user menu.
        assert!(!is_user_menu(
            owned([
                Some("mark-read"),
                None,
                Some("copy-link"),
                Some("mute-channel"),
                Some("copy-id"),
            ]),
            false
        ));
        assert!(!is_user_menu(
            owned([
                Some("reply"),
                Some("forward"),
                Some("copy-text"),
                Some("copy-link"),
                Some("copy-id"),
            ]),
            false
        ));
        assert!(!is_user_menu(owned([Some("user-profile"), None]), false));
        // Your own voice row's menu: told by its builder's options, and only with its profile.
        assert!(is_user_menu(
            owned([None, Some("user-profile"), None]),
            true
        ));
        assert!(!is_user_menu(owned([Some("copy-link"), None]), true));
        assert!(!is_user_menu(Vec::<Option<String>>::new(), true));
    }

    #[test]
    fn your_own_menu_in_the_member_list_is_told_once_its_build_showed_it() {
        // Your own menu as the live log has it: no Message, no Add Note.
        let own = || owned([None, Some("user-profile"), None, None, None]);
        assert!(!is_user_menu(own(), short_menu(7, 0)), "not seen yet");
        assert!(is_user_menu(own(), short_menu(7, 7)));
        assert!(!is_user_menu(own(), short_menu(8, 7)), "someone else's");
        assert!(!is_user_menu(own(), short_menu(0, 0)), "no user read");
    }

    /// A client `Vec` header over a buffer of the global allocator, as the stand-in grow frees it.
    #[repr(C)]
    struct Header {
        cap: usize,
        ptr: usize,
        len: usize,
    }

    fn header(records: &[[u8; SIZE]]) -> Box<Header> {
        let mut buf = records.concat();
        buf.shrink_to_fit();
        let cap = records.len();
        let mut buf = std::mem::ManuallyDrop::new(buf);
        Box::new(Header {
            cap,
            ptr: buf.as_mut_ptr() as usize,
            len: cap,
        })
    }

    fn records(h: &Header) -> Vec<[u8; SIZE]> {
        // SAFETY: the header's buffer holds `len` records of `SIZE` bytes.
        let bytes = unsafe { std::slice::from_raw_parts(h.ptr as *const u8, h.len * SIZE) };
        bytes.chunks(SIZE).map(|c| c.try_into().unwrap()).collect()
    }

    thread_local! {
        static GROWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The client's `RawVec::grow_one` stand-in: doubles the buffer (at least 4), moves the
    /// records, frees the old buffer, counts its calls.
    extern "C" fn stand_in_grow(vec: usize) {
        GROWN.with(|g| g.set(g.get() + 1));
        // SAFETY: the tests hand it a live `Header` whose buffer came from `header` or from here.
        unsafe {
            let h = &mut *(vec as *mut Header);
            let cap = (h.cap * 2).max(4);
            let mut new = std::mem::ManuallyDrop::new(vec![0u8; cap * SIZE]);
            std::ptr::copy_nonoverlapping(h.ptr as *const u8, new.as_mut_ptr(), h.len * SIZE);
            drop(Vec::from_raw_parts(
                h.ptr as *mut u8,
                h.cap * SIZE,
                h.cap * SIZE,
            ));
            h.cap = cap;
            h.ptr = new.as_mut_ptr() as usize;
        }
    }

    fn free(h: &Header) {
        // SAFETY: the buffer came from the global allocator with `cap * SIZE` bytes.
        unsafe {
            drop(Vec::from_raw_parts(
                h.ptr as *mut u8,
                h.cap * SIZE,
                h.cap * SIZE,
            ))
        };
    }

    fn ids(h: &Header) -> Vec<String> {
        records(h)
            .iter()
            .map(|r| shape().id_of(r).unwrap_or("-").to_owned())
            .collect()
    }

    #[test]
    fn each_caller_is_new_once_and_the_list_stops_when_full() {
        let seen: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
        assert!(first_seen(&seen, 0x10));
        assert!(!first_seen(&seen, 0x10));
        assert!(first_seen(&seen, 0x20));
        assert!(!first_seen(&seen, 0x30), "full: not said");
        assert!(!first_seen(&seen, 0x20));
    }

    #[test]
    fn a_full_vec_is_grown_by_the_client_first_then_the_record_copied_and_counted() {
        let mut h = header(&[record(Some("a"), 0), record(Some("b"), 0)]);
        let vec = &mut *h as *mut Header as usize;
        GROWN.with(|g| g.set(0));
        let new = record(Some("pc-1"), 0);
        // SAFETY: a live stand-in header and grow; the record is outside its buffer.
        unsafe { push_with(vec, new.as_ptr(), SIZE, stand_in_grow) };
        assert_eq!(GROWN.with(std::cell::Cell::get), 1, "full: grown once");
        let new = record(Some("pc-2"), 0);
        // SAFETY: as above.
        unsafe { push_with(vec, new.as_ptr(), SIZE, stand_in_grow) };
        assert_eq!(
            GROWN.with(std::cell::Cell::get),
            1,
            "room left: not grown again"
        );
        assert_eq!(ids(&h), ["a", "b", "pc-1", "pc-2"]);
        assert_eq!((h.len, h.cap), (4, 4));
        free(&h);
    }

    #[test]
    fn appended_records_move_right_after_the_anchor_and_the_rest_keeps_its_order() {
        let mut h = header(&[
            record(Some("reply"), 0),
            record(Some("copy-link"), 0),
            record(Some("copy-id"), 0),
            record(None, 0),
            record(Some("delete"), 0),
        ]);
        let vec = &mut *h as *mut Header as usize;
        for id in ["pc-1", "pc-2"] {
            let r = record(Some(id), 0);
            // SAFETY: a live stand-in header and grow.
            unsafe { push_with(vec, r.as_ptr(), SIZE, stand_in_grow) };
        }
        // SAFETY: the anchor is record 1, two records were appended.
        unsafe { move_after(vec, 1, 2, SIZE) };
        assert_eq!(
            ids(&h),
            [
                "reply",
                "copy-link",
                "pc-1",
                "pc-2",
                "copy-id",
                "-",
                "delete"
            ]
        );
        free(&h);
    }

    #[test]
    fn records_are_put_in_an_order_that_names_each_once_and_in_no_other() {
        let h = header(&["a", "b", "c", "d"].map(|id| record(Some(id), 0)));
        let vec = &*h as *const Header as usize;
        for wrong in [&[0, 1, 2][..], &[0, 1, 2, 2], &[0, 1, 2, 4]] {
            // SAFETY: a live stand-in header.
            assert!(!unsafe { reorder(vec, wrong, SIZE) });
            assert_eq!(ids(&h), ["a", "b", "c", "d"]);
        }
        // SAFETY: as above.
        assert!(unsafe { reorder(vec, &[2, 0, 3, 1], SIZE) });
        assert_eq!(ids(&h), ["c", "a", "d", "b"]);
        free(&h);
    }

    #[test]
    fn the_anchor_is_the_first_listed_id_present_or_the_record_with_the_vtable() {
        let menu = [
            record(Some("user-profile"), 0),
            record(Some("message-user"), 0),
            record(Some("note"), 0),
            record(None, 0xabc0),
            record(Some("close-dm"), 0),
        ];
        let read = |i: usize, buf: &mut [u8]| {
            buf.copy_from_slice(&menu[i]);
            true
        };
        let s = shape();
        let ids: &[&str] = &["note", "message-user", "user-profile"];
        assert_eq!(
            anchor_index(&s, menu.len(), Anchor::Ids(ids), read),
            Some(2)
        );
        // A menu without "note" (another place) takes the next one listed.
        assert_eq!(anchor_index(&s, 2, Anchor::Ids(ids), read), Some(1));
        assert_eq!(
            anchor_index(&s, menu.len(), Anchor::Vtable(0xabc0), read),
            Some(3)
        );
        assert_eq!(
            anchor_index(&s, menu.len(), Anchor::Vtable(0xdef0), read),
            None
        );
        assert_eq!(
            anchor_index(&s, menu.len(), Anchor::Ids(&["copy-link"]), read),
            None
        );
    }
}
