//! The server list's entries and its open folders where the client builds them of UI nodes (Canary
//! 2.0.102272 and later).
//!
//! The folder drawer makes each part, styles it and then adds it to its parent with one call. Once
//! the drawer is done the parts are out of reach, so those four calls ([`FolderParts`]) go through
//! here: HorizontalServerList turns the folder ([`server_row::turn_part`]) and BetterFolders hides
//! what its column does not show ([`folder_column::hide_part`]) just before a part is added.
//! An entry and the line under the direct messages are out of reach once they are elements, so the
//! two calls that make them ([`EntryParts`]) go through here too, for the row.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.

use crate::hooks::{folder_column, server_row};
use phoecord_sigs::locate::server_row::{EntryParts, FolderParts};
use std::sync::atomic::{AtomicUsize, Ordering};

/// What one of the calls adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The backdrop, to the folder.
    Backdrop,
    /// The folder's tile, to the folder.
    Tile,
    /// The column the servers stand in, to the folder's list.
    Servers,
    /// The list, to the folder.
    List,
}

/// `child_node(parent, child) -> parent`.
type ChildNodeFn = unsafe extern "C-unwind" fn(usize, usize) -> usize;

/// `into_any(out, node) -> out`.
type IntoAnyFn = unsafe extern "C-unwind" fn(usize, usize) -> usize;

static CHILD_NODE: AtomicUsize = AtomicUsize::new(0);
static INTO_ANY: AtomicUsize = AtomicUsize::new(0);

/// Points the four calls here. A call pointed elsewhere is not taken back: what the plugins do in
/// it goes by whether they are on.
///
/// # Safety
/// `parts` is what the structural locators found in this image, as addresses of this process.
pub unsafe fn prepare(parts: &FolderParts) -> Result<(), String> {
    let calls: [(usize, ChildNodeFn); 4] = [
        (parts.backdrop, add::<0>),
        (parts.tile, add::<1>),
        (parts.servers, add::<2>),
        (parts.list, add::<3>),
    ];
    if CHILD_NODE.swap(parts.child_node, Ordering::AcqRel) != 0 {
        return Err("a folder's parts were prepared twice".into());
    }
    for (site, detour) in calls {
        // SAFETY: a `call rel32` of the two-argument `child_node` (the caller's contract); the
        // detour calls `child_node` itself with both arguments.
        unsafe { redirect(site, detour as *const () as usize, parts.child_node) }?;
    }
    Ok(())
}

/// Points the two calls that make elements of the list's line and of its entries here, as
/// [`prepare`] does.
///
/// # Safety
/// As [`prepare`].
pub unsafe fn prepare_entries(parts: &EntryParts) -> Result<(), String> {
    if INTO_ANY.swap(parts.into_any, Ordering::AcqRel) != 0 {
        return Err("the list's entries were prepared twice".into());
    }
    let calls: [(usize, IntoAnyFn); 2] = [(parts.line, line), (parts.entry, entry)];
    for (site, detour) in calls {
        // SAFETY: a `call rel32` of the two-argument `into_any` (the caller's contract); the
        // detour calls `into_any` itself with both arguments.
        unsafe { redirect(site, detour as *const () as usize, parts.into_any) }?;
    }
    Ok(())
}

/// Points the call at `site` to `detour`, when it is one of `callee`.
///
/// # Safety
/// `site` is a `call rel32` of the client's `callee`, whose signature `detour` has.
unsafe fn redirect(site: usize, detour: usize, callee: usize) -> Result<(), String> {
    // SAFETY: forwarded.
    let old = unsafe { crate::hooks::context_menu::redirect_call(site, detour) }
        .map_err(|e| format!("{site:#x}: {e}"))?;
    if old != callee {
        return Err(format!("{site:#x} called {old:#x}, not {callee:#x}"));
    }
    Ok(())
}

unsafe extern "C-unwind" fn line(out: usize, mut node: usize) -> usize {
    // SAFETY: the drawer's own live node, which it hands over with this call.
    unsafe {
        server_row::turn_line(&mut node);
        std::mem::transmute::<usize, IntoAnyFn>(INTO_ANY.load(Ordering::Acquire))(out, node)
    }
}

unsafe extern "C-unwind" fn entry(out: usize, mut node: usize) -> usize {
    // SAFETY: as in `line`.
    unsafe {
        server_row::turn_entry(&mut node);
        std::mem::transmute::<usize, IntoAnyFn>(INTO_ANY.load(Ordering::Acquire))(out, node)
    }
}

unsafe extern "C-unwind" fn add<const N: usize>(mut parent: usize, mut child: usize) -> usize {
    let part = [Part::Backdrop, Part::Tile, Part::Servers, Part::List][N];
    // SAFETY: the drawer's own live handles, which it hands over with this call.
    unsafe {
        server_row::turn_part(part, &mut parent, &mut child);
        folder_column::hide_part(part, &mut child);
        std::mem::transmute::<usize, ChildNodeFn>(CHILD_NODE.load(Ordering::Acquire))(parent, child)
    }
}
