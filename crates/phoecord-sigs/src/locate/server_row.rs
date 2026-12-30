//! What the server list in a row along the window's edge (HorizontalServerList) needs of the
//! server list and of the workspace around it, besides [`super::rail`]: where `Rail` keeps its
//! entries and its open folders, what sizes an open folder's servers, what gives the entries
//! their tooltips, and the workspace's calls that box the list and the user panel.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.

use std::collections::HashMap;

use crate::{
    Found, arm64,
    index::{
        Func, Index, Isa, Native, Op, Reg, Step, Value,
        flow::{self, Val},
    },
    locate::{
        channel::channel_sidebar,
        entry_hookable, framed_steps,
        header::is_child_node,
        image::reads_before_writing,
        rail::{folders as folder_drawer, item, through_thunk, until_written},
        selectable, stack_arg, stack_arity, stack_arity_to_return, views,
    },
    one,
};

/// `Placement::Right`, where the list has its entries' tooltips open.
const RIGHT: u64 = 3;
/// How far into the entry drawer it reads the entry's kind.
const KIND_REACH: usize = 64;
/// How many steps past loading a tile's index the entry drawer finds the tile.
const TILE_REACH: usize = 16;
/// The most entry kinds the drawer's jump table is read for.
const KINDS: u32 = 64;

/// Where `Rail` keeps its entries, its tiles and its open folders, which the
/// entry drawer and the folder drawer it calls read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Folders {
    /// The entries' pointer, their count 8 bytes on.
    pub entries: isize,
    pub entry_size: usize,
    /// The `u32` an entry opens with for a tile, a lone server or a folder.
    pub tile_kind: u32,
    /// Where a tile's entry keeps the tile's index.
    pub tile_index: isize,
    /// The tiles' pointer, their count 8 bytes on.
    pub tiles: isize,
    pub tile_size: usize,
    /// Where a tile keeps its folder's servers, a `Vec` whose capacity reads
    /// `usize::MAX` in a lone server's tile and whose count sits 16 bytes on.
    pub servers: isize,
    /// Where a tile keeps its folder's id.
    pub folder_id: isize,
    /// The `HashSet<u64>` of open folders' ids.
    pub open: isize,
    /// `fn(&HashSet<u64>, &u64) -> bool`, which the folder drawer asks.
    pub contains: usize,
}

/// `fn(out: &mut Stateful<Div>, div, name, .., placement: u8, ..) -> out`,
/// which gives an entry the tooltip with its name.
///
/// With `field`, `entry` is instead the `call rel32` of the tooltip's builder,
/// `fn(out, div, name, settings: &TooltipSettings) -> out`, where the drawer's helper
/// builds the settings itself (Canary 2.0.102278): `placement` is the argument pointing at
/// them and `field` where in them the placement is, a byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tooltip {
    pub entry: usize,
    /// Which argument `placement` is, past the return slot.
    pub placement: usize,
    #[serde(default)]
    pub field: Option<usize>,
}

/// What gives the server list's entries their tooltips.
///
/// A server's takes its name as a `&str`, which is two arguments, the others'
/// a `&SharedString`. The entry drawer calls each with `RIGHT`, as its other
/// callers do.
pub fn tooltips(ix: &Index<'_>) -> Found<Vec<Tooltip>> {
    let item = ix.func(item(ix)?)?;
    let mut helpers = item.calls();
    helpers.sort_unstable();
    helpers.dedup();
    let helpers: Vec<_> = helpers.iter().filter_map(|&at| ix.func(at).ok()).collect();
    let mut found = named_right(ix, &item)?;
    if found.is_empty() {
        // Canary 2.0.102213 gives a tile its tooltip in a helper of the drawer.
        for helper in helpers.iter().filter(|h| HELPER.contains(&h.size())) {
            found.extend(named_right(ix, helper)?);
        }
    }
    if found.is_empty() {
        // Canary 2.0.102278 has that helper build the tooltip's settings itself.
        for helper in &helpers {
            found.extend(settings_right(ix, helper));
        }
        if found.iter().any(|tip| tip.field != found[0].field) {
            return Err("the tooltips keep their placement in different fields".into());
        }
        // The placement of a server's own, with who is in voice there, is not found this way.
        return match found.len() {
            1..=MOST_TOOLTIPS => Ok(found),
            n => Err(format!(
                "{n} functions give the server list's entries tooltips"
            )),
        };
    }
    // A server has one of its own, with who is in voice there, given in the drawer of the tiles.
    let mut parts = Vec::new();
    for tooltip in &found {
        parts.extend(ix.func(tooltip.entry)?.calls());
    }
    for helper in &helpers {
        for placement in [3, 4] {
            for entry in placed_right(ix, helper, placement) {
                let alike = ix.func(entry).is_ok_and(|func| {
                    let mut calls = func.calls();
                    calls.sort_unstable();
                    calls.dedup();
                    calls.iter().filter(|&call| parts.contains(call)).count() >= ALIKE
                });
                if alike && at_the_right(ix, entry, placement)? {
                    entry_hookable(ix, entry)?;
                    found.push(Tooltip {
                        entry,
                        placement,
                        field: None,
                    });
                }
            }
        }
    }
    found.sort_unstable_by_key(|tooltip| tooltip.entry);
    found.dedup();
    if found.is_empty() || found.len() > MOST_TOOLTIPS {
        return Err(format!(
            "{} functions give the server list's entries tooltips",
            found.len()
        ));
    }
    Ok(found)
}

/// How many bytes a helper giving a tile its tooltip takes.
const HELPER: std::ops::Range<usize> = 0x80..0x200;
/// How many functions two that make a tooltip both call, at least: what makes it from its
/// settings, and what drops those.
const ALIKE: usize = 4;
/// The most functions that give the entries tooltips.
pub const MOST_TOOLTIPS: usize = 4;

/// The functions `func` gives an entry its tooltip with, whose every caller has it at the right.
fn named_right(ix: &Index<'_>, func: &Func<'_>) -> Found<Vec<Tooltip>> {
    let mut found = Vec::new();
    for placement in [3, 4] {
        for entry in placed_right(ix, func, placement) {
            if at_the_right(ix, entry, placement)? {
                entry_hookable(ix, entry)?;
                found.push(Tooltip {
                    entry,
                    placement,
                    field: None,
                });
            }
        }
    }
    Ok(found)
}

/// How many bytes of the settings the tooltip's builder takes.
const SETTINGS: isize = 0x140;
/// The most bytes a copy of the settings moves at once, as the helper copies them on.
const COPY_MOST: u64 = 0x200;

/// The calls of the tooltip's builder in `func` whose settings, in `func`'s frame, have the
/// placement `RIGHT`: `func` stores it into a byte of its frame and copies that on with
/// `memcpy(dst, src, len)` until a call takes a pointer into the last copy.
fn settings_right(ix: &Index<'_>, func: &Func<'_>) -> Vec<Tooltip> {
    if !matches!(ix.isa, Isa::X86_64 { .. }) {
        return Vec::new();
    }
    let arg = |regs: &flow::Regs, at: usize| {
        let reg = ix.isa.arg(at)?;
        match regs[usize::from(reg)] {
            Val::Stack(at) => Some(at),
            _ => None,
        }
    };
    // Where in the frame `RIGHT` was stored or copied to, the latest last.
    let mut right: Vec<isize> = Vec::new();
    let mut found = Vec::new();
    flow::walk(ix.isa, &framed_steps(func), |_, step, regs| match step.op {
        Op::Store {
            value,
            base,
            offset,
            size,
        } => {
            let Val::Stack(at) = regs[usize::from(base)] else {
                return;
            };
            let at = at + offset;
            right.retain(|&kept| !(at..at + isize::from(size)).contains(&kept));
            if size == 1 && flow::imm_of(value, regs) == Some(RIGHT) {
                right.push(at);
            }
        }
        _ if flow::calls(step) => {
            let len = ix
                .isa
                .arg(2)
                .map(|reg| regs[usize::from(reg)])
                .and_then(|len| match len {
                    Val::Imm(len) if len <= COPY_MOST => isize::try_from(len).ok(),
                    _ => None,
                });
            if let (Some(dst), Some(src), Some(len)) = (arg(regs, 0), arg(regs, 1), len) {
                right.retain(|&kept| !(dst..dst + len).contains(&kept));
                let copied: Vec<isize> = right
                    .iter()
                    .filter(|&&kept| (src..src + len).contains(&kept))
                    .map(|&kept| dst + kept - src)
                    .collect();
                right.extend(copied);
                return;
            }
            // The latest copy, in the argument nearest below it: the out slot is not one.
            let Some(&last) = right.last() else {
                return;
            };
            let settings = (1..=3)
                .filter_map(|at| Some((at, arg(regs, at)?)))
                .filter(|&(_, start)| start <= last && last < start + SETTINGS)
                .max_by_key(|&(_, start)| start);
            // A call the loader can point elsewhere: `call rel32`, or on Linux also
            // `call [rip + slot]`.
            let call = match (step.op, ix.image.read(step.at, 2)) {
                (Op::Call(target), Some([0xE8, _])) => ix.func(target).is_ok(),
                (_, Some([0xFF, 0x15])) => ix.isa == Isa::X86_64 { win64: false },
                _ => false,
            };
            if let Some((at, start)) = settings
                && call
            {
                found.push(Tooltip {
                    entry: step.at,
                    placement: at - 1,
                    field: usize::try_from(last - start).ok(),
                });
                right.clear();
            }
        }
        _ => {}
    });
    found
}

/// Whether every caller of `entry` has it put the tooltip at the right.
fn at_the_right(ix: &Index<'_>, entry: usize, placement: usize) -> Found<bool> {
    let callers = ix.func(entry)?.callers();
    Ok(callers
        .iter()
        .all(|caller| placed_right(ix, caller, placement).contains(&entry)))
}

/// What `func` calls with `RIGHT` as the argument `placement`, counted past
/// the return slot.
fn placed_right(ix: &Index<'_>, func: &Func<'_>, placement: usize) -> Vec<usize> {
    let register = ix.isa.slot_arg(placement);
    let mut stored = false;
    let mut found = Vec::new();
    flow::walk(ix.isa, &framed_steps(func), |_, step, regs| {
        match step.op {
            Op::Store {
                value,
                base,
                offset,
                size: 1,
            } if base == ix.isa.sp() && register.is_none() => {
                // A callee finds its stack arguments past its return address.
                if stack_arg(ix, offset + 8) == Some(placement + 1) {
                    stored = flow::imm_of(value, regs) == Some(RIGHT);
                }
            }
            Op::Call(target) => {
                if register.map_or(stored, |arg| regs[usize::from(arg)] == Val::Imm(RIGHT)) {
                    found.push(target);
                }
                stored = false;
            }
            _ => {}
        }
    });
    found.sort_unstable();
    found.dedup();
    found
}

/// [`Folders`], from the entry drawer and the folder drawer, the one function
/// loading [`FOLDER`], which only the entry drawer calls.
///
/// The folder drawer takes `Rail` and a copy of the tile, checks the tile for
/// a lone server, and asks `contains(&rail.open, &tile.folder_id)` through a
/// stack slot. The entry drawer bounds the index by the entries' count, reads
/// the entry's kind and copies the entry to its frame; the case drawing a tile
/// reloads the tile's index from that copy, multiplies it by the tile's size
/// and reads the tiles' pointer and count.
pub fn folders(ix: &Index<'_>) -> Found<Folders> {
    let item = item(ix)?;
    let folder = folder_drawer(ix)?;
    if folder == item {
        return Err(format!(
            "folders are drawn in the entry drawer {item:#x} itself"
        ));
    }
    let drawn = drawn_folder(ix, folder)?;
    let entries = entry_layout(ix, item)?;
    let tile_size = isize::try_from(entries.tile_size).map_err(|err| err.to_string())?;
    if drawn.extent > tile_size || drawn.folder_id + 8 > tile_size || drawn.servers + 24 > tile_size
    {
        return Err(format!(
            "the folder drawer reads tiles up to +{:#x}, past their {tile_size:#x} bytes",
            drawn.extent
        ));
    }
    Ok(Folders {
        entries: entries.entries,
        entry_size: entries.entry_size,
        tile_kind: entries.tile_kind,
        tile_index: entries.tile_index,
        tiles: entries.tiles,
        tile_size: entries.tile_size,
        servers: drawn.servers,
        folder_id: drawn.folder_id,
        open: drawn.open,
        contains: drawn.contains,
    })
}

/// The folder drawer's one call to its open transition.
///
/// `fn(out, id, open: bool, cx, ..) -> out` writes the two progress values
/// the folder is drawn at to `out` and `out + 4`, the state the drawer checks
/// they settled in to `out + 8`, and `open` to `out + 9`.
pub fn folder_transition(ix: &Index<'_>) -> Found<usize> {
    drawer_call(ix, "open transition", |target| {
        writes_transition(ix, target)
    })
}

/// The one function the folder drawer calls that `is` it.
fn drawer_call(ix: &Index<'_>, name: &str, is: impl Fn(usize) -> bool) -> Found<usize> {
    let mut targets = ix.func(folder_drawer(ix)?)?.calls();
    targets.sort_unstable();
    targets.dedup();
    targets.retain(|&target| is(target));
    one(&format!("the folder drawer's {name}"), &targets)
}

/// The closure that sizes an open folder's servers: `fn(out, div, &[&sliding, &height,
/// &progress]) -> out`, which gives `div` a height of `height * progress` while the folder slides
/// and leaves it alone once it is settled.
pub fn folder_area(ix: &Index<'_>) -> Found<usize> {
    drawer_call(ix, "server area", |target| {
        let Ok(found) = ix.func(target) else {
            return false;
        };
        if found.callers().len() != 1 {
            return false;
        }
        let steps = found.flat_steps();
        let Some(arg) = ix.isa.slot_arg(1) else {
            return false;
        };
        // A capture passed on its own would be lost in the detour, which passes three words on.
        captures_area(ix, &steps, arg)
            && stack_arity(ix, &found).is_none()
            && !(2..8)
                .filter_map(|i| ix.isa.slot_arg(i))
                .any(|reg| reads_before_writing(ix.isa, Some(ix.image), &steps, reg))
    })
}

/// The server list where its parts are UI nodes, each a pointer that goes in and comes back, and no
/// longer a `Div` written through a return slot (Canary 2.0.102272 on Windows and Linux).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailNodes {
    /// `RailView::render(self, window, cx) -> node`.
    pub render: usize,
    /// `into_any(out: &mut AnyElement, node) -> out`, which takes the render's node.
    pub into_any: usize,
    /// [`folder_area`] as `fn(node, &[&sliding, &height, &progress]) -> node`.
    pub area: usize,
}

/// [`RailNodes`]. The hooks of [`folder_area`] and of the render have the other signature and must
/// not be installed over these.
pub fn nodes(ix: &Index<'_>) -> Found<RailNodes> {
    let area = drawer_call(ix, "server area of a node", |target| {
        let Ok(found) = ix.func(target) else {
            return false;
        };
        let (Some(node), Some(arg)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
            return false;
        };
        let steps = found.flat_steps();
        let reads = |reg| reads_before_writing(ix.isa, Some(ix.image), &steps, reg);
        found.callers().len() == 1
            && captures_area(ix, &steps, arg)
            && stack_arity_to_return(ix, &found).is_none()
            && reads(node)
            && !(2..8).filter_map(|i| ix.isa.arg(i)).any(reads)
    })?;
    let (render, into_any) =
        views::view_node_render(ix, "discord_desktop_guild_rail::rail::view::RailView")?;
    entry_hookable(ix, render)?;
    entry_hookable(ix, area)?;
    Ok(RailNodes {
        render,
        into_any,
        area,
    })
}

/// The calls that put an open folder together where its parts are UI nodes: each a `call` of
/// `child_node(parent, child) -> parent`, in the order the folder drawer makes them.
///
/// The folder is a column with a backdrop, its tile and the list of its servers, and the list
/// holds the servers in a column of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FolderParts {
    pub child_node: usize,
    /// `child_node(folder, backdrop)`, in a closure of the drawer's.
    pub backdrop: usize,
    /// `child_node(folder, tile)`.
    pub tile: usize,
    /// `child_node(list, servers)`, after [`RailNodes::area`] sized the list.
    pub servers: usize,
    /// `child_node(folder, list)`.
    pub list: usize,
}

/// [`FolderParts`] around the folder drawer's call of `area` ([`RailNodes::area`]).
pub fn folder_parts(ix: &Index<'_>, area: usize) -> Found<FolderParts> {
    let drawer = ix.func(folder_drawer(ix)?)?;
    let all = drawer.calls_at();
    let sized = one(
        "the folder drawer's call of its server area",
        &all.iter()
            .filter(|(_, callee)| *callee == area)
            .map(|&(at, _)| at)
            .collect::<Vec<_>>(),
    )?;
    let after: Vec<_> = all
        .iter()
        .filter(|&&(at, callee)| at > sized && is_child_node(ix, callee))
        .collect();
    let &[&(servers, child_node), &(list, again)] = &after[..] else {
        return Err(format!(
            "the folder drawer adds {} nodes after its list is sized, not the servers and the list",
            after.len()
        ));
    };
    if again != child_node {
        return Err("two functions add an open folder's servers and their list".into());
    }
    // The calls before the tile's own put the tile together.
    let tile = all
        .iter()
        .filter(|&&(at, callee)| at < sized && callee == child_node)
        .map(|&(at, _)| at)
        .next_back()
        .ok_or("the folder drawer adds no tile")?;
    let mut backdrops = Vec::new();
    for &(at, callee) in all.iter().filter(|(at, _)| *at < tile) {
        let Ok(helper) = ix.func(callee) else {
            continue;
        };
        if helper.callers().len() != 1 {
            continue;
        }
        let adds: Vec<_> = helper
            .calls_at()
            .into_iter()
            .filter(|&(_, callee)| callee == child_node)
            .collect();
        if let [(site, _)] = adds[..] {
            backdrops.push((at, site));
        }
    }
    // The nearest before the tile: the folder's column is made right there.
    let backdrop = backdrops
        .last()
        .map(|&(_, site)| site)
        .ok_or("nothing adds a backdrop before the folder's tile")?;
    Ok(FolderParts {
        child_node,
        backdrop,
        tile,
        servers,
        list,
    })
}

/// The calls that make an element of a node in the entry drawer, for the two nodes a row has to
/// turn: each a `call` of `into_any(out, node) -> out`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EntryParts {
    pub into_any: usize,
    /// The line between the direct messages and the servers.
    pub line: usize,
    /// The box around every entry, as wide as the list.
    pub entry: usize,
}

/// [`EntryParts`] in the entry drawer. The line and the box are given their names right before
/// they become elements by `into_any` ([`RailNodes::into_any`]).
pub fn entry_parts(ix: &Index<'_>, into_any: usize) -> Found<EntryParts> {
    let drawer = ix.func(item(ix)?)?;
    let steps = drawer.steps();
    let into_any = through_thunk(ix, into_any);
    let made: Vec<_> = drawer
        .calls_at()
        .into_iter()
        .filter(|&(_, callee)| through_thunk(ix, callee) == into_any)
        .collect();
    let named = |name: &str| {
        let texts = ix.text(name.as_bytes());
        let sites: Vec<_> = steps
            .iter()
            .filter(|step| {
                matches!(step.op, Op::Addr { target, .. } | Op::Global { target, .. }
                    if texts.contains(&target))
            })
            .filter_map(|step| made.iter().find(|(at, _)| *at > step.at).copied())
            .collect();
        one(&format!("the entry drawer's `{name}`"), &sites)
    };
    let (line, callee) = named("separator")?;
    let (entry, again) = named("rail-entry")?;
    if line == entry || callee != again {
        return Err("the list's line and its entries are not made apart by one function".into());
    }
    Ok(EntryParts {
        into_any: callee,
        line,
        entry,
    })
}

/// The closure branches on `*args[0]`, then reads one float through each
/// of `args[1]` and `args[2]` on the sliding path.
fn captures_area(ix: &Index<'_>, steps: &[Step], arg: Reg) -> bool {
    let branch = until_written(steps, arg)
        .windows(3)
        .enumerate()
        .find_map(|(at, steps)| {
            let [first, test, branch] = steps else {
                return None;
            };
            let (reg, base, 0) = load(first)? else {
                return None;
            };
            let Op::Branch(skip) = branch.op else {
                return None;
            };
            let flag = matches!(test.op,
               Op::CmpMem { base, offset: 0, size: 1, value: 0 | 1 }
               | Op::Load { base, offset: 0, size: 1, .. } if base == reg
            );
            (base == arg && flag).then_some((at + 3, skip))
        });
    let Some((start, skip)) = branch else {
        return false;
    };
    let path = &steps[start..];
    let Some(end) = path.iter().position(|step| step.at == skip) else {
        return false;
    };
    let path = &path[..end];
    let pair = until_written(path, arg)
        .iter()
        .enumerate()
        .find_map(|(at, step)| {
            if let Op::LoadPair {
                regs,
                base,
                offset: 8,
                size: 8,
            } = step.op
                && base == arg
            {
                return Some((regs, at + 1));
            }
            let (a, first, 8) = load(step)? else {
                return None;
            };
            let (b, second, 16) = load(path.get(at + 1)?)? else {
                return None;
            };
            (first == arg && second == arg).then_some(([a, b], at + 2))
        });
    let Some(([height, progress], at)) = pair else {
        return false;
    };
    let reads = |reg: Reg| {
        path[at..]
            .iter()
            .take_while(|step| {
                step.writes & (1 << reg) == 0
                    && (!flow::calls(step) || ix.isa.caller_saved() & (1 << reg) == 0)
            })
            .any(|step| match step.op {
                _ if matches!(step.native, Native::X86(iced_x86::Mnemonic::Movss)) => {
                    selectable::accesses(ix, step)
                        .iter()
                        .any(|a| !a.write && a.offset == 0 && a.size == 4 && a.base == reg)
                }
                _ => floats(step).is_some_and(|a| {
                    a.load && a.regs.1.is_none() && a.offset == 0 && a.size == 4 && a.base == reg
                }),
            })
    };
    height != progress && reads(height) && reads(progress)
}

/// Whether `func` writes a transition's four fields through `out`.
fn writes_transition(ix: &Index<'_>, func: usize) -> bool {
    let Ok(steps) = ix.func(func).map(|func| func.flat_steps()) else {
        return false;
    };
    let held = holding(ix.isa, &steps, ix.isa.sret());
    let written = steps
        .iter()
        .zip(&held)
        .flat_map(|(step, &mask)| {
            writes(ix, step)
                .into_iter()
                .filter(move |&(base, ..)| mask & 1 << base != 0)
                .map(|(_, offset, size)| (offset, size))
        })
        .collect::<Vec<_>>();
    [(0, 4), (4, 4), (8, 1), (9, 1)]
        .iter()
        .all(|field| written.contains(field))
}

/// The floating-point registers an arm64 step loads or stores.
const fn floats(step: &Step) -> Option<arm64::FloatAccess> {
    match step.native {
        Native::Arm64(insn) => arm64::float_access(insn),
        _ => None,
    }
}

/// The memory a step writes, `(base, offset, size)`, an arm64 pair of floats as its two fields.
fn writes(ix: &Index<'_>, step: &Step) -> Vec<(Reg, isize, usize)> {
    if matches!(step.native, Native::X86(_)) {
        return selectable::accesses(ix, step)
            .into_iter()
            .filter(|access| access.write)
            .map(|access| (access.base, access.offset, access.size))
            .collect();
    }
    if let Some(floats) = floats(step).filter(|floats| !floats.load) {
        let mut fields = vec![(floats.base, floats.offset, floats.size)];
        if floats.regs.1.is_some() {
            let second = floats.offset + floats.size.cast_signed();
            fields.push((floats.base, second, floats.size));
        }
        return fields;
    }
    if matches!(step.op, Op::Store { .. } | Op::StorePair { .. }) {
        return memory(ix, step);
    }
    Vec::new()
}

/// What the folder drawer reads of its tile and `Rail`.
struct Drawn {
    servers: isize,
    folder_id: isize,
    open: isize,
    contains: usize,
    /// Where the reads through the tile end.
    extent: isize,
}

#[expect(
    clippy::too_many_lines,
    reason = "one pass follows the tile's loads, their frame slots and the open check together"
)]
fn drawn_folder(ix: &Index<'_>, folder: usize) -> Found<Drawn> {
    let isa = ix.isa;
    let (Some(rail), Some(tile), Some(set), Some(key)) =
        (isa.slot_arg(0), isa.slot_arg(2), isa.arg(0), isa.arg(1))
    else {
        return Err("no registers for the folder drawer's arguments".to_owned());
    };
    let steps = ix.func(folder)?.flat_steps();
    let rails = holding(isa, &steps, rail);
    let tiles = holding(isa, &steps, tile);
    // Registers loaded from the tile, by the field, and the frame slots they
    // were stored to, by base and offset as the frame's base stays put.
    let mut loaded = HashMap::<Reg, isize>::new();
    let mut slots = HashMap::<(Reg, isize), isize>::new();
    let (mut set_from, mut key_from) = (None, None);
    let (mut asked, mut niches, mut reads) = (Vec::new(), Vec::new(), Vec::new());
    for (at, step) in steps.iter().enumerate() {
        let through = |mask: &[u32], base: Reg| mask[at] & 1 << base != 0;
        for (base, offset, size) in memory(ix, step) {
            if through(&tiles, base) {
                reads.push((offset, size));
            }
        }
        // The lone-server branch precedes the open check. Drop glue after it
        // also tests the niche of a different optional vector on the tile.
        match step.op {
            Op::Cmp {
                reg,
                value: u64::MAX,
            } if asked.is_empty() => niches.extend(loaded.get(&reg)),
            Op::CmpMem {
                base,
                offset,
                size: 8,
                value: u64::MAX,
            } if asked.is_empty() && through(&tiles, base) => niches.push(offset),
            Op::Store {
                value: Value::Reg(value),
                base,
                offset,
                size: 8,
            } => {
                if let Some(&field) = loaded.get(&value) {
                    slots.insert((base, offset), field);
                }
            }
            Op::Call(target) => {
                if let (Some(open), Some(slot)) = (set_from, key_from)
                    && let Some(&id) = slots.get(&slot)
                {
                    asked.push((open, id, through_thunk(ix, target)));
                }
            }
            _ => {}
        }
        loaded.retain(|&reg, _| step.writes & 1 << reg == 0);
        if flow::calls(step) {
            loaded.retain(|&reg, _| isa.caller_saved() & 1 << reg == 0);
            (set_from, key_from) = (None, None);
        }
        if step.writes & 1 << set != 0 {
            set_from = None;
        }
        if step.writes & 1 << key != 0 {
            key_from = None;
        }
        match step.op {
            Op::Load {
                reg,
                base,
                offset,
                size: 8,
            } if through(&tiles, base) => {
                loaded.insert(reg, offset);
            }
            Op::Offset { reg, base, offset } if reg == set && through(&rails, base) => {
                set_from = Some(offset);
            }
            Op::Offset { reg, base, offset } if reg == key => key_from = Some((base, offset)),
            _ => {}
        }
    }
    asked.sort_unstable();
    asked.dedup();
    let (open, folder_id, contains) = one("the folder drawer's open folder check", &asked)?;
    niches.sort_unstable();
    niches.dedup();
    let servers = one("the folder drawer's lone server check", &niches)?;
    let read = |offset: isize| {
        reads
            .iter()
            .any(|&(at, size)| at <= offset && at.checked_add_unsigned(size) >= Some(offset + 8))
    };
    if !read(servers + 8) || !read(servers + 16) {
        return Err(format!(
            "the folder drawer never reads servers at tile+{:#x} and +{:#x}",
            servers + 8,
            servers + 16
        ));
    }
    let extent = reads
        .iter()
        .filter_map(|&(at, size)| at.checked_add_unsigned(size))
        .max()
        .unwrap_or(0);
    Ok(Drawn {
        servers,
        folder_id,
        open,
        contains,
        extent,
    })
}

/// What the entry drawer reads of `Rail`'s entries and tiles.
struct Layout {
    entries: isize,
    entry_size: usize,
    tile_kind: u32,
    tile_index: isize,
    tiles: isize,
    tile_size: usize,
}

/// The entry's kind as the drawer opens: the step loading it, the register
/// it went to and the one its load went through, and the entries' field.
struct Head {
    kind_at: usize,
    kind: Reg,
    base: Reg,
    entries: isize,
}

/// The entry's copy in the drawer's frame, each word at its own distance
/// from the kind's slot.
struct Copied {
    frame: Reg,
    kind_slot: isize,
    size: usize,
}

fn entry_layout(ix: &Index<'_>, item: usize) -> Found<Layout> {
    let rail = ix
        .isa
        .slot_arg(0)
        .ok_or("no register for the entry drawer's Rail")?;
    let steps = ix.func(item)?.flat_steps();
    let rails = holding(ix.isa, &steps, rail);
    let head = entry_head(ix, &steps, &rails)?;
    let copy = entry_copy(&steps, &head)?;
    let (tile_index, tiles, tile_size, load_at) = tile_case(ix, &steps, &rails, &head, &copy)?;
    let tile_size = usize::try_from(tile_size).map_err(|err| err.to_string())?;
    let tile_kind = tile_kind(ix, &steps, head.kind_at, head.kind, load_at)?;
    Ok(Layout {
        entries: head.entries,
        entry_size: copy.size,
        tile_kind,
        tile_index,
        tiles,
        tile_size,
    })
}

/// `kind = [entries + index * size]`, checked against `u32::MAX`, the `None`
/// of an `Option` the entry's kind makes room for, after the index is checked
/// against the entries' count.
fn entry_head(ix: &Index<'_>, steps: &[Step], rails: &[u32]) -> Found<Head> {
    let through = |at: usize, base: Reg| rails[at] & 1 << base != 0;
    let kind_at = (0..steps.len().min(KIND_REACH))
        .find(|&at| {
            let (Op::Load {
                reg,
                offset: 0,
                size: 4,
                ..
            }
            | Op::LoadIndexed {
                reg,
                offset: 0,
                size: 4,
                ..
            }) = steps[at].op
            else {
                return false;
            };
            matches!(steps.get(at + 1).map(|step| step.op),
            Some(Op::Cmp { reg: cmp, value }) if cmp == reg
               && (value == u64::MAX || value == u64::from(u32::MAX)))
        })
        .ok_or("the entry drawer never checks an entry's kind")?;
    let (Op::Load {
        reg: kind, base, ..
    }
    | Op::LoadIndexed {
        reg: kind, base, ..
    }) = steps[kind_at].op
    else {
        return Err("the entry's kind is no load".to_owned());
    };
    let (pointer, reach) = element_of(&steps[..kind_at], base).unwrap_or((base, kind_at));
    let entries = steps[..reach]
        .iter()
        .enumerate()
        .rev()
        .find_map(|(at, step)| match step.op {
            Op::Load {
                reg,
                base: from,
                offset,
                size: 8,
            } if reg == pointer && through(at, from) => Some(offset),
            _ => None,
        })
        .ok_or("the entries' pointer is never loaded from Rail")?;
    let bounded = steps[..kind_at].iter().enumerate().any(|(at, step)| {
        memory(ix, step)
            .iter()
            .any(|&(from, offset, _)| offset == entries + 8 && through(at, from))
    });
    if !bounded {
        return Err(format!(
            "the entry index is never checked against Rail+{:#x}",
            entries + 8
        ));
    }
    Ok(Head {
        kind_at,
        kind,
        base,
        entries,
    })
}

/// The array `base` points into where arm64 took an element's address first, `add base, array,
/// index, lsl #n`, and that step: the register the array's pointer is in before it.
fn element_of(steps: &[Step], base: Reg) -> Option<(Reg, usize)> {
    let at = steps
        .iter()
        .rposition(|step| step.writes & 1 << base != 0)?;
    let Native::Arm64(insn) = steps[at].native else {
        return None;
    };
    let (_, array, ..) = arm64::add_shifted(insn)?;
    Some((array, at))
}

fn entry_copy(steps: &[Step], head: &Head) -> Found<Copied> {
    let copy_end = steps[head.kind_at..]
        .iter()
        .position(flow::calls)
        .map_or(steps.len(), |end| head.kind_at + end);
    // The frame's base stays put through the body, unlike what a walk past
    // an early return tells of it.
    let (frame, kind_slot) = steps[head.kind_at..copy_end]
        .iter()
        .find_map(|step| match step.op {
            Op::Store {
                value: Value::Reg(reg),
                base,
                offset,
                size: 4,
            } if reg == head.kind => Some((base, offset)),
            _ => None,
        })
        .ok_or("the entry's kind is never kept in the frame")?;
    let mut size = 4;
    for at in head.kind_at + 2..copy_end {
        let Op::Load {
            reg,
            base: from,
            offset,
            size: read,
        } = steps[at].op
        else {
            continue;
        };
        if from != head.base || offset <= 0 {
            continue;
        }
        let kept = steps[at + 1..copy_end].iter().any(|step| {
            step.op
                == Op::Store {
                    value: Value::Reg(reg),
                    base: frame,
                    offset: kind_slot + offset,
                    size: read,
                }
        });
        if !kept {
            return Err(format!(
                "the entry's word +{offset:#x} is not copied beside its kind at {:#x}",
                steps[at].at
            ));
        }
        size = size.max(offset + isize::from(read));
    }
    let size = usize::try_from(size)
        .ok()
        .filter(|size| size.is_power_of_two() && *size >= 8)
        .ok_or_else(|| format!("the entries' copy spans {size:#x} bytes"))?;
    Ok(Copied {
        frame,
        kind_slot,
        size,
    })
}

/// The case drawing a tile: the tile's index reloaded from the copy,
/// multiplied by the tiles' size, and the tiles' pointer and count read from
/// `Rail`. Returns the index's place in the entry, the tiles' field, their
/// size and the reload's step.
fn tile_case(
    ix: &Index<'_>,
    steps: &[Step],
    rails: &[u32],
    head: &Head,
    copy: &Copied,
) -> Found<(isize, isize, u64, usize)> {
    let through = |at: usize, base: Reg| rails[at] & 1 << base != 0;
    let end_of_copy = copy.kind_slot + copy.size.cast_signed();
    let mut cases = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let Op::Load {
            base: from,
            offset: slot,
            size: 8,
            reg: index,
        } = step.op
        else {
            continue;
        };
        if from != copy.frame || slot <= copy.kind_slot || slot + 8 > end_of_copy {
            continue;
        }
        let end = steps[at + 1..]
            .iter()
            .take(TILE_REACH)
            .position(flow::calls)
            .map_or_else(
                || (at + 1 + TILE_REACH).min(steps.len()),
                |end| at + 1 + end,
            );
        let stride = if ix.isa == Isa::Aarch64 {
            multiplied(&steps[at + 1..end], index)
        } else {
            steps[at + 1..end]
                .iter()
                .find_map(|step| match step.op {
                    Op::Imm { value, .. } if value >= 16 && value % 8 == 0 => Some(value),
                    _ => imul_imm(ix, step),
                })
                .or_else(|| scaled_index(ix, index, &steps[at + 1..end]))
        };
        let fields = (at + 1..end)
            .flat_map(|read| {
                memory(ix, &steps[read])
                    .into_iter()
                    .filter(move |&(from, _, size)| size == 8 && through(read, from))
                    .map(|(_, offset, _)| offset)
            })
            .collect::<Vec<isize>>();
        let mut pairs = fields
            .iter()
            .copied()
            .filter(|&offset| offset != head.entries && fields.contains(&(offset + 8)))
            .collect::<Vec<isize>>();
        pairs.sort_unstable();
        pairs.dedup();
        if let (Some(stride), &[tiles]) = (stride, &pairs[..]) {
            cases.push((slot - copy.kind_slot, tiles, stride, at));
        }
    }
    cases.sort_unstable();
    cases.dedup_by_key(|case| (case.0, case.1, case.2));
    one("the entry drawer's tile case", &cases)
}

/// What arm64 multiplies `index` by for a tile's address, `mov w, #size; madd x, index, w, tiles`.
fn multiplied(steps: &[Step], index: Reg) -> Option<u64> {
    let mut sizes = HashMap::<Reg, u64>::new();
    for step in steps {
        if let Native::Arm64(insn) = step.native
            && let Some((_, a, b, _)) = arm64::madd(insn)
        {
            let by = if a == index { b } else { a };
            if (a == index || b == index)
                && let Some(&size) = sizes.get(&by)
            {
                return (size >= 16 && size.is_multiple_of(8)).then_some(size);
            }
        }
        if step.writes & 1 << index != 0 {
            return None;
        }
        sizes.retain(|&reg, _| step.writes & 1 << reg == 0);
        if let Op::Imm { reg, value } = step.op {
            sizes.insert(reg, value);
        }
    }
    None
}

/// The entry kind whose jump table case runs into the tile's index load at
/// `steps[load_at]`. The tables hold `i32`s from the table's own address, on
/// arm64 counts of instructions from the address the branch adds them to.
fn tile_kind(
    ix: &Index<'_>,
    steps: &[Step],
    kind_at: usize,
    kind: Reg,
    load_at: usize,
) -> Found<u32> {
    // The jump table can follow calls that clone the drawer's context.
    // It must precede the tile-index reload in the selected case.
    let mut table = None;
    let mut holds = 1_u32 << kind;
    flow::walk(ix.isa, &steps[..load_at], |at, step, regs| {
        if at <= kind_at || table.is_some() {
            return;
        }
        if let Op::LoadIndexed {
            base,
            index,
            scale,
            size,
            offset: 0,
            ..
        } = step.op
            && holds & 1 << index != 0
            && scale == size
            && let Val::Addr(start) = regs[usize::from(base)]
        {
            table = Some((at, start, size));
        }
        let copied = match step.op {
            Op::Move { dst, src } if holds & 1 << src != 0 => Some(dst),
            _ => None,
        };
        holds &= !step.writes;
        holds |= copied.map_or(0, |dst| 1 << dst);
    });
    let (at, start, size) = table.ok_or("the entry's kind picks no jump table")?;
    let target: Box<dyn Fn(u32) -> Option<usize>> = match (ix.isa, size) {
        (Isa::Aarch64, 1 | 2) => {
            let from = branch_base(ix, &steps[..load_at], at)
                .ok_or_else(|| format!("the jump table at {start:#x} is added to no address"))?;
            Box::new(move |kind| {
                let size = usize::from(size);
                let entry = ix.image.read(start + size * kind as usize, size)?;
                let count = entry
                    .iter()
                    .rev()
                    .fold(0, |count, &byte| count << 8 | usize::from(byte));
                Some(from + 4 * count)
            })
        }
        (Isa::X86_64 { .. }, 4) => Box::new(move |kind| {
            let entry = ix.image.read(start + 4 * kind as usize, 4)?;
            let entry = i32::from_le_bytes(entry.try_into().ok()?);
            start.checked_add_signed(entry as isize)
        }),
        _ => {
            return Err(format!(
                "the jump table at {:#x} reads {size} bytes",
                steps[at].at
            ));
        }
    };
    // The case's block, from the last jump before the load.
    let open = steps[..load_at]
        .iter()
        .rposition(|step| {
            matches!(step.op, Op::Jump(_) | Op::Branch(_) | Op::Ret) || flow::jumps_away(step)
        })
        .map_or(load_at, |end| end + 1);
    let block = steps[open].at..=steps[load_at].at;
    let kinds = (0..KINDS)
        .filter(|&kind| target(kind).is_some_and(|target| block.contains(&target)))
        .collect::<Vec<u32>>();
    one("the tile's entry kind", &kinds)
}

/// The address arm64 adds the jump table entry loaded at `steps[at]` to, in instructions, before
/// it branches there: `adr x9, from; ldrh w10, [table, kind, lsl #1]; add x9, x9, x10, lsl #2;
/// br x9`.
fn branch_base(ix: &Index<'_>, steps: &[Step], at: usize) -> Option<usize> {
    let Op::LoadIndexed { reg: entry, .. } = steps[at].op else {
        return None;
    };
    let add = at
        + 1
        + steps[at + 1..]
            .iter()
            .take(BRANCH_REACH)
            .position(|step| step.writes & 1 << entry != 0 || added(step, entry).is_some())?;
    let (to, base) = added(&steps[add], entry)?;
    let branch = steps.get(add + 1)?;
    if !matches!(branch.native, Native::Arm64(arm64::Insn::Br { rn }) if rn == to) {
        return None;
    }
    let mut from = None;
    flow::walk(ix.isa, &steps[..=add], |index, _, regs| {
        if index == add
            && let Val::Addr(at) = regs[usize::from(base)]
        {
            from = Some(at);
        }
    });
    from
}

/// How many steps past loading a jump table's entry arm64 adds it to an address.
const BRANCH_REACH: usize = 4;

/// `(rd, rn)` of `add rd, rn, entry, lsl #2`.
const fn added(step: &Step, entry: Reg) -> Option<(Reg, Reg)> {
    match step.native {
        Native::Arm64(insn) => match arm64::add_shifted(insn) {
            Some((rd, rn, rm, 2)) if rm == entry => Some((rd, rn)),
            _ => None,
        },
        _ => None,
    }
}

/// What carries a value through [`holding`]: the registers holding a copy,
/// and the frame slots it was spilled to, by base and offset since the
/// frame's base stays put.
#[derive(Clone)]
struct Held {
    copies: u32,
    spills: Vec<(Reg, isize)>,
}

impl Held {
    fn meet(&mut self, other: &Self) {
        self.copies &= other.copies;
        self.spills.retain(|spill| other.spills.contains(spill));
    }
}

/// Each step's registers holding what `entry` held on entry, as
/// [`flow::follow`] tells, but along forward branches: a branch target starts
/// from what every branch to it agrees on, and a block only a jump table
/// reaches starts from the table's own. A spill through the stack pointer
/// outlives the `push`es and `pop`s x86 bodies pair to load small constants.
pub(super) fn holding(isa: Isa, steps: &[Step], entry: Reg) -> Vec<u32> {
    let sp = isa.sp();
    let mut held = Held {
        copies: 1 << entry,
        spills: Vec::new(),
    };
    let mut incoming = HashMap::<usize, Held>::new();
    let mut dispatch = None::<Held>;
    let mut ended = false;
    let mut masks = Vec::with_capacity(steps.len());
    for (at, step) in steps.iter().enumerate() {
        match (incoming.remove(&step.at), ended) {
            (Some(joined), true) => held = joined,
            (Some(joined), false) => held.meet(&joined),
            (None, true) => {
                if let Some(table) = &dispatch {
                    held = table.clone();
                }
            }
            (None, false) => {}
        }
        ended = false;
        masks.push(held.copies);
        let holds = |reg: Reg| held.copies & 1 << reg != 0;
        let (spill, alias) = match step.op {
            Op::Store {
                value: Value::Reg(value),
                base,
                offset,
                size: 8,
            } if holds(value) => (Some((base, offset)), None),
            Op::StorePair {
                values: [first, second],
                base,
                offset,
                size: 8,
            } if holds(first) || holds(second) => (
                Some((base, if holds(first) { offset } else { offset + 8 })),
                None,
            ),
            Op::Move { dst, src } if holds(src) => (None, Some(dst)),
            Op::Load {
                reg,
                base,
                offset,
                size: 8,
            } if held.spills.contains(&(base, offset)) => (None, Some(reg)),
            _ => (None, None),
        };
        held.copies &= !step.writes;
        if flow::calls(step) && !flow::probes_stack(isa, steps, at) {
            held.copies &= !isa.caller_saved();
        }
        held.spills
            .retain(|&(base, _)| base == sp || step.writes & 1 << base == 0);
        held.spills.extend(spill);
        if let Some(dst) = alias {
            held.copies |= 1 << dst;
        }
        let mut record = |target: usize| {
            incoming
                .entry(target)
                .and_modify(|joined| joined.meet(&held))
                .or_insert_with(|| held.clone());
        };
        match step.op {
            Op::Branch(target) => record(target),
            Op::Jump(target) => {
                record(target);
                ended = true;
            }
            Op::Ret => ended = true,
            _ if flow::jumps_away(step) => {
                dispatch = Some(held.clone());
                ended = true;
            }
            _ => {}
        }
    }
    masks
}

/// `(reg, base, offset)` of an 8-byte load.
const fn load(step: &Step) -> Option<(Reg, Reg, isize)> {
    match step.op {
        Op::Load {
            reg,
            base,
            offset,
            size: 8,
        } => Some((reg, base, offset)),
        _ => None,
    }
}

/// The instruction at an x86 step.
pub(super) fn decode(ix: &Index<'_>, step: &Step) -> Option<iced_x86::Instruction> {
    let code = ix.image.read(step.at, usize::from(step.len))?;
    let insn = iced_x86::Decoder::with_ip(64, code, step.at as u64, iced_x86::DecoderOptions::NONE)
        .decode();
    (!insn.is_invalid()).then_some(insn)
}

/// The memory a step reads or writes, `(base, offset, size)`: every operand
/// on x86, where arithmetic takes memory too, else the [`Op`]'s.
fn memory(ix: &Index<'_>, step: &Step) -> Vec<(Reg, isize, usize)> {
    if matches!(step.native, Native::X86(_)) {
        return selectable::accesses(ix, step)
            .into_iter()
            .map(|access| (access.base, access.offset, access.size))
            .collect();
    }
    match step.op {
        Op::Load {
            base, offset, size, ..
        }
        | Op::Store {
            base, offset, size, ..
        }
        | Op::CmpMem {
            base, offset, size, ..
        }
        | Op::TestMem {
            base, offset, size, ..
        } => vec![(base, offset, usize::from(size))],
        Op::LoadPair {
            base, offset, size, ..
        }
        | Op::StorePair {
            base, offset, size, ..
        } => {
            vec![
                (base, offset, usize::from(size)),
                (base, offset + isize::from(size), usize::from(size)),
            ]
        }
        _ => Vec::new(),
    }
}

/// LLVM also multiplies by an odd stride in words with a LEA and a shift.
fn scaled_index(ix: &Index<'_>, index: Reg, steps: &[Step]) -> Option<u64> {
    use iced_x86::Mnemonic;
    let [lea, shift, ..] = steps else { return None };
    if !matches!(lea.native, Native::X86(Mnemonic::Lea))
        || !matches!(shift.native, Native::X86(Mnemonic::Shl))
    {
        return None;
    }
    let lea = decode(ix, lea)?;
    let shift = decode(ix, shift)?;
    let base = lea.memory_base();
    if !base.is_gpr64()
        || base.number() != usize::from(index)
        || lea.memory_index() != base
        || lea.memory_displacement64() != 0
        || shift.op0_register() != lea.op0_register()
        || !lea.op0_register().is_gpr64()
    {
        return None;
    }
    let shift = u32::try_from(shift.try_immediate(1).ok()?).ok()?;
    let stride = u64::from(1 + lea.memory_index_scale()).checked_shl(shift)?;
    (stride >= 16 && stride.is_multiple_of(8)).then_some(stride)
}

/// The immediate an x86 `imul r, r/m, imm` multiplies by.
fn imul_imm(ix: &Index<'_>, step: &Step) -> Option<u64> {
    if !matches!(step.native, Native::X86(iced_x86::Mnemonic::Imul)) {
        return None;
    }
    decode(ix, step)?.try_immediate(2).ok()
}

/// The rail's width around the list: who asks for it, and which of them only reckon where the
/// things beside the list lie. Answered with 0 there, the channel column, the user panel, the
/// resize handle and every view that starts at the sidebar's right edge take the list's room.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailWidth {
    /// `f32 rail()`, the list's width at 100% zoom, by Discord's density.
    pub func: usize,
    /// Where the calls return that reckon with the list's width beside it.
    pub beside: Vec<usize>,
    /// Where the call returns whose answer the box of the list is made as wide as.
    pub boxes: usize,
    /// `fn(out: &mut AnyElement, view: &AnyView, style: &mut StyleRefinement, cached: bool) ->
    /// out`, which boxes a view in `style`: the list's right after that call.
    pub boxed: usize,
}

/// [`RailWidth`].
///
/// The function that boxes the workspace's columns (`Workspace::render`; a function of its own
/// since Canary 2.0.102213) asks `rail()` once for the list's box and once for the user panel's.
/// The calls beside the list are the other one there and those of every function that also asks
/// for the sidebar's width, as saved or as published to other views, or for a column's made of
/// it, of the one that places the resize handle, and the one that moves the user panel out over the
/// list by taking the width with a minus.
pub fn rail_width(ix: &Index<'_>) -> Found<RailWidth> {
    let sidebar = channel_sidebar(ix)?;
    let rail = ix.func(sidebar.rail)?;
    let callers = rail.flat_callers();
    // The published width's reader, by the columns made of it: `read() - rail() - 1`.
    let columns = callers
        .iter()
        .filter(|func| func.size() <= SMALL && func.start != sidebar.column)
        .filter_map(|func| match func.calls()[..] {
            [read, last] if last == rail.start && ![sidebar.width, last].contains(&read) => {
                Some((func.start, read))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut readers = columns.iter().map(|&(_, read)| read).collect::<Vec<_>>();
    readers.sort_unstable();
    readers.dedup();
    let read = one("published sidebar width reader", &readers)?;
    let mut widths = vec![sidebar.width, sidebar.column, read];
    widths.extend(columns.iter().map(|&(column, _)| column));

    let boxes = callers
        .iter()
        .filter_map(|func| boxing(ix, func, rail.start).map(|found| (func.start, found)))
        .collect::<Vec<_>>();
    let (boxing, (boxed, first)) = one("the function that boxes the server list", &boxes)?;

    let mut beside = Vec::new();
    let mut handles = 0;
    let mut moves = 0;
    for func in callers.iter() {
        let calls = func.calls_at();
        let handle = places_handle(ix, func, rail.start, sidebar.publish)?;
        handles += usize::from(handle);
        if func.start == boxing || handle || calls.iter().any(|(_, callee)| widths.contains(callee))
        {
            beside.extend(
                calls
                    .iter()
                    .filter(|&&(site, callee)| callee == rail.start && site != first)
                    .map(|&(site, _)| returns(ix, site))
                    .collect::<Found<Vec<_>>>()?,
            );
        } else {
            let steps = func.steps();
            for (site, _) in calls.iter().filter(|(_, callee)| *callee == rail.start) {
                if negated(ix, &steps, *site) {
                    beside.push(returns(ix, *site)?);
                    moves += 1;
                }
            }
        }
    }
    if moves != 1 {
        return Err(format!("{moves} calls move the user panel over the list"));
    }
    if handles != 1 {
        return Err(format!(
            "{handles} functions place the sidebar's resize handle"
        ));
    }
    beside.sort_unstable();
    beside.dedup();
    Ok(RailWidth {
        func: rail.start,
        beside,
        boxes: returns(ix, first)?,
        boxed,
    })
}

/// The most bytes a column made of the sidebar's width takes.
const SMALL: usize = 0x60;
/// The workspace's id for the channel sidebar's resize handle.
const SIDEBAR_HANDLE_ID: &[u8] = b"channel-sidebar-resize";

/// Where the call at `site` returns.
fn returns(ix: &Index<'_>, site: usize) -> Found<usize> {
    // Linux Canary 2.0.102216 calls `rail()` through its address table: `call [rip + rel32]`.
    let x86 = ix.isa != Isa::Aarch64;
    if x86 && ix.image.read(site, 1) == Some(&[0xE8]) {
        Ok(site + 5)
    } else if x86 && ix.image.read(site, 2) == Some(&[0xFF, 0x15]) {
        Ok(site + 6)
    } else if ix.isa == Isa::Aarch64
        && let Some(word) = ix.image.read_u32(site)
        && matches!(arm64::decode(word, site), arm64::Insn::Bl { .. })
    {
        Ok(site + 4)
    } else {
        Err(format!("the call at {site:#x} is no direct call"))
    }
}

/// How far past the call for a width its sign is turned.
const SIGN_REACH: usize = 16;

/// Whether the `f32` the call at `site` gives is turned to its negative: a sign bit is flipped
/// before the second call that follows (the first asks for the window's zoom).
fn negated(ix: &Index<'_>, steps: &[Step], site: usize) -> bool {
    use iced_x86::Mnemonic::{Pxor, Xorpd, Xorps};
    let Some(at) = steps.iter().position(|step| step.at == site) else {
        return false;
    };
    let after = steps[at + 1..].iter().take(SIGN_REACH);
    let mut calls = 0;
    for step in after {
        match step.native {
            Native::X86(Xorps | Xorpd | Pxor) => {
                let mask = decode(ix, step)
                    .filter(|insn| insn.is_ip_rel_memory_operand())
                    .and_then(|insn| ix.image.read(insn.ip_rel_memory_address() as usize, 4));
                if mask == Some(&0x8000_0000_u32.to_le_bytes()) {
                    return true;
                }
            }
            // arm64 turns the sign as it multiplies with the zoom, `fnmul sd, sn, sm`, or alone,
            // `fneg sd, sn`.
            Native::Arm64(arm64::Insn::Other(word))
                if word & 0xFFE0_FC00 == 0x1E20_8800 || word & 0xFFFF_FC00 == 0x1E21_4000 =>
            {
                return true;
            }
            _ if flow::calls(step) => {
                calls += 1;
                if calls == 2 {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `func` only takes `rail()` off its argument, for the function that names the resize
/// handle and nothing else.
fn places_handle(ix: &Index<'_>, func: &Func<'_>, rail: usize, publish: usize) -> Found<bool> {
    if func.size() > SMALL || func.start == publish || func.calls()[..] != [rail] {
        return Ok(false);
    }
    let named = ix
        .text(SIDEBAR_HANDLE_ID)
        .into_iter()
        .flat_map(|at| ix.loads_of(at..at + 1))
        .filter_map(|(site, _)| ix.function(site).map(|func| func.start))
        .collect::<Vec<_>>();
    let callers = func.callers();
    Ok(!callers.is_empty() && callers.iter().all(|caller| named.contains(&caller.start)))
}

/// The box helper `func` calls after each of its first two calls to `rail()` and once more, and
/// the first of those two: the list's box, then the channel column's, then the user panel's.
///
/// The helper opens by testing its `cached` flag. A setter called after each `rail()` matches
/// every one of them instead.
fn boxing(ix: &Index<'_>, func: &Func<'_>, rail: usize) -> Option<(usize, usize)> {
    let mut rails = Vec::new();
    let mut seen = HashMap::<usize, (usize, usize)>::new();
    let mut after = HashMap::<usize, Vec<usize>>::new();
    for (site, callee) in func.calls_at() {
        if callee == rail {
            rails.push(site);
            continue;
        }
        let (calls, last) = seen.entry(callee).or_default();
        *calls += 1;
        if rails.len() > *last {
            after.entry(callee).or_default().push(site);
        }
        *last = rails.len();
    }
    let found = after
        .into_iter()
        .filter(|(callee, sites)| sites.len() == 2 && seen[callee].0 > 2 && tests_flag(ix, *callee))
        .map(|(callee, sites)| (callee, sites[0]))
        .collect::<Vec<_>>();
    let [(boxed, site)] = found[..] else {
        return None;
    };
    // The first box comes after the first `rail()` alone.
    let first = *rails.first()?;
    (first < site && rails.get(1).is_none_or(|&second| site < second)).then_some((boxed, first))
}

/// Whether `func` branches on its third argument past the return slot before
/// calling anything.
fn tests_flag(ix: &Index<'_>, func: usize) -> bool {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};
    let (Ok(func), Some(flag)) = (ix.func(func), ix.isa.slot_arg(2)) else {
        return false;
    };
    let head = func.head(16);
    let Some(branch) = head
        .iter()
        .position(|step| matches!(step.op, Op::Branch(_)))
    else {
        return false;
    };
    if head[..branch].iter().any(flow::calls) {
        return false;
    }
    // arm64 tests and branches in one: `tbz w2, #0` or `cbz w2`.
    if let Native::Arm64(insn) = head[branch].native {
        return head[..branch]
            .iter()
            .all(|step| step.writes & 1 << flag == 0)
            && matches!(insn, arm64::Insn::Tbz { rt, bit: 0, .. } | arm64::Insn::Cbz { rt, .. }
                if rt == flag);
    }
    let Some(test) = branch.checked_sub(1).map(|at| &head[at]) else {
        return false;
    };
    if !matches!(test.native, Native::X86(Mnemonic::Test | Mnemonic::Cmp)) {
        return false;
    }
    let Some(code) = ix.image.read(test.at, usize::from(test.len)) else {
        return false;
    };
    let insn = Decoder::with_ip(64, code, test.at as u64, DecoderOptions::NONE).decode();
    let full = insn.op0_register().full_register();
    full.is_gpr64() && Reg::try_from(full.number()).ok() == Some(flag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Format;
    use crate::index::{
        op,
        test_image::{BASE, image},
    };

    fn check<T>(code: Vec<u8>, read: impl FnOnce(&Index<'_>, &[Step]) -> T) -> T {
        let isa = Isa::X86_64 { win64: true };
        let end = BASE + code.len();
        let image = image(Format::Pe, code);
        read(
            &Index::new(&image, isa),
            &op::decode(&image, isa, BASE, end),
        )
    }

    /// Canary 2.0.102278's helper, cut short: the side stored into the settings, copied on, and
    /// the builder called with a pointer to the copy (Linux, `call rel32`).
    fn settings_helper(side: u8) -> Vec<Tooltip> {
        use crate::index::test_image::{call, x86_functions};
        const COPY: usize = 0x200;
        const BUILDER: usize = 0x300;
        let mut code = vec![0x48, 0x81, 0xEC, 0x00, 0x04, 0x00, 0x00]; // sub rsp, 0x400
        code.extend([0xC6, 0x84, 0x24, 0x92, 0x01, 0x00, 0x00, side]); // mov byte [rsp+0x192], side
        code.extend([0x48, 0x8D, 0xBC, 0x24, 0x00, 0x02, 0x00, 0x00]); // lea rdi, [rsp+0x200]
        code.extend([0x48, 0x8D, 0xB4, 0x24, 0xE8, 0x00, 0x00, 0x00]); // lea rsi, [rsp+0xe8]
        code.extend([0xBA, 0xB0, 0x00, 0x00, 0x00]); // mov edx, 0xb0
        let at = BASE + code.len();
        code.extend(call(at, BASE + COPY));
        code.extend([0x48, 0x8D, 0xBC, 0x24, 0xE8, 0x00, 0x00, 0x00]); // lea rdi, [rsp+0xe8]
        code.extend([0x48, 0x8D, 0x74, 0x24, 0x10]); // lea rsi, [rsp+0x10]
        code.extend([0x48, 0x8D, 0x54, 0x24, 0x20]); // lea rdx, [rsp+0x20]
        code.extend([0x48, 0x8D, 0x8C, 0x24, 0x00, 0x02, 0x00, 0x00]); // lea rcx, [rsp+0x200]
        let site = BASE + code.len();
        code.extend(call(site, BASE + BUILDER));
        code.extend([0x48, 0x81, 0xC4, 0x00, 0x04, 0x00, 0x00, 0xC3]); // add rsp, 0x400; ret
        let found = x86_functions(
            &[(0, code), (COPY, vec![0xC3]), (BUILDER, vec![0xC3])],
            &[],
            |ix| settings_right(ix, &ix.func(BASE).unwrap()),
        );
        for tip in &found {
            assert_eq!(tip.entry, site);
        }
        found
    }

    #[test]
    fn the_side_is_followed_into_the_settings_the_builder_takes() {
        assert_eq!(
            settings_helper(3),
            [Tooltip {
                entry: settings_helper(3)[0].entry,
                placement: 2,
                field: Some(0xAA),
            }]
        );
        // Another side: not the list's.
        assert!(settings_helper(1).is_empty());
    }

    #[test]
    fn tile_stride_requires_the_index_on_both_sides_of_the_lea() {
        let stride = |sib| {
            // lea rcx, [rax + 8*rax]; shl rcx, 3
            let code = vec![0x48, 0x8D, 0x0C, sib, 0x48, 0xC1, 0xE1, 3];
            check(code, |ix, steps| scaled_index(ix, 0, steps))
        };
        assert_eq!(stride(0xC0), Some(72));
        assert_eq!(stride(0xC1), None);
    }

    #[test]
    fn a_call_returns_after_its_own_length() {
        let after = |code: &[u8]| check(code.to_vec(), |ix, _| returns(ix, BASE));
        // call rel32; call [rip + rel32]
        assert_eq!(after(&[0xE8, 0, 0, 0, 0]), Ok(BASE + 5));
        assert_eq!(after(&[0xFF, 0x15, 0, 0, 0, 0]), Ok(BASE + 6));
        // call rax; jmp [rip + rel32]
        assert!(after(&[0xFF, 0xD0]).is_err());
        assert!(after(&[0xFF, 0x25, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn a_width_taken_with_a_minus_is_known_by_the_sign_mask() {
        let turned = |mask: u32, calls: usize| {
            let mut code = vec![0xE8, 0, 0, 0, 0, 0x0F, 0x28, 0xF0]; // call; movaps xmm6, xmm0
            for _ in 0..calls {
                code.extend([0xE8, 0, 0, 0, 0]);
            }
            // xorps xmm6, [rip + 1]; ret; the mask
            code.extend([0x0F, 0x57, 0x35, 1, 0, 0, 0, 0xC3]);
            code.extend(mask.to_le_bytes());
            check(code, |ix, steps| negated(ix, steps, BASE))
        };
        assert!(turned(0x8000_0000, 1));
        assert!(!turned(0x8000_0000, 2), "another value's");
        assert!(!turned(0x7FFF_FFFF, 1), "an absolute value");
    }

    #[test]
    fn folder_area_must_read_both_borrowed_floats() {
        let matches = |progress| {
            let code = vec![
                0x49, 0x8B, 0x00, // mov rax, [r8]
                0x80, 0x38, 0x00, // cmp byte ptr [rax], 0
                0x74, 0x10, // je done
                0x49, 0x8B, 0x78, 8, // mov rdi, [r8 + 8]
                0x49, 0x8B, 0x58, progress, // mov rbx, [r8 + progress]
                0xF3, 0x0F, 0x10, 0x37, // movss xmm6, [rdi]
                0xF3, 0x0F, 0x10, 0x3B, // movss xmm7, [rbx]
                0xC3, // done: ret
            ];
            check(code, |ix, steps| captures_area(ix, steps, 8))
        };
        assert!(matches(16));
        assert!(!matches(24));
    }

    #[test]
    fn a_nodes_area_asks_whether_the_flag_is_one() {
        // Canary 2.0.102272: the node in rcx, the captures in rdx.
        let matches = |flag: u8, other: u8| {
            let code = vec![
                0x48, 0x8B, 0x02, // mov rax, [rdx]
                0x80, 0x38, flag, // cmp byte [rax], flag
                0x75, 0x10, // jne <ret>
                0x48, 0x8B, 0x42, 0x08, // mov rax, [rdx + 8]
                0x48, 0x8B, 0x4A, other, // mov rcx, [rdx + 0x10]
                0xF3, 0x0F, 0x10, 0x30, // movss xmm6, [rax]
                0xF3, 0x0F, 0x10, 0x39, // movss xmm7, [rcx]
                0xC3,
            ];
            check(code, |ix, steps| captures_area(ix, steps, 2))
        };
        assert!(matches(1, 0x10));
        assert!(!matches(2, 0x10));
        assert!(!matches(1, 0x18));
    }

    fn arm64<T>(words: &[u32], read: impl Fn(&Index<'_>, &[Step]) -> T) -> T {
        crate::index::test_image::arm64(words, |ix| read(ix, &ix.func(BASE).unwrap().steps()))
    }

    #[test]
    fn arm64_reaches_an_entry_through_its_address() {
        let words = [
            0xF941_C409, // ldr x9, [x0, #0x388]
            0xEB09_003F, // cmp x1, x9
            0xF941_C009, // ldr x9, [x0, #0x380]
            0x8B01_112A, // add x10, x9, x1, lsl #4
            0xB940_015B, // ldr w27, [x10]
            0x3100_077F, // cmn w27, #1
            0xD65F_03C0, // ret
        ];
        let head = |words: &[u32]| {
            arm64(words, |ix, steps| {
                entry_head(ix, steps, &holding(ix.isa, steps, 0))
                    .map(|head| (head.entries, head.kind, head.base))
            })
        };
        assert_eq!(head(&words), Ok((0x380, 27, 10)));
        // ldr x9, [x2, #0x380]: another struct's
        let mut other = words;
        other[2] = 0xF941_C049;
        assert!(head(&other).is_err());
    }

    #[test]
    fn arm64_multiplies_the_index_by_the_tiles_size() {
        // mov w11, #0x48; madd x9, x8, x11, x9; ret
        let words = [0x5280_090B, 0x9B0B_2509, 0xD65F_03C0];
        assert_eq!(arm64(&words, |_, steps| multiplied(steps, 8)), Some(0x48));
        assert_eq!(arm64(&words, |_, steps| multiplied(steps, 10)), None);
    }

    #[test]
    fn arm64_branches_past_the_address_the_table_counts_from() {
        let base = |words: &[u32]| arm64(words, |ix, steps| branch_base(ix, steps, 1));
        // adr x9, #0x10; ldrh w10, [x8, x27, lsl #1]; add x9, x9, x10, lsl #2; br x9
        let words = [0x1000_0089, 0x787B_790A, 0x8B0A_0929, 0xD61F_0120];
        assert_eq!(base(&words), Some(BASE + 0x10));
        // ret in the branch's place
        assert_eq!(base(&[words[0], words[1], words[2], 0xD65F_03C0]), None);
    }

    #[test]
    fn arm64_reads_both_floats_of_the_folder_area() {
        let matches = |last| {
            let words = [
                0xF940_0028, // ldr x8, [x1]
                0x3940_0108, // ldrb w8, [x8]
                0x3600_0088, // tbz w8, #0, done
                0xA940_A829, // ldp x9, x10, [x1, #8]
                0xBD40_0128, // ldr s8, [x9]
                last,
                0xD65F_03C0, // done: ret
            ];
            arm64(&words, |ix, steps| captures_area(ix, steps, 1))
        };
        assert!(matches(0xBD40_0149)); // ldr s9, [x10]
        assert!(!matches(0xBD40_0549)); // ldr s9, [x10, #4]
    }

    #[test]
    fn arm64_counts_no_arguments_in_the_cleanup_after_the_return() {
        let arity = |loaded| {
            let words = [
                0xD101_03FF, // sub sp, sp, #0x40
                loaded,
                0x9101_03FF, // add sp, sp, #0x40
                0xD65F_03C0, // ret
                0xF940_07E0, // the cleanup: ldr x0, [sp, #0x8]
                0xD420_0020, // brk
            ];
            crate::index::test_image::arm64(&words, |ix| {
                let func = ix.func(BASE).unwrap();
                (stack_arity(ix, &func), stack_arity_to_return(ix, &func))
            })
        };
        // ldr x9, [sp, #0x20]: its own frame
        assert_eq!(arity(0xF940_13E9), (Some(10), None));
        // ldr x9, [sp, #0x40]: the ninth argument
        assert_eq!(arity(0xF940_23E9), (Some(10), Some(9)));
    }

    #[test]
    fn arm64_writes_a_transitions_floats_as_a_pair() {
        let writes = |pair| {
            let words = [
                0xAA08_03F4, // mov x20, x8
                0xF940_0008, // ldr x8, [x0]
                0x3900_2288, // strb w8, [x20, #8]
                pair,
                0x3900_2681, // strb w1, [x20, #9]
                0xD65F_03C0,
            ];
            crate::index::test_image::arm64(&words, |ix| writes_transition(ix, BASE))
        };
        assert!(writes(0x2D00_0281)); // stp s1, s0, [x20]
        assert!(!writes(0x2D01_0281)); // stp s1, s0, [x20, #8]
    }

    #[test]
    fn arm64_turns_the_width_as_it_multiplies() {
        let turned = |word| {
            // bl; <word>; ret
            arm64(&[0x9400_0000, word, 0xD65F_03C0], |ix, steps| {
                (returns(ix, BASE), negated(ix, steps, BASE))
            })
        };
        assert_eq!(turned(0x1E20_8900), (Ok(BASE + 4), true)); // fnmul s0, s8, s0
        assert_eq!(turned(0x1E21_4020), (Ok(BASE + 4), true)); // fneg s0, s1
        assert_eq!(turned(0x1E20_0900), (Ok(BASE + 4), false)); // fmul s0, s8, s0
    }

    #[test]
    fn arm64_tests_the_cached_flag_as_it_branches() {
        // mov x19, x0; <branch>; ret; ret
        let words = |branch| [0xAA00_03F3, branch, 0xD65F_03C0, 0xD65F_03C0];
        let tests =
            |branch| crate::index::test_image::arm64(&words(branch), |ix| tests_flag(ix, BASE));
        assert!(tests(0x3600_0042)); // tbz w2, #0
        assert!(tests(0x3400_0042)); // cbz w2
        assert!(!tests(0x3600_0043)); // tbz w3, #0
    }
}
