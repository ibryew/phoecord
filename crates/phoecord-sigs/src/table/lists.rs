//! Signature-table names of the list orders (PinDMs, BetterFolders; 2.3.19), found structurally
//! (see [`super`]).
//!
//! `dm_list_ids` is `(state, cx) -> &[u64]`, the DM list's channel ids: it reads two words of the
//! list's state (the selectors model's id and generation), looks the model up through
//! `&cx + 0x28`, checks its type and answers the ids of its `Arc` (`+0x18`/`+0x20`), or `(8, 0)`
//! when there is none. The DM list's row (`dm-item`) is among its callers. On 0.1.0.2498 the value
//! equals the AOB table's; 2.0.x has the same function, the words at `+0xaf0`/`+0xaf4`.
//!
//! `dm_list_sync` is the DM list section's sync step, `(out, section, at, visible, force, window,
//! cx)`: it compares the list's layout key and, when `force` (a byte, the fifth argument) is set
//! or the key changed, calls the section's sync, which reads the ids (three calls of
//! `dm_list_ids`) and, only when forced, hands the virtual list its new rows. It is the sync's
//! only caller; the sections' framework calls it through a table each time it lays the section
//! out (Stable 2.0.101321). It syncs only when its `visible` byte (fourth argument) is set and
//! the first word at its third argument is 0 ([`idle_tested`]); else `force` only resets the
//! list. PinDMs sets `force` on the first such call after a change of its categories, so the
//! list takes the new order at once, as it does after a real change of the DM data.
//!
//! `dm_list_row_height` is `(row, section state, rows) -> f32`, the height the sync gives a row it
//! hands the virtual list, before the zoom: a top row's own, a DM row's, or the space after the
//! last one. The list places its rows, their clicks and its scrolling by these heights. PinDMs
//! adds its header line's to a category's first DM.
//!
//! `dm_list_scroll_to` is `(offset: f64, view: f64, some: bool, dm, rows above) -> f64`: the
//! offset that shows the DM just selected. It takes every DM for one height, so PinDMs adds its
//! header lines above that DM. Both are Windows only for now ([`crate::check`]).
//!
//! `rail_items_clone` has no structural locator yet: nothing tells the rail's item copy from the
//! other `to_vec`s of 0x48-byte items (about 600 on 0.1.0.2498 and 2.0.x).

use crate::{
    Found,
    index::{
        Func, Index, Op, Reg, Step, Value,
        flow::{self, Val},
    },
};

/// The id the DM list gives a DM row.
const DM_ITEM: &[u8] = b"dm-item";
/// The largest `dm_list_ids`.
const DM_LIST_IDS: usize = 0x100;
/// How many steps open `dm_list_ids` before its first call.
const HEAD: usize = 12;

/// Every name of this area with its RVA (`rva` turns an address into one), or why it missed.
pub fn names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let ids = dm_list_ids(ix);
    let sync = ids
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|&ids| dm_list_sync(ix, ids));
    // Both are told by the sync, the step's callee that reads the ids.
    let of_sync = |find: fn(&Index<'_>, usize, &Func<'_>) -> Found<usize>| {
        let (ids, step) = (ids.clone()?, sync.clone()?);
        let syncs = ix.func(step)?.calls();
        let syncs = syncs
            .into_iter()
            .filter(|&callee| calls_of(ix, callee, ids) >= SYNC_IDS_CALLS)
            .collect::<Vec<_>>();
        find(ix, ids, &ix.func(crate::only(syncs, "dm list sync")?)?)
    };
    let height = of_sync(|ix, _, sync| dm_list_row_height(ix, sync));
    let scroll = of_sync(dm_list_scroll_to);
    vec![
        ("dm_list_ids".to_owned(), ids.map(rva)),
        ("dm_list_sync".to_owned(), sync.map(rva)),
        ("dm_list_row_height".to_owned(), height.map(rva)),
        ("dm_list_scroll_to".to_owned(), scroll.map(rva)),
    ]
}

/// How many times the function at `caller` calls `callee`.
fn calls_of(ix: &Index<'_>, caller: usize, callee: usize) -> usize {
    ix.func(caller)
        .map_or(0, |f| f.calls().iter().filter(|&&c| c == callee).count())
}

/// The largest `dm_list_row_height`.
const ROW_HEIGHT: usize = 0x80;
/// How many calls below the sync the row heights are asked for: it collects the row specs, which
/// extends a `Vec`, which asks for each row's height.
const HEIGHT_DEPTH: usize = 3;
/// The largest `dm_list_scroll_to`.
const SCROLL_TO: usize = 0x200;
/// How many times `dm_list_scroll_to` reads the zoom (the row's height and both margins).
const SCROLL_ZOOMS: usize = 3;

/// What the functions that draw a DM row (the loaders of `dm-item`) call.
fn row_callees(ix: &Index<'_>) -> Vec<usize> {
    let mut callees = ix
        .literal(DM_ITEM)
        .iter()
        .flat_map(Func::calls)
        .collect::<Vec<_>>();
    callees.sort_unstable();
    callees.dedup();
    callees
}

/// Among the functions up to [`HEIGHT_DEPTH`] calls below `sync`, the small one with one call
/// site that reads its second argument (the section's state: a word and, right after it, a byte)
/// and calls only the two functions the drawn rows take their heights from too: a top row's and
/// a DM row's.
fn dm_list_row_height(ix: &Index<'_>, sync: &Func<'_>) -> Found<usize> {
    let drawn = row_callees(ix);
    let mut seen = vec![sync.start];
    let mut level = vec![sync.start];
    for _ in 0..HEIGHT_DEPTH {
        let mut below = level
            .iter()
            .filter_map(|&at| ix.func(at).ok())
            .flat_map(|f| f.calls())
            .filter(|at| !seen.contains(at))
            .collect::<Vec<_>>();
        below.sort_unstable();
        below.dedup();
        seen.extend(&below);
        level = below;
    }
    let found = seen
        .into_iter()
        .filter(|&at| ix.func(at).is_ok_and(|f| height_shape(ix, &f, &drawn)))
        .collect();
    crate::only(found, "dm list row height")
}

/// Whether `func` has `dm_list_row_height`'s shape (see [`dm_list_row_height`]).
fn height_shape(ix: &Index<'_>, func: &Func<'_>, drawn: &[usize]) -> bool {
    if func.size() > ROW_HEIGHT {
        return false;
    }
    let mut calls = func.calls();
    calls.sort_unstable();
    calls.dedup();
    if calls.len() != 2 || !calls.iter().all(|c| drawn.contains(c)) {
        return false;
    }
    let Some(state) = ix.isa.arg(1) else {
        return false;
    };
    let reads = |size: u8| {
        func.steps()
            .into_iter()
            .filter_map(|step| match step.op {
                Op::Load {
                    base,
                    offset,
                    size: s,
                    ..
                } if base == state && s == size => Some(offset),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let bytes = reads(1);
    reads(8).iter().any(|at| bytes.contains(&(at + 8))) && ix.call_sites(func.start).len() == 1
}

/// The function called once, by the sync's callee that reads the ids again (it follows the
/// selected DM), that calls nothing but the zoom's reader, [`SCROLL_ZOOMS`] times; a drawn DM
/// row reads the zoom too.
fn dm_list_scroll_to(ix: &Index<'_>, ids: usize, sync: &Func<'_>) -> Found<usize> {
    let drawn = row_callees(ix);
    let mut found = sync
        .calls()
        .into_iter()
        .filter(|&at| calls_of(ix, at, ids) >= 2)
        .filter_map(|at| ix.func(at).ok())
        .flat_map(|follow| follow.calls())
        .filter(|&at| {
            ix.func(at).is_ok_and(|f| {
                let calls = f.calls();
                f.size() <= SCROLL_TO
                    && calls.len() == SCROLL_ZOOMS
                    && calls.iter().all(|c| *c == calls[0])
                    && drawn.contains(&calls[0])
            }) && ix.call_sites(at).len() == 1
        })
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    crate::only(found, "dm list scroll to")
}

/// How many times the section's sync calls `dm_list_ids` (the row count, the shown range, the
/// first sync's selection): what tells it from the list's other readers (one or two calls).
const SYNC_IDS_CALLS: usize = 3;

/// Among the functions that call `ids` [`SYNC_IDS_CALLS`] times or more, the only one whose own
/// only caller hands it its fifth argument, a byte, as the third ([`force_forwarded`]) and tests
/// the idle word ([`idle_tested`]): more than one such caller of `ids` can exist (2.0.101652
/// has two), but only the real sync's caller is shaped like the sync step, so that shape, not
/// the raw call count, is what picks the one.
fn dm_list_sync(ix: &Index<'_>, ids: usize) -> Found<usize> {
    let ids_func = ix.func(ids)?;
    let syncs = ids_func
        .callers()
        .filter(|f| f.calls().iter().filter(|&&c| c == ids).count() >= SYNC_IDS_CALLS);
    let wrappers = syncs
        .iter()
        .filter_map(|sync| {
            let wrapper = sync.callers().one("dm list sync step").ok()?;
            (force_forwarded(ix, &wrapper, sync.start) && idle_tested(ix, &wrapper))
                .then_some(wrapper.start)
        })
        .collect::<Vec<_>>();
    crate::only(wrappers, "dm list sync step")
}

/// How many steps open the sync step before its idle test (2.0.101652 makes an early call ahead
/// of the test and caches the third argument across it first, pushing the test further out than
/// a build that tests it right away).
const IDLE_HEAD: usize = 48;

/// Whether `func` opens with `cmp qword ptr [third argument], 0`: the "shown and idle" test the
/// loader's stub repeats before it forces a sync (with its `visible` byte, the fourth argument).
/// The argument may be tested in a register it was moved to (2.0.101652 keeps it across an earlier
/// call) or read back into from its stack slot (Canary 2.0.102113 on Linux); a register written
/// since no longer holds it.
fn idle_tested(ix: &Index<'_>, func: &Func<'_>) -> bool {
    let mut found = false;
    follow_given(ix, func, 2, |at, step, holds| {
        found |= at < IDLE_HEAD
            && matches!(
                step.op,
                Op::CmpMem { base, offset: 0, size: 8, value: 0 } if holds & 1 << base != 0
            );
    });
    found
}

/// Whether `func` calls `callee` with, as its third argument, the byte `func` was given as its
/// fifth (the first on the stack on Win64, a register on System V): the `force` flag of the sync
/// step.
fn force_forwarded(ix: &Index<'_>, func: &Func<'_>, callee: usize) -> bool {
    let Some(third) = ix.isa.arg(2) else {
        return false;
    };
    let mut found = false;
    follow_given(ix, func, 4, |_, step, holds| {
        found |= step.op == Op::Call(callee) && holds & 1 << third != 0;
    });
    found
}

/// How far above the entry `sp` the stack arguments [`follow_given`] can start from lie.
const STACK_ARGS: isize = 0x100;

/// Calls `visit(index, step, registers)` for each step of `func` with the registers, one bit
/// each, that hold before it what `func` was given as its argument `given` (from 0), in a register
/// or on the stack: kept in registers and stack slots of any width on the way (Stable 2.0.101989
/// on Linux spills the force flag as 4 bytes, `mov [rsp + 0xc], r8d`, across its earlier calls;
/// Canary 2.0.102215 on Windows copies it from its stack argument to a slot of its own).
fn follow_given(
    ix: &Index<'_>,
    func: &Func<'_>,
    given: usize,
    mut visit: impl FnMut(usize, &Step, u32),
) {
    let mut holds = 0_u32;
    let mut slots = Vec::<isize>::new();
    match ix.isa.arg(given) {
        Some(reg) => holds = 1 << reg,
        None => slots
            .extend((0..STACK_ARGS).find(|&at| crate::locate::stack_arg(ix, at) == Some(given))),
    }
    flow::walk(
        ix.isa,
        &crate::locate::framed_steps(func),
        |at, step, regs| {
            visit(at, step, holds);
            let slot = |base: Reg, offset: isize| match regs[usize::from(base)] {
                Val::Stack(at) => Some(at + offset),
                _ => None,
            };
            let copy = match step.op {
                Op::Move { dst, src } if holds & 1 << src != 0 => 1 << dst,
                Op::Load {
                    reg, base, offset, ..
                } if slot(base, offset).is_some_and(|at| slots.contains(&at)) => 1 << reg,
                _ => 0,
            };
            if let Op::Store {
                value,
                base,
                offset,
                ..
            } = step.op
                && let Some(at) = slot(base, offset)
            {
                slots.retain(|&kept| kept != at);
                if matches!(value, Value::Reg(reg) if holds & 1 << reg != 0) {
                    slots.push(at);
                }
            }
            holds &= !step.writes;
            if flow::calls(step) {
                holds &= !ix.isa.caller_saved();
            }
            holds |= copy;
        },
    );
}

/// The one callee of the DM row's function (the loader of `dm-item`) that opens with `&cx + 0x28`
/// and two 4-byte reads of its state, a word apart, and answers `(8, 0)` when the model is gone.
fn dm_list_ids(ix: &Index<'_>) -> Found<usize> {
    let rows = ix.literal(DM_ITEM);
    if rows.is_empty() {
        return Err("dm-item matched 0 times".to_owned());
    }
    let mut callees = rows.iter().flat_map(Func::calls).collect::<Vec<_>>();
    callees.sort_unstable();
    callees.dedup();
    let found = callees
        .into_iter()
        .filter(|&callee| ix.func(callee).is_ok_and(|func| ids_shape(ix, &func)))
        .collect::<Vec<_>>();
    crate::one("dm_list_ids", &found)
}

/// Whether `func` has `dm_list_ids`' shape (see [`dm_list_ids`]).
fn ids_shape(ix: &Index<'_>, func: &Func<'_>) -> bool {
    let (Some(state), Some(cx), Some(ret)) = (ix.isa.arg(0), ix.isa.arg(1), Some(ix.isa.ret()))
    else {
        return false;
    };
    let second_ret: u8 = 2;
    if func.size() > DM_LIST_IDS {
        return false;
    }
    let steps = func.steps();
    let first_call = steps
        .iter()
        .position(|step| matches!(step.op, Op::Call(_)))
        .unwrap_or(steps.len());
    let head = &steps[..first_call.min(HEAD)];
    let cx_models = head
        .iter()
        .any(|step| matches!(step.op, Op::Offset { base, offset: 0x28, .. } if base == cx));
    let words = head
        .iter()
        .filter_map(|step| match step.op {
            Op::Load {
                base,
                offset,
                size: 4,
                ..
            } if base == state => Some(offset),
            _ => None,
        })
        .collect::<Vec<_>>();
    let pair = matches!(words[..], [first, second] if second == first + 4);
    // `mov eax, 8` and `xor edx, edx`: the empty slice.
    let empty = steps.windows(2).any(|two| {
        matches!(
            (two[0].op, two[1].op),
            (Op::Imm { reg: a, value: 8 }, Op::Imm { reg: b, value: 0 })
                | (Op::Imm { reg: b, value: 0 }, Op::Imm { reg: a, value: 8 })
                if a == ret && b == second_ret
        )
    });
    cx_models && pair && empty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        image::{Format, Segment, test_eh_frame},
        index::{
            Isa,
            test_image::{BASE, image},
        },
    };

    /// `cmp qword [rdx], 0`: the idle test on the third argument itself.
    const IDLE: [u8; 4] = [0x48, 0x83, 0x3a, 0x00];

    /// A made-up Linux sync step that spills its fifth argument with `spill`, tests the idle word
    /// with `idle`, then hands the flag to the sync at `BASE + 40h`, which calls the ids at `BASE + 80h` three times.
    fn sync_step(spill: [u8; 5], idle: &[u8]) -> Found<usize> {
        let mut step = spill.to_vec();
        step.extend(idle);
        call(&mut step, 0x90);
        step.extend([
            0x44, 0x8b, 0x7c, 0x24, 0x0c, // mov r15d, [rsp+0Ch]
            0x41, 0x0f, 0xb6, 0xd7, // movzx edx, r15b
        ]);
        call(&mut step, 0x40);
        step.push(0xc3); // ret
        synced(&step, Isa::X86_64 { win64: false })
    }

    /// Appends a call of `BASE + to` to `step`, which starts at `BASE`.
    fn call(step: &mut Vec<u8>, to: usize) {
        let next = step.len() + 5;
        step.push(0xe8);
        step.extend(u32::try_from(to - next).unwrap().to_le_bytes());
    }

    /// What is found with `step` at `BASE`, the sync at `BASE + 40h` and the ids at `BASE + 80h`.
    fn synced(step: &[u8], isa: Isa) -> Found<usize> {
        const EH: usize = BASE + 0x1000;
        let sync = [
            0xe8, 0x3b, 0x00, 0x00, 0x00, // call BASE + 80h, three times
            0xe8, 0x36, 0x00, 0x00, 0x00, //
            0xe8, 0x31, 0x00, 0x00, 0x00, //
            0xc3, // ret
        ];
        let funcs: [(usize, &[u8]); 4] =
            [(0, step), (0x40, &sync), (0x80, &[0xc3]), (0x90, &[0xc3])];
        let mut code = vec![0xcc; 0x100];
        for (at, bytes) in funcs {
            code[at..at + bytes.len()].copy_from_slice(bytes);
        }
        let ranges = funcs.map(|(at, bytes)| (BASE + at, BASE + at + bytes.len(), None));
        let mut img = image(Format::Elf, code);
        img.segments.push(Segment {
            addr: EH,
            bytes: test_eh_frame(EH, &ranges).into(),
            executable: false,
            writable: false,
        });
        img.eh_frame_hdr = Some(EH);
        dm_list_sync(&Index::new(&img, isa), BASE + 0x80)
    }

    #[test]
    fn a_force_flag_given_in_a_register_is_followed_to_the_sync() {
        // mov [rsp+0Ch], r8d: the fifth argument.
        assert_eq!(sync_step([0x44, 0x89, 0x44, 0x24, 0x0c], &IDLE), Ok(BASE));
        // mov [rsp+0Ch], r9d: the sixth.
        assert!(sync_step([0x44, 0x89, 0x4c, 0x24, 0x0c], &IDLE).is_err());
    }

    #[test]
    fn an_idle_word_read_back_from_its_stack_slot_is_tested() {
        const FORCE: [u8; 5] = [0x44, 0x89, 0x44, 0x24, 0x0c]; // mov [rsp+0Ch], r8d
        let on = |from: u8| {
            let idle = [
                0x48, 0x89, 0x54, 0x24, 0x18, // mov [rsp+18h], rdx
                0x48, 0x8b, 0x44, 0x24, from, // mov rax, [rsp+from]
                0x48, 0x83, 0x38, 0x00, // cmp qword [rax], 0
            ];
            sync_step(FORCE, &idle)
        };
        assert_eq!(on(0x18), Ok(BASE));
        assert!(on(0x20).is_err());
    }

    #[test]
    fn a_force_flag_given_on_the_stack_is_followed_through_a_local_slot() {
        // Windows Canary 2.0.102215's order: the flag is copied to a slot, read back after a call.
        let step = |arg: u8, between: &[u8]| {
            let mut step = vec![
                0x48, 0x83, 0xec, 0x38, // sub rsp, 38h
                0x8a, 0x44, 0x24, arg, // mov al, [rsp+arg]
                0x88, 0x44, 0x24, 0x2f, // mov [rsp+2Fh], al
                0x49, 0x83, 0x38, 0x00, // cmp qword [r8], 0
            ];
            step.extend(between);
            call(&mut step, 0x90);
            step.extend([
                0x44, 0x8a, 0x74, 0x24, 0x2f, // mov r14b, [rsp+2Fh]
                0x45, 0x89, 0xf0, // mov r8d, r14d
            ]);
            call(&mut step, 0x40);
            step.extend([0x48, 0x83, 0xc4, 0x38, 0xc3]); // add rsp, 38h; ret
            synced(&step, Isa::X86_64 { win64: true })
        };
        // The fifth argument, then the sixth.
        assert_eq!(step(0x60, &[]), Ok(BASE));
        assert!(step(0x68, &[]).is_err());
        // mov byte [rsp+2Fh], 0: the slot no longer holds the flag.
        assert!(step(0x60, &[0xc6, 0x44, 0x24, 0x2f, 0x00]).is_err());
    }
}
