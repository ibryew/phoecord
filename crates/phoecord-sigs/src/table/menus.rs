//! The message context menu's hook sites (`hooks::context_menu`), from the menu builder
//! [`locate::menu::message_context_menu`] decodes: where the native "Copy Link" entry is appended
//! (PhoeCord's entries go right after it) and the call of the builder whose menu is drawn. Then the
//! user, channel and server menus' append helpers and anchors ([`target_menu_sites`]).

use crate::{
    Found,
    index::{Func, Index, Native, Op, Step, Value, flow::Val},
    locate,
};

/// The id Discord gives the message menu's "Copy Link" entry (`MenuItem::with_id`).
const COPY_LINK: &[u8] = b"copy-link";
/// How many steps past `with_id` the entry's push may come (its icon and colour setters first).
const PUSH_REACH: usize = 24;
/// How many steps past the builder's call its output may be handed on.
const HANDED_ON: usize = 12;
/// How many steps past the builder's call a caller that consumes the Vec reads its words.
const VEC_READ: usize = 4;

/// Where the message menu is hooked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageMenuSites {
    /// The instruction right after the push of "Copy Link" (a return address of the push).
    pub after_anchor: usize,
    /// The `call` of the builder whose output is kept as the menu.
    pub build_call: usize,
}

/// The message menu's sites.
///
/// - The anchor: the push that follows `with_id("copy-link")` in any function loading that id.
///   0.1.0.2498 builds the entry in the builder; 2.0.x in a closure reached through a pointer.
/// - The build call: the builder has two callers on 0.1.0.2498 and 2.0.x alike. One hands the
///   built `Vec` straight on to a conversion (`lea rdx, [out]; call`); the other keeps it, and
///   that one is the menu the client draws (the table's `message_menu_build_call` on 2498).
pub fn message_menu(ix: &Index<'_>) -> Found<MessageMenuSites> {
    let menu = locate::menu::message_context_menu(ix)?;
    Ok(MessageMenuSites {
        after_anchor: after_anchor(ix, &menu)?,
        build_call: build_call(ix, menu.build_fn)?,
    })
}

/// The return address of the push after `with_id("copy-link")`. Discord 2.0.101329 sends most
/// entries through one shared push tail, so this misses there and the loader tells the anchor by
/// its element id instead.
pub fn after_anchor(ix: &Index<'_>, menu: &locate::menu::MessageMenu) -> Found<usize> {
    // `with_id(out, item, ptr, len)`: past the return slot, which arm64 passes in `x8`.
    let (Some(id_ptr), Some(id_len)) = (ix.isa.slot_arg(1), ix.isa.slot_arg(2)) else {
        return Err("ISA has no third and fourth argument registers".to_owned());
    };
    let ids = ix.text(COPY_LINK);
    let mut funcs = ids
        .iter()
        .flat_map(|&hit| ix.loaders(hit..hit + 1))
        .map(|func| func.start)
        .collect::<Vec<_>>();
    funcs.sort_unstable();
    funcs.dedup();
    let mut anchors = Vec::new();
    for start in funcs {
        let (steps, returns): (Vec<Step>, Vec<usize>) =
            ix.func(start)?.flat_returns().into_iter().unzip();
        let regs = locate::regs_of(ix, &steps);
        for (at, step) in steps.iter().enumerate() {
            if !matches!(step.op, Op::Call(callee) if callee == menu.with_id) {
                continue;
            }
            let names_copy_link = matches!(regs[at][usize::from(id_ptr)], Val::Addr(a) if ids.contains(&a))
                && regs[at][usize::from(id_len)] == Val::Imm(COPY_LINK.len() as u64);
            if !names_copy_link {
                continue;
            }
            // On arm64 the push may be the tail of an outlined stub: it returns after the call
            // of the stub ([`crate::index::Func::flat_returns`]).
            if let Some(push) = (at + 1..steps.len())
                .take(PUSH_REACH)
                .find(|&next| matches!(steps[next].op, Op::Call(callee) if callee == menu.vec_push))
            {
                anchors.push(returns[push]);
            }
        }
    }
    anchors.sort_unstable();
    anchors.dedup();
    crate::one("the push after with_id(\"copy-link\")", &anchors)
}

pub fn build_call(ix: &Index<'_>, build: usize) -> Found<usize> {
    // The builder's return slot, and the first argument past a slot (a conversion's `&Vec`):
    // `x8` and `x0` on arm64, the first two argument registers on x86-64.
    let (Some(out), Some(second)) = (ix.isa.slot(), ix.isa.slot_arg(0)) else {
        return Err("ISA has no argument registers".to_owned());
    };
    let mut sites = ix.call_sites(build);
    sites.sort_unstable();
    sites.dedup();
    let mut kept = Vec::new();
    let mut not_read = Vec::new();
    for &site in &sites {
        let Some(func) = ix.function(site) else {
            continue;
        };
        let steps = func.flat_steps();
        let regs = locate::regs_of(ix, &steps);
        let Some(at) = steps.iter().position(|step| step.at == site) else {
            continue;
        };
        let built = regs[at][usize::from(out)];
        if matches!(built, Val::Unknown) {
            continue;
        }
        let handed_on = steps[at + 1..]
            .iter()
            .enumerate()
            .take(HANDED_ON)
            .any(|(off, step)| {
                matches!(step.op, Op::Call(_)) && regs[at + 1 + off][usize::from(second)] == built
            });
        // 2.0.101652's other caller reads the Vec's own words right after the call (into an
        // `IntoIter` over its items) instead of handing its address on.
        let read_at_once = steps[at + 1..]
            .iter()
            .enumerate()
            .take(VEC_READ)
            .any(|(off, step)| match (step.op, built) {
                (Op::Load { base, offset, .. }, Val::Stack(vec)) => matches!(
                    regs[at + 1 + off][usize::from(base)],
                    Val::Stack(from) if [0, 8, 0x10].contains(&(from + offset - vec))
                ),
                _ => false,
            });
        if !handed_on && !read_at_once {
            kept.push(site);
        }
        if !read_at_once {
            not_read.push(site);
        }
    }
    // Linux 2.0.101652 hands the kept menu straight on, as the second argument of the call that
    // wraps it (`rsi`): there the one caller that does not read the Vec's words at once is it.
    // Linux x86-64 only, so Windows and macOS keep their result.
    if ix.isa == (crate::index::Isa::X86_64 { win64: false })
        && kept.is_empty()
        && not_read.len() == 1
    {
        kept = not_read;
    }
    crate::one(
        &format!(
            "call of the message menu builder that keeps its menu ({} calls)",
            sites.len()
        ),
        &kept,
    )
}

/// The target menus' names of [`super::NAMES`] with their RVAs, or why each missed.
pub fn target_names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let menu = locate::menu::message_context_menu(ix);
    let found = menu
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|menu| target_menu_sites(ix, menu.layout.size));
    // Where the builders inline `Vec<MenuItem>::push` (2.0.101652), the user and channel menus
    // have no push helper and no anchor push: their push is the grow the message menu decoded,
    // and PhoeCord's entries go in at their rows step ([`rows_steps`]).
    let grows = menu.as_ref().ok().filter(|m| m.push_grows);
    let mut names = Vec::new();
    for (menu, pick) in [
        (
            "user",
            (|f: &TargetMenuFound| f.user.clone()) as fn(&_) -> _,
        ),
        ("channel", |f: &TargetMenuFound| f.channel.clone()),
        ("server", |f: &TargetMenuFound| f.server.clone()),
    ] {
        let sites = found.as_ref().map_err(Clone::clone).and_then(pick);
        match grows {
            Some(m) if menu != "server" => {
                names.push((format!("{menu}_menu_push"), Ok(rva(m.vec_push))));
                names.push((
                    format!("{menu}_menu_after_anchor"),
                    Err(format!(
                        "the builder inlines Vec<MenuItem>::push: no anchor push, PhoeCord's \
                         entries go in at {menu}_menu_rows"
                    )),
                ));
            }
            _ => {
                names.push((
                    format!("{menu}_menu_push"),
                    sites.as_ref().map(|s| rva(s.push)).map_err(Clone::clone),
                ));
                names.push((
                    format!("{menu}_menu_after_anchor"),
                    sites.map(|s| rva(s.after_anchor)),
                ));
            }
        }
    }
    let rows = menu
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|m| rows_steps(ix, &m.layout));
    for (name, pick) in [
        (
            "user_menu_rows",
            (|r: &RowsSteps| r.user.clone()) as fn(&_) -> _,
        ),
        ("channel_menu_rows", |r: &RowsSteps| r.channel.clone()),
        ("channel_menu_anchor", |r: &RowsSteps| {
            r.channel_anchor.clone()
        }),
    ] {
        names.push((
            name.to_owned(),
            rows.as_ref().map_err(Clone::clone).and_then(pick).map(rva),
        ));
    }
    let dm = menu
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|m| dm_menu_builder(ix, m.vec_push));
    let inline = match (&dm, &menu) {
        (Ok(builder), _) => Err(format!(
            "the DM row menu has a builder of its own ({builder:#x})"
        )),
        (Err(_), Ok(m)) => dm_menu_inline(ix, m.vec_push),
        (Err(_), Err(e)) => Err(e.clone()),
    };
    names.push(("dm_menu_builder".to_owned(), dm.map(rva)));
    names.push(("dm_menu_inline".to_owned(), inline.map(rva)));
    let group = menu
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|m| group_menu(ix, m));
    for (name, pick) in [
        (
            "group_menu_builder",
            (|g: &GroupMenu| g.builder) as fn(&_) -> _,
        ),
        ("group_menu_anchor", |g: &GroupMenu| g.anchor),
    ] {
        names.push((
            name.to_owned(),
            group.as_ref().map_err(Clone::clone).map(|g| rva(pick(g))),
        ));
    }
    // Taken from the server builder alone: on a build whose message menu inlines its push
    // (Canary 2.0.101441) the menus' push sites miss, but the server menu is hooked without one.
    let parts = server_parts(ix);
    for (name, pick) in [
        (
            "server_menu_dispatch",
            (|p: &ServerParts| p.dispatch.clone()) as fn(&_) -> _,
        ),
        ("server_menu_submenu", |p: &ServerParts| p.submenu.clone()),
        ("server_menu_records", |p: &ServerParts| p.records.clone()),
    ] {
        names.push((
            name.to_owned(),
            parts.as_ref().map_err(Clone::clone).and_then(pick).map(rva),
        ));
    }
    names
}

/// The builder of a DM row's menu in the DM list (Stable 2.0.101989, #1136): its rows are those of
/// the user menu plus Close DM, Pin and Favorites, built by a builder of its own beside the user
/// menu's. The user builder's caller runs one or the other: the DM builder for a DM channel and no
/// server, `fn(out, user, channel, flag, ..)` (the user's id in `rdx` and the channel's in `r8`,
/// by value), the user builder otherwise. Found as the one callee of the user builder's callers,
/// other than the user builder, that pushes `MenuItem`s itself: it calls `push` (the message menu's
/// `vec_push`, the grow where the builders inline their push) at least [`DM_PUSHES`] times. Builds
/// whose DM rows use the user builder (2.0.101652 and before) have none.
pub fn dm_menu_builder(ix: &Index<'_>, push: usize) -> Found<usize> {
    let user = locate::menu::user_menu_builder(ix)?;
    let mut found = Vec::new();
    for caller in ix.func(user)?.callers().iter() {
        let mut callees = caller.calls();
        callees.sort_unstable();
        callees.dedup();
        for callee in callees {
            if callee == user || found.contains(&callee) {
                continue;
            }
            let Ok(func) = ix.func(callee) else { continue };
            let pushes = func.calls().into_iter().filter(|&c| c == push).count();
            if pushes >= DM_PUSHES && locate::hookable(ix, callee).is_ok() {
                found.push(callee);
            }
        }
    }
    crate::one("the DM row menu builder", &found).map_err(|e| format!("{e} {found:x?}"))
}

/// Where Canary 2.0.102037 builds a DM row's menu: inlined into the user builder's one caller,
/// which pushes the DM rows itself when it is given no server and a DM channel, and calls the user
/// builder otherwise; both hand their Vec to the user menu's rows pass. It is
/// `fn(out, user, guild, _, channel: &_, ..)`: the user's id in `rdx`, the server's in `r8` (0 for
/// a DM row) and the DM channel's id at `+8` of what the fifth argument (the first on the stack)
/// points to, whose first byte is set for a DM. Found as that caller where it pushes at least
/// [`DM_PUSHES`] `MenuItem`s itself, and no other function builds them ([`dm_menu_builder`]).
pub fn dm_menu_inline(ix: &Index<'_>, push: usize) -> Found<usize> {
    let user = locate::menu::user_menu_builder(ix)?;
    let caller = ix
        .func(user)?
        .callers()
        .one("the user menu builder's caller")?;
    let pushes = caller.calls().into_iter().filter(|&c| c == push).count();
    if pushes < DM_PUSHES {
        return Err(format!(
            "the user menu builder's caller {:#x} pushes {pushes} menu entries itself, no DM row \
             menu",
            caller.start
        ));
    }
    locate::hookable(ix, caller.start)?;
    Ok(caller.start)
}

/// The menu of a group chat in the DM list (#1584): `fn(out: &mut Vec<MenuItem>, channel, cx)`, the
/// group's channel id by value, its finished Vec in `out`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupMenu {
    /// The builder (`group_menu_builder`).
    pub builder: usize,
    /// The vtable of its "Edit Group" click handler (`group_menu_anchor`): the menu's records have
    /// no element ids, and their labels are translated.
    pub anchor: usize,
}

/// [`GroupMenu`]: the builder is the one function that pushes `MenuItem`s itself (at least
/// [`DM_PUSHES`] calls of the message menu's `vec_push`) and names all of [`GROUP_KEYS`]. The DM
/// row's own view names the first alone, a favourite DM's menu the second, a channel's the third.
/// It is reached through a pointer, so it has no direct caller to start from. The anchor is the
/// vtable stored by the first call after the "Edit Group" key that makes a click handler.
pub fn group_menu(ix: &Index<'_>, menu: &locate::menu::MessageMenu) -> Found<GroupMenu> {
    let [leave, edit, copy] = GROUP_KEYS.map(|key| ix.literal(key));
    let has = |of: &crate::index::Funcs<'_>, start: usize| of.iter().any(|f| f.start == start);
    let found: Vec<usize> = leave
        .iter()
        .filter(|f| has(&edit, f.start) && has(&copy, f.start))
        .filter(|f| {
            let calls = f.calls();
            calls.iter().filter(|&&c| c == menu.vec_push).count() >= DM_PUSHES
        })
        .map(|f| f.start)
        .collect();
    let builder =
        crate::one("the group chat menu builder", &found).map_err(|e| format!("{e} {found:x?}"))?;
    locate::hookable(ix, builder)?;
    let func = ix.func(builder)?;
    let keys = ix.text(EDIT_GROUP_KEY);
    let key = func
        .steps()
        .iter()
        .find(|s| matches!(s.op, Op::Addr { target, .. } if keys.contains(&target)))
        .map(|s| s.at)
        .ok_or("the group chat menu loads no Edit Group key")?;
    let field = menu.layout.on_click + 8;
    let anchor = func
        .calls_at()
        .into_iter()
        .filter(|&(at, _)| at > key)
        .take(EDIT_GROUP_REACH)
        .find_map(
            |(_, callee)| match stored_vtables(ix, callee, field, true)[..] {
                [vtable] => Some(vtable),
                _ => None,
            },
        )
        .ok_or("no click handler follows the group chat menu's Edit Group key")?;
    Ok(GroupMenu { builder, anchor })
}

/// The translation key of the group chat menu's "Edit Group", its anchor.
const EDIT_GROUP_KEY: &[u8] = b"EDIT_GDM";
/// The translation keys only the group chat menu's builder names together ([`group_menu`]).
const GROUP_KEYS: [&[u8]; 3] = [b"LEAVE_GROUP_DM", EDIT_GROUP_KEY, b"COPY_ID_CHANNEL"];
/// How many calls after its key the entry is made in: the label's translation, then the entry.
const EDIT_GROUP_REACH: usize = 3;

/// The fewest `MenuItem` pushes taken for a menu builder ([`dm_menu_builder`]; 2.0.101989's DM
/// builder has 13).
const DM_PUSHES: usize = 4;

/// The user and channel menus' rows passes and the channel menu's anchor, which the loader hooks
/// where the builders inline `Vec<MenuItem>::push` (2.0.101652): PhoeCord's records go into the
/// finished `Vec<MenuItem>` right before the pass copies it into the Vec the menu is drawn from
/// (dropping doubled separators on the way).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowsSteps {
    /// `fn(out, &Vec<MenuItem>)` the user builder hands its finished Vec to (`user_menu_rows`).
    pub user: Found<usize>,
    /// The same for the channel builder (`channel_menu_rows`), through its jump thunk; other
    /// channel-like menus' builders call it too.
    pub channel: Found<usize>,
    /// The vtable of the channel menu's "Copy Link" click handler (`channel_menu_anchor`): the
    /// record has no element id, so the hook tells it by its handler, whose closure holds the
    /// channel's id.
    pub channel_anchor: Found<usize>,
}

/// [`RowsSteps`] from the user and channel builders ([`locate::menu::menu_builders`]).
///
/// - rows: the one callee of the builder, called once or twice (through a `jmp rel32` thunk, or
///   a `jmp [rip + slot]` one through the GOT on Linux),
///   that reads the length of the Vec it is handed (`mov reg, [rdx + 0x10]`) and names the record
///   size, making a fresh Vec of that many records (`0x1481d1b42` and `0x1471ec47d` on 2.0.101321,
///   `0x148d27b48` and `0x1478fa912` on 2.0.101652). `Vec::extend`, called once per section, and
///   the step after the pass (`imul reg, [rdx + 0x10], size`) are not it;
/// - channel anchor: the handler vtable the Copy Link helper's `MenuItem::Action` constructor
///   stores beside the handler (`lea reg, [vtable]; mov [out + on_click + 8], reg`), in the helper
///   or a callee up to two calls down, of a closure vtable's shape.
pub fn rows_steps(ix: &Index<'_>, layout: &locate::menu::MenuLayout) -> Found<RowsSteps> {
    let [user, channel, _] = locate::menu::menu_builders(ix)?;
    Ok(RowsSteps {
        user: rows_step(ix, user, layout.size),
        channel: rows_step(ix, channel, layout.size),
        channel_anchor: key_helper(ix, channel, COPY_LINK_KEY)
            .and_then(|helper| handler_vtable(ix, helper, layout.on_click + 8)),
    })
}

/// The one rows step `builder` calls: see [`rows_steps`]. Stable 2.0.101989's user menu moved
/// the pass out of the builder into its one caller, a short wrapper that calls the builder, then
/// collects its records into a `Vec<MenuItem>` and hands that to the pass (`0x14a0587cd`, the
/// same `fn(out, &Vec<MenuItem>)` with the same head): when the builder calls none, the wrapper's
/// callees are searched the same way.
fn rows_step(ix: &Index<'_>, builder: usize, item_size: usize) -> Found<usize> {
    /// The longest wrapper searched (2.0.101989's: `0x212` bytes).
    const WRAPPER_MAX: usize = 0x400;
    let found = rows_steps_called(ix, builder, item_size)?;
    if !found.is_empty() {
        return crate::one("the menu's rows step", &found).map_err(|e| format!("{e} {found:x?}"));
    }
    /// How many calls after the builder's the pass may be, where its caller is no short wrapper:
    /// Canary 2.0.102037 inlines the wrapper into the menu's 0x2695-byte caller, which calls the
    /// builder, the step collecting its records and then the pass.
    const AFTER: usize = 3;
    let caller = ix
        .func(builder)?
        .callers()
        .one("the menu builder's caller")
        .ok();
    let found = match caller {
        Some(wrapper) if wrapper.size() <= WRAPPER_MAX => {
            rows_steps_called(ix, wrapper.start, item_size)?
        }
        Some(caller) => {
            let calls = caller.calls_at();
            let after = calls
                .iter()
                .position(|&(_, callee)| callee == builder)
                .map_or(&[][..], |at| &calls[at + 1..]);
            let near = after.iter().take(AFTER).map(|&(_, callee)| callee);
            rows_steps_among(ix, near.collect(), item_size)
        }
        None => Vec::new(),
    };
    crate::one("the menu's rows step", &found).map_err(|e| format!("{e} {found:x?}"))
}

/// The rows steps `func` calls (see [`rows_steps`]), each once.
fn rows_steps_called(ix: &Index<'_>, builder: usize, item_size: usize) -> Found<Vec<usize>> {
    /// The most calls of the step in one builder (2.0.x's user builder has two exits).
    const CALLED: usize = 2;
    let mut counts = std::collections::HashMap::<usize, usize>::new();
    for callee in ix.func(builder)?.calls() {
        *counts.entry(callee).or_default() += 1;
    }
    let callees = counts
        .into_iter()
        .filter(|&(_, n)| n <= CALLED)
        .map(|(callee, _)| callee)
        .collect();
    Ok(rows_steps_among(ix, callees, item_size))
}

/// The rows steps among `callees` (see [`rows_steps`]).
fn rows_steps_among(ix: &Index<'_>, callees: Vec<usize>, item_size: usize) -> Vec<usize> {
    /// Bytes decoded from a callee's entry.
    const HEAD: usize = 0xc0;
    /// Instructions in which the step reads the Vec's length.
    const READS_LEN: usize = 24;
    let decode = |at: usize| {
        let code = ix.image.read(at, HEAD).unwrap_or_default();
        let mut decoder =
            iced_x86::Decoder::with_ip(64, code, at as u64, iced_x86::DecoderOptions::NONE);
        std::iter::from_fn(move || decoder.can_decode().then(|| decoder.decode()))
            .take_while(|insn| !insn.is_invalid())
            .collect::<Vec<_>>()
    };
    // The Vec is the second argument: `rdx` on Windows, `rsi` on Linux (System V).
    let sysv = ix.isa == (crate::index::Isa::X86_64 { win64: false });
    let vec_arg = if sysv {
        iced_x86::Register::RSI
    } else {
        iced_x86::Register::RDX
    };
    let candidates = callees
        .into_iter()
        .filter_map(|callee| {
            let head = decode(callee);
            // A `jmp rel32` thunk: the step is its target.
            let step = match head.first() {
                Some(insn)
                    if insn.mnemonic() == iced_x86::Mnemonic::Jmp
                        && insn.op0_kind() == iced_x86::OpKind::NearBranch64 =>
                {
                    usize::try_from(insn.near_branch64()).ok()?
                }
                // Linux: a `jmp [rip + slot]` thunk through the GOT.
                Some(insn)
                    if sysv
                        && insn.mnemonic() == iced_x86::Mnemonic::Jmp
                        && insn.is_ip_rel_memory_operand() =>
                {
                    let slot = usize::try_from(insn.ip_rel_memory_address()).ok()?;
                    ix.image.read_usize(slot).filter(|&f| ix.image.is_code(f))?
                }
                _ => callee,
            };
            Some((step, decode(step)))
        })
        .collect::<Vec<_>>();
    // `mov reg, [rdx + 0x10]` (Linux: `rsi`): the length a fresh Vec is made for (the rows step
    // after it multiplies it in place, `imul reg, [rdx + 0x10], size`). The Vec's register first,
    // since on most builds that alone already picks one step out of every callee; a build whose compiler keeps the
    // reference in another register for this particular internal call (2.0.101652's Linux channel
    // builder, `rbx`) falls back to any base, trusting `names_size` alone to tell the read apart
    // from an unrelated one once `rsi` turns up none or more than one. Windows builds keep it in
    // `rdx`: there another base is another function (Stable 2.0.101989 has some beside the step).
    let reads_len = |head: &[iced_x86::Instruction], any_base: bool| {
        head.iter().take(READS_LEN).any(|insn| {
            insn.mnemonic() == iced_x86::Mnemonic::Mov
                && insn.op1_kind() == iced_x86::OpKind::Memory
                && (any_base || insn.memory_base() == vec_arg)
                && insn.memory_displacement64() == 0x10
        })
    };
    let names_size = |head: &[iced_x86::Instruction]| {
        head.iter().any(|insn| {
            (0..insn.op_count()).any(|i| {
                matches!(
                    insn.op_kind(i),
                    iced_x86::OpKind::Immediate32
                        | iced_x86::OpKind::Immediate32to64
                        | iced_x86::OpKind::Immediate8to32
                        | iced_x86::OpKind::Immediate8to64
                ) && usize::try_from(insn.immediate(i)).is_ok_and(|v| v == item_size)
            })
        })
    };
    let pick = |any_base: bool| {
        let mut found = candidates
            .iter()
            .filter(|(_, head)| reads_len(head, any_base) && names_size(head))
            .map(|&(step, _)| step)
            .collect::<Vec<_>>();
        found.sort_unstable();
        found.dedup();
        found
    };
    let strict = pick(false);
    if sysv && strict.len() != 1 {
        pick(true)
    } else {
        strict
    }
}

/// Whether `at` holds a closure's `dyn Fn` vtable: its drop glue, its size and alignment, then its
/// call slots (code). With `no_drop`, one without drop glue too (null: the closure owns nothing).
fn closure_vtable(ix: &Index<'_>, at: usize, no_drop: bool) -> bool {
    const SIZE: usize = 0x1000;
    let word = |i: usize| ix.image.read_usize(at + i * 8);
    let code = |i: usize| word(i).is_some_and(|f| ix.image.is_code(f));
    !ix.image.is_code(at)
        && (code(0) || no_drop && word(0) == Some(0))
        && word(1).is_some_and(|size| size < SIZE)
        && word(2).is_some_and(|align| align.is_power_of_two() && align <= 16)
        && code(3)
}

/// The vtable stored at `field` of a record (not the frame) by `helper` or a callee of it up to
/// two calls down.
fn handler_vtable(ix: &Index<'_>, helper: usize, field: usize) -> Found<usize> {
    const DEPTH: usize = 3;
    let mut seen = std::collections::HashSet::new();
    let mut frontier = vec![helper];
    let mut found = Vec::new();
    for _ in 0..DEPTH {
        let mut next = Vec::new();
        for start in frontier {
            if !seen.insert(start) {
                continue;
            }
            let Ok(func) = ix.func(start) else { continue };
            found.extend(stored_vtables(ix, start, field, false));
            next.extend(func.calls());
        }
        if !found.is_empty() {
            break;
        }
        frontier = next;
    }
    found.sort_unstable();
    found.dedup();
    crate::one("the Copy Link handler's vtable", &found).map_err(|e| format!("{e} {found:x?}"))
}

/// The closure vtables ([`closure_vtable`]) `func` itself stores at `field` of a record (not the frame).
fn stored_vtables(ix: &Index<'_>, func: usize, field: usize, no_drop: bool) -> Vec<usize> {
    let (Ok(func), Ok(field)) = (ix.func(func), isize::try_from(field)) else {
        return Vec::new();
    };
    let frame = [ix.isa.sp(), 5];
    let mut found = Vec::new();
    let mut addr: [Option<usize>; 32] = [None; 32];
    for step in func.steps() {
        if let Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
        } = step.op
            && offset == field
            && !frame.contains(&base)
        {
            // A function's address or another table stored there is something else.
            found.extend(
                addr.get(usize::from(reg))
                    .copied()
                    .flatten()
                    .filter(|&target| closure_vtable(ix, target, no_drop)),
            );
        }
        for (reg, held) in addr.iter_mut().enumerate() {
            if step.writes & (1 << reg) != 0 {
                *held = None;
            }
        }
        if let Op::Addr { reg, target } = step.op
            && let Some(held) = addr.get_mut(usize::from(reg))
        {
            *held = Some(target);
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Discord 2.0.x's server menu functions the loader hooks besides its push sites, each found from
/// the server builder alone ([`server_parts`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerParts {
    /// The id dispatcher a click on one of its records goes to (`server_menu_dispatch`).
    pub dispatch: Found<usize>,
    /// The submenu builder (`server_menu_submenu`).
    pub submenu: Found<usize>,
    /// The record-to-item pass the builder's records are handed to (`server_menu_records`),
    /// `fn(out, records: &mut Vec<Record>, dispatch closure, its vtable, submenu closure, its
    /// vtable)`, which makes each record a `MenuItem`. A build that inlines `Vec::push` into the
    /// builder (Canary 2.0.101441) leaves the loader no push helper: it adds PhoeCord's record to
    /// the Vec here instead.
    pub records: Found<usize>,
}

/// The id dispatcher, the submenu builder and the record-to-item pass of the 2.0.x server menu.
///
/// - dispatch: the one other loader of `mark-guild-read` (2.0.101321), else the one loader of
///   `guild-notify-` (the prefix of the notification submenu's own ids, 2.0.101441, where the
///   dispatcher matches whole ids by their bytes);
/// - records: the call right after the builder's in the builder's one caller that takes the
///   dispatch closure's vtable as its fourth argument and the submenu closure's as its sixth
///   ([`VtableArgs`]); the record size it multiplies the length by (`imul reg, [records + 0x10],
///   size`) is a constant of the builder too;
/// - submenu: the other loader of `guild-notifications` (2.0.101321), else what the submenu
///   closure's call slot (vtable `+0x20`) calls last.
pub fn server_parts(ix: &Index<'_>) -> Found<ServerParts> {
    let [_, _, builder] = locate::menu::menu_builders(ix)?;
    let dispatch = server_dispatcher(ix, builder).or_else(|first| {
        let found = loaders_of(ix, SERVER_DISPATCH_PREFIX, &[builder]);
        crate::one("server menu id dispatcher", &found)
            .map_err(|second| format!("{first}; by {:?}: {second}", "guild-notify-"))
    });
    let handed = server_handoff(ix, builder);
    let records = handed.clone().map(|h| h.records);
    let submenu = match &dispatch {
        Ok(d) => server_submenu(ix, builder, *d),
        Err(e) => Err(e.clone()),
    }
    .or_else(|first| {
        let h = handed.clone()?;
        closure_callee(ix, h.submenu_vtable)
            .map_err(|second| format!("{first}; by the submenu closure: {second}"))
    });
    Ok(ServerParts {
        dispatch,
        submenu,
        records,
    })
}

/// The prefix of the notification submenu's own element ids, which only the server menu's id
/// dispatcher compares with.
const SERVER_DISPATCH_PREFIX: &[u8] = b"guild-notify-";
/// Where a closure vtable keeps its call slot (`drop`, size, alignment, then the `Fn` slots; the
/// server menu's submenu closure is called through `+0x20` on 2.0.101321 and 2.0.101441).
const CLOSURE_CALL_SLOT: usize = 0x20;

/// Where the record pass `fn(out, records, dispatch closure, its vtable, submenu closure, its
/// vtable)` takes the two vtables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VtableArgs {
    dispatch: u8,
    submenu: SubmenuArg,
}

/// The sixth argument: a register on System V, a slot of the caller's frame on Win64.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmenuArg {
    Reg(u8),
    Stack(isize),
}

impl VtableArgs {
    const fn of(isa: crate::index::Isa) -> Option<VtableArgs> {
        match isa {
            crate::index::Isa::X86_64 { win64: true } => Some(VtableArgs {
                dispatch: 9,
                submenu: SubmenuArg::Stack(0x28),
            }),
            crate::index::Isa::X86_64 { win64: false } => Some(VtableArgs {
                dispatch: 1,
                submenu: SubmenuArg::Reg(9),
            }),
            _ => None,
        }
    }
}

/// The functions other than `but` that load one of the copies of `text`.
fn loaders_of(ix: &Index<'_>, text: &[u8], but: &[usize]) -> Vec<usize> {
    let mut found = ix
        .text(text)
        .into_iter()
        .flat_map(|hit| {
            ix.loaders(hit..hit + 1)
                .iter()
                .map(|f| f.start)
                .collect::<Vec<_>>()
        })
        .filter(|start| !but.contains(start))
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    found
}

/// What the server builder's caller hands the builder's records to.
#[derive(Debug, Clone, Copy)]
struct Handoff {
    records: usize,
    submenu_vtable: usize,
}

/// [`ServerParts::records`] and the submenu closure's vtable it is handed.
fn server_handoff(ix: &Index<'_>, builder: usize) -> Found<Handoff> {
    const REACH: usize = 40;
    let caller = ix.func(builder)?.callers().one("server builder caller")?;
    let steps = caller.steps();
    let at = steps
        .iter()
        .position(|step| step.op == Op::Call(builder))
        .ok_or("the server builder's caller does not call it directly")?;
    let sp = ix.isa.sp();
    let args = VtableArgs::of(ix.isa).ok_or("the record pass is read on x86-64 only")?;
    let mut addr: [Option<usize>; 16] = [None; 16];
    let (mut dispatch_vt, mut submenu_vt) = (None, None);
    for step in steps[at + 1..].iter().take(REACH) {
        match step.op {
            Op::Addr { reg, target } if usize::from(reg) < addr.len() => {
                addr[usize::from(reg)] = Some(target);
                if reg == args.dispatch {
                    dispatch_vt = Some(target);
                }
                if SubmenuArg::Reg(reg) == args.submenu {
                    submenu_vt = Some(target);
                }
            }
            Op::Store {
                value: Value::Reg(reg),
                base,
                offset,
                size: 8,
            } if base == sp && SubmenuArg::Stack(offset) == args.submenu => {
                submenu_vt = addr.get(usize::from(reg)).copied().flatten()
            }
            Op::Call(records) => {
                if let (Some(_), Some(submenu_vtable)) = (dispatch_vt, submenu_vt) {
                    record_pass_size(ix, records, builder)?;
                    return Ok(Handoff {
                        records,
                        submenu_vtable,
                    });
                }
                dispatch_vt = None;
                submenu_vt = None;
            }
            _ => {}
        }
    }
    Err("no call after the server builder takes two closure vtables".into())
}

/// The record size the pass at `records` multiplies its Vec's length by, when the server builder
/// at `builder` names the same size (its record copies).
fn record_pass_size(ix: &Index<'_>, records: usize, builder: usize) -> Found<usize> {
    const PROLOGUE: usize = 0x60;
    let code = ix
        .image
        .read(records, PROLOGUE)
        .ok_or("the record pass is not readable")?;
    let vec = match ix.isa {
        crate::index::Isa::X86_64 { win64: true } => iced_x86::Register::RDX,
        _ => iced_x86::Register::RSI,
    };
    let size = crate::x86::vec_stride(code, vec)
        .ok_or("the record pass multiplies no Vec length by a record size")?;
    let named = ix
        .func(builder)?
        .steps()
        .iter()
        .any(|step| matches!(step.op, Op::Imm { value, .. } if value == size as u64));
    if named {
        Ok(size)
    } else {
        Err(format!(
            "the record pass's records are {size:#x} bytes, a size the server builder does not name"
        ))
    }
}

/// What the call slot of the closure vtable at `vtable` calls last.
fn closure_callee(ix: &Index<'_>, vtable: usize) -> Found<usize> {
    let slot = ix
        .image
        .read_usize(vtable + CLOSURE_CALL_SLOT)
        .ok_or("the closure vtable is not readable")?;
    let func = ix.func(slot)?;
    // Linux 2.0.101652 leaves the slot with a tail jump to the function.
    if let Some(Op::Jump(target)) = func.steps().last().map(|step| step.op)
        && !(func.start..func.end).contains(&target)
    {
        return Ok(target);
    }
    func.calls()
        .last()
        .copied()
        .ok_or_else(|| format!("the closure's call slot {slot:#x} calls nothing"))
}

/// The user menu's builder names itself after the place it is opened from; this one is loaded
/// right before its entries are asked for (`DMUserContextMenu`).
const USER_MENU_NAME: &[u8] = b"DMUserContextMenu";
/// The translation key of the server menu's "Mark As Read", its anchor.
const MARK_AS_READ: &[u8] = b"MARK_AS_READ";
/// The translation key of the channel menu's "Copy Link", built in a helper of its own.
const COPY_LINK_KEY: &[u8] = b"COPY_LINK";
/// How many steps past the anchor's builder call or key the push may come.
const ANCHOR_REACH: usize = 48;

/// One target menu's hook sites, as the loader's table names them (`<menu>_menu_push`,
/// `<menu>_menu_after_anchor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TargetMenuSites {
    /// The append helper (`Vec::<Item>::push`) the builder calls most.
    pub push: usize,
    /// The return address of the call that appends the anchor entry.
    pub after_anchor: usize,
}

/// The user, channel and server menus' sites, each on its own. A menu whose records are not the
/// message menu's size (`item_size`) misses: the loader appends records of that size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetMenuFound {
    pub user: Found<TargetMenuSites>,
    pub channel: Found<TargetMenuSites>,
    pub server: Found<TargetMenuSites>,
    /// Where the channel menu's "Copy Link" closure keeps the channel id (`ClosureIds::channel`).
    pub channel_closure: Found<usize>,
    /// Discord 2.0.x's server menu id dispatcher (`server_menu_dispatch`), which a click on one
    /// of its entries goes to by the entry's element id.
    pub server_dispatch: Found<usize>,
}

/// Discord 2.0.x's server menu record size and where its item constructor writes the element id
/// and the label (`hooks::context_menu`'s `RecordShape::SERVER_2_0`).
const SERVER_RECORD: usize = 0x488;
const SERVER_ID_AT: u64 = 0x1a0;
const SERVER_LABEL_AT: u64 = 0x1b8;
/// The element id of the server menu's "Mark As Read" on 2.0.x.
const SERVER_ANCHOR_ID: &[u8] = b"mark-guild-read";
/// The byte the server builder stores right after building a submenu record ("Mute Server",
/// "Notification Settings", "Server Settings" on 2.0.101321): whether the row is clickable too
/// (`hooks::context_menu`'s `SERVER_SUBMENU_CLICK`). Only a submenu record gets that store, so it
/// marks "Notification Settings" in the builder.
const SERVER_SUBMENU_AT: isize = 0x47b;
/// The element id of the server menu's "Notification Settings", a submenu.
const SERVER_SUBMENU_ID: &[u8] = b"guild-notifications";

/// Whether the server builder's item constructor (the call right after it loads
/// `mark-guild-read`) writes the element id at [`SERVER_ID_AT`] and the label at
/// [`SERVER_LABEL_AT`] of the record it builds.
fn server_record(ix: &Index<'_>, builder: usize) -> Found<()> {
    const REACH: usize = 8;
    let arm64 = matches!(ix.isa, crate::index::Isa::Aarch64);
    let ids = ix.text(SERVER_ANCHOR_ID);
    // Flattened on arm64, where the arguments are set in outlined stubs before the call.
    let func = ix.func(builder)?;
    let steps = if arm64 {
        func.flat_steps()
    } else {
        func.steps()
    };
    let at = steps
        .iter()
        .position(|step| matches!(step.op, Op::Addr { target, .. } if ids.contains(&target)))
        .ok_or("the server builder loads no mark-guild-read")?;
    let constructor = steps[at + 1..]
        .iter()
        .take(REACH)
        .find_map(|step| match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
        })
        .ok_or("no item constructor after mark-guild-read")?;
    if arm64 {
        let written = arm64_record_writes(ix, constructor);
        return if written.contains(&(SERVER_ID_AT as usize))
            && written.contains(&(SERVER_LABEL_AT as usize))
        {
            Ok(())
        } else {
            Err(format!(
                "the server item constructor {constructor:#x} writes no id at {SERVER_ID_AT:#x} and label at {SERVER_LABEL_AT:#x}"
            ))
        };
    }
    let func = ix.func(constructor)?;
    let code = ix
        .image
        .read(func.start, func.size())
        .ok_or("the item constructor is not readable")?;
    let mut decoder =
        iced_x86::Decoder::with_ip(64, code, func.start as u64, iced_x86::DecoderOptions::NONE);
    let (mut id, mut label) = (false, false);
    while decoder.can_decode() {
        let insn = decoder.decode();
        if insn.op0_kind() == iced_x86::OpKind::Memory
            && insn.memory_base() != iced_x86::Register::RSP
            && insn.memory_base() != iced_x86::Register::RBP
        {
            id |= insn.memory_displacement64() == SERVER_ID_AT;
            label |= insn.memory_displacement64() == SERVER_LABEL_AT;
        }
    }
    if id && label {
        Ok(())
    } else {
        Err(format!(
            "the server item constructor {constructor:#x} writes no id at {SERVER_ID_AT:#x} and label at {SERVER_LABEL_AT:#x}"
        ))
    }
}

/// The record offsets the arm64 code at `start` and the functions it calls (two calls deep, the
/// 2.0.101321 constructor writing the record in an outlined stub of its own) write or point past:
/// `str` of an x or q register at `[xN, #off]` and `add xM, xN, #off`, `xN` not `sp` or `x29`.
/// Each function is read from its start to its first `ret` or unconditional `b`.
fn arm64_record_writes(ix: &Index<'_>, start: usize) -> Vec<usize> {
    const WORDS: usize = 96;
    const DEPTH: usize = 2;
    let mut found = Vec::new();
    let mut todo = vec![(start, 0)];
    let mut seen = Vec::new();
    while let Some((at, depth)) = todo.pop() {
        if seen.contains(&at) {
            continue;
        }
        seen.push(at);
        let Some(code) = ix.image.read(at, WORDS * 4) else {
            continue;
        };
        for (i, word) in code.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*word);
            let pc = at + i * 4;
            let rn = (word >> 5) & 0x1f;
            let imm12 = ((word >> 10) & 0xfff) as usize;
            let own = rn != 31 && rn != 29;
            match word {
                // str xT, [xN, #imm12 * 8]
                w if w & 0xffc0_0000 == 0xf900_0000 && own => found.push(imm12 * 8),
                // str qT, [xN, #imm12 * 16]
                w if w & 0xffc0_0000 == 0x3d80_0000 && own => found.push(imm12 * 16),
                // add xD, xN, #imm12 (no shift)
                w if w & 0xffc0_0000 == 0x9100_0000 && own => found.push(imm12),
                // bl
                w if w & 0xfc00_0000 == 0x9400_0000 && depth < DEPTH => {
                    let off = (((w & 0x03ff_ffff) << 6) as i32 >> 4) as isize;
                    if let Some(target) = pc.checked_add_signed(off) {
                        todo.push((target, depth + 1));
                    }
                }
                // ret, b
                w if w == 0xd65f_03c0 || w & 0xfc00_0000 == 0x1400_0000 => break,
                _ => {}
            }
        }
    }
    found
}

/// The server menu's id dispatcher: the one function other than the builder that loads
/// `mark-guild-read` (it compares the chosen element id with each of the menu's).
fn server_dispatcher(ix: &Index<'_>, builder: usize) -> Found<usize> {
    crate::one(
        "server menu id dispatcher",
        &loaders_of(ix, SERVER_ANCHOR_ID, &[builder]),
    )
}

/// The server menu's submenu builder, `fn(out: &mut Vec<Item>, _, _, id_ptr, id_len)`: the one
/// function other than the builder and the dispatcher that loads `guild-notifications` (it
/// compares the id of the record whose submenu opens with each of the menu's submenus). Taken
/// only when the builder flags that record at [`SERVER_SUBMENU_AT`] right after building it.
fn server_submenu(ix: &Index<'_>, builder: usize, dispatcher: usize) -> Found<usize> {
    const REACH: usize = 16;
    let ids = ix.text(SERVER_SUBMENU_ID);
    let steps = ix.func(builder)?.steps();
    let (at, id) = steps
        .iter()
        .enumerate()
        .find_map(|(at, step)| match step.op {
            Op::Addr { target, .. } if ids.contains(&target) => Some((at, target)),
            _ => None,
        })
        .ok_or("the server builder loads no guild-notifications")?;
    let flagged = steps[at + 1..].iter().take(REACH).any(|step| {
        matches!(
            step.op,
            Op::Store {
                offset: SERVER_SUBMENU_AT,
                size: 1,
                ..
            }
        )
    });
    if !flagged {
        return Err(format!(
            "the server builder sets no submenu flag at {SERVER_SUBMENU_AT:#x} after guild-notifications"
        ));
    }
    // The id the builder itself loads: the string has other copies elsewhere.
    let mut found = ix
        .loaders(id..id + 1)
        .iter()
        .map(|f| f.start)
        .filter(|&start| start != builder && start != dispatcher)
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    // Linux 2.0.101321 (3.4.4): three more functions elsewhere load the same copy of the string
    // (other views' notification settings); the submenu builder is compiled next to the menu's
    // builder and dispatcher (0x1020e99a, the dispatcher at 0x1020ce8b).
    if found.len() > 1 {
        const NEAR: usize = 0x1_0000;
        let near: Vec<usize> = found
            .iter()
            .copied()
            .filter(|&f| f.abs_diff(dispatcher) < NEAR || f.abs_diff(builder) < NEAR)
            .collect();
        if near.len() == 1 {
            found = near;
        }
    }
    crate::one("server menu submenu builder", &found).map_err(|e| {
        let at: Vec<String> = found.iter().map(|f| format!("{f:#x}")).collect();
        format!("{e} ({})", at.join(", "))
    })
}

/// Decodes [`TargetMenuFound`] from the builders [`locate::menu::menu_builders`] finds.
///
/// - push: the callee the builder calls most that copies one record (`rep movsb` of a constant
///   length), that length being the record size;
/// - server anchor: the first push after the load of `MARK_AS_READ`;
/// - channel anchor: the push after the builder's last call of the helper that loads `COPY_LINK`
///   (the builder has a branch per channel kind; 0.1.0.2498's table takes the last);
/// - user anchor: the user menu's entries come from a callback and are added by two `Vec::extend`
///   calls after `DMUserContextMenu`; "Block" is the second (the loader hooks that extend).
pub fn target_menu_sites(ix: &Index<'_>, item_size: usize) -> Found<TargetMenuFound> {
    let [user, channel, server] = locate::menu::menu_builders(ix)?;
    let channel_helper = key_helper(ix, channel, COPY_LINK_KEY);
    // Discord 2.0.x's server menu records: taken only with their shape checked and their click
    // dispatcher found, which the loader needs for them.
    let server_dispatch = server_dispatcher(ix, server);
    let server_sizes = match (&server_dispatch, server_record(ix, server)) {
        (Ok(_), Ok(())) => vec![item_size, SERVER_RECORD],
        _ => vec![item_size],
    };
    Ok(TargetMenuFound {
        server_dispatch,
        user: sites(ix, user, item_size, |func, _| user_anchor(ix, func)),
        channel: sites(ix, channel, item_size, |func, push| {
            let helper = channel_helper.clone()?;
            let steps = func.flat_returns();
            let last = steps
                .iter()
                .rposition(|(step, _)| step.op == Op::Call(helper))
                .ok_or("the channel builder does not call its Copy Link helper")?;
            push_after(&steps, last, push)
        }),
        server: sites_of(ix, server, &server_sizes, |func, push| {
            let keys = ix.text(MARK_AS_READ);
            let steps = func.flat_returns();
            let at = steps
                .iter()
                .position(
                    |(step, _)| matches!(step.op, Op::Addr { target, .. } if keys.contains(&target)),
                )
                .ok_or("the server builder loads no MARK_AS_READ")?;
            push_after(&steps, at, push)
        }),
        channel_closure: channel_helper.and_then(|helper| closure_slot(ix, helper)),
    })
}

/// The builder's push and anchor, the anchor from `anchor(builder, push)`.
fn sites(
    ix: &Index<'_>,
    builder: usize,
    item_size: usize,
    anchor: impl FnOnce(&Func<'_>, usize) -> Found<usize>,
) -> Found<TargetMenuSites> {
    sites_of(ix, builder, &[item_size], anchor)
}

/// [`sites`] for a menu whose records may be any of `sizes` (the first the message menu's).
fn sites_of(
    ix: &Index<'_>,
    builder: usize,
    sizes: &[usize],
    anchor: impl FnOnce(&Func<'_>, usize) -> Found<usize>,
) -> Found<TargetMenuSites> {
    let func = ix.func(builder)?;
    let (push, size) = push_helper(ix, &func)?;
    if !sizes.contains(&size) {
        return Err(format!(
            "its records are {size:#x} bytes, the message menu's {:#x}",
            sizes[0]
        ));
    }
    Ok(TargetMenuSites {
        push,
        after_anchor: anchor(&func, push)?,
    })
}

/// The callee `builder` calls most that copies one record, and the record's size.
fn push_helper(ix: &Index<'_>, builder: &Func<'_>) -> Found<(usize, usize)> {
    let mut counts = std::collections::HashMap::<usize, usize>::new();
    for callee in builder.calls() {
        *counts.entry(callee).or_default() += 1;
    }
    let mut ranked = counts.into_iter().collect::<Vec<_>>();
    ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    ranked
        .into_iter()
        .find_map(|(callee, _)| record_copy(ix, callee).map(|size| (callee, size)))
        .ok_or_else(|| "no callee of the builder copies a record".to_owned())
}

/// The constant length of the one `rep movsb` in the small function at `start`; on arm64 the
/// one `memcpy` of a constant length its flattened steps reach (2.0.101321 copies the record
/// through an outlined `mov x2, #0x210; b memcpy`).
fn record_copy(ix: &Index<'_>, start: usize) -> Option<usize> {
    const SMALL: usize = 0x100;
    const RCX: u8 = 1;
    let func = ix.func(start).ok().filter(|func| func.size() <= SMALL)?;
    if matches!(ix.isa, crate::index::Isa::Aarch64) {
        let steps = func.flat_steps();
        let regs = locate::regs_of(ix, &steps);
        let copies = locate::copies(ix, &steps, &regs);
        return match copies[..] {
            [ref one] => Some(one.len),
            _ => None,
        };
    }
    let steps = func.steps();
    let at = steps.iter().position(|step| locate::rep_movsb(ix, step))?;
    steps[..at].iter().rev().find_map(|step| match step.op {
        Op::Imm { reg: RCX, value } => usize::try_from(value).ok(),
        _ => None,
    })
}

/// The return address of the first call of `push` within [`ANCHOR_REACH`] steps after `at`, of
/// flattened steps with their return addresses ([`crate::index::Func::flat_returns`]: an arm64
/// key getter or outlined stub is inlined, and a push that is a stub's tail returns after the
/// builder's call of the stub).
fn push_after(steps: &[(Step, usize)], at: usize, push: usize) -> Found<usize> {
    steps[at + 1..]
        .iter()
        .take(ANCHOR_REACH)
        .find(|(step, _)| step.op == Op::Call(push))
        .map(|&(_, after)| after)
        .ok_or_else(|| format!("no push within {ANCHOR_REACH} steps"))
}

/// Whether `step` is a call through memory or a register (2.0.x calls the callback through a
/// pointer in `.data`, which the index may already resolve to its target): an x86 `call` that is
/// not `rel32`, an arm64 `blr`.
fn indirect_call(ix: &Index<'_>, step: &Step) -> bool {
    if let Native::Arm64(insn) = step.native {
        return matches!(insn, crate::arm64::Insn::Blr { .. });
    }
    matches!(step.native, Native::X86(iced_x86::Mnemonic::Call))
        && ix
            .image
            .read(step.at, usize::from(step.len))
            .is_some_and(|code| {
                let insn =
                    iced_x86::Decoder::new(64, code, iced_x86::DecoderOptions::NONE).decode();
                insn.op0_kind() != iced_x86::OpKind::NearBranch64
            })
}

/// The return address of the second direct call that follows an indirect call (the entries
/// callback) after the user menu's name is loaded.
fn user_anchor(ix: &Index<'_>, builder: &Func<'_>) -> Found<usize> {
    const BLOCK: usize = 160;
    let names = ix.text(USER_MENU_NAME);
    let steps = builder.flat_returns();
    let at = steps
        .iter()
        .position(|(step, _)| matches!(step.op, Op::Addr { target, .. } if names.contains(&target)))
        .ok_or("the user builder loads no DMUserContextMenu")?;
    let mut after_callback = false;
    let mut extends = Vec::new();
    for (step, after) in steps[at + 1..].iter().take(BLOCK) {
        if indirect_call(ix, step) {
            after_callback = true;
        } else if let Op::Call(_) = step.op
            && after_callback
        {
            extends.push(*after);
            after_callback = false;
        }
    }
    extends
        .get(1)
        .copied()
        .ok_or_else(|| format!("{} extends after the user menu's callback", extends.len()))
}

/// The one callee of `builder` that loads the translation key `key`.
fn key_helper(ix: &Index<'_>, builder: usize, key: &[u8]) -> Found<usize> {
    let keys = ix.text(key);
    let mut found = ix
        .func(builder)?
        .calls()
        .into_iter()
        .filter(|&callee| {
            // Flattened: arm64 loads the key in a getter of its own, inlined here.
            ix.func(callee).is_ok_and(|func| {
                func.flat_steps().iter().any(
                    |step| matches!(step.op, Op::Addr { target, .. } if keys.contains(&target)),
                )
            })
        })
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    crate::one(
        &format!("helper loading {}", String::from_utf8_lossy(key)),
        &found,
    )
}

/// Where the Copy Link helper stores its channel id (its second argument) in the closure it
/// builds: `mov [env + slot], id`, `env` not the frame.
fn closure_slot(ix: &Index<'_>, helper: usize) -> Found<usize> {
    let id = ix.isa.arg(1).ok_or("no second argument register")?;
    let steps = ix.func(helper)?.steps();
    let mut holds: u32 = 1 << id;
    let frame = [ix.isa.sp(), 5];
    let mut slots = Vec::new();
    for step in &steps {
        if let Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
        } = step.op
            && holds & 1 << value != 0
            && !frame.contains(&base)
        {
            slots.extend(usize::try_from(offset).ok());
        }
        let moved = match step.op {
            Op::Move { dst, src } if holds & 1 << src != 0 => Some(dst),
            _ => None,
        };
        holds &= !step.writes;
        if let Some(dst) = moved {
            holds |= 1 << dst;
        }
    }
    slots.sort_unstable();
    slots.dedup();
    crate::one("Copy Link closure's channel slot", &slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Format;
    use crate::index::Isa;
    use crate::index::test_image::{BASE, image};

    /// [`rows_steps_among`] two functions, each `mov rax, [base + 10h]; imul rax, rax, 38h; ret`
    /// with the ModRM byte of its base.
    fn steps(win64: bool, bases: [u8; 2]) -> Vec<usize> {
        const ITEM: usize = 0x38;
        let mut code = vec![0xcc; 0x200];
        for (n, base) in bases.into_iter().enumerate() {
            let step = [0x48, 0x8b, base, 0x10, 0x48, 0x6b, 0xc0, ITEM as u8, 0xc3];
            code[n * 0x100..][..step.len()].copy_from_slice(&step);
        }
        let image = image(Format::Elf, code);
        let ix = Index::new(&image, Isa::X86_64 { win64 });
        rows_steps_among(&ix, vec![BASE, BASE + 0x100], ITEM)
    }

    #[test]
    fn another_base_is_the_rows_step_only_on_linux() {
        const RBX: u8 = 0x43;
        const RDX: u8 = 0x42;
        const RSI: u8 = 0x46;
        assert_eq!(steps(true, [RBX, RDX]), [BASE + 0x100]);
        assert_eq!(steps(false, [RBX, RSI]), [BASE + 0x100]);
        // No step keeps the Vec's register: Linux takes the other base, Windows takes none.
        assert_eq!(steps(true, [RBX, RBX]), [0usize; 0]);
        assert_eq!(steps(false, [RBX, RBX]), [BASE, BASE + 0x100]);
        // Two that do stay two, for the caller to refuse.
        assert_eq!(steps(true, [RDX, RDX]), [BASE, BASE + 0x100]);
    }
}
