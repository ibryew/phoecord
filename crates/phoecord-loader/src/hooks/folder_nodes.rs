//! An open server folder where the client builds it of UI nodes (Canary 2.0.102272 and later).
//!
//! The folder drawer makes each part, styles it and then adds it to its parent with one call. Once
//! the drawer is done the parts are out of reach, so those four calls ([`FolderParts`]) go through
//! here: HorizontalServerList turns the folder ([`server_row::turn_part`]) and BetterFolders hides
//! what its column does not show ([`folder_column::hide_part`]) just before a part is added.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.

use crate::hooks::{folder_column, server_row};
use phoecord_sigs::locate::server_row::FolderParts;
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

static CHILD_NODE: AtomicUsize = AtomicUsize::new(0);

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
        let old = unsafe {
            crate::hooks::context_menu::redirect_call(site, detour as *const () as usize)
        }
        .map_err(|e| format!("{site:#x}: {e}"))?;
        if old != parts.child_node {
            return Err(format!("{site:#x} called {old:#x}, not child_node"));
        }
    }
    Ok(())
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
