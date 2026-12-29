//! Message headers, where `phoenix.ui.addMessageHeaderDecoration` draws.
//!
//! Headers are Discord's own node trees. Each display mode's row builder loads
//! the `header-app-tag-` element id template and adds the author's name with
//! one `child_node(node, child)` call, itself or in a helper only it calls,
//! passing what a producer only the builders call returned. Decorations are
//! drawn as Discord's node SVG leaves.

use crate::arm64::Insn;

use crate::{
    Found,
    index::{
        Index, Isa, Native, Op, Reg, Step, Value,
        flow::{self, Regs, Val},
    },
    locate::{Func, clears, regs_of, rows},
    one, only,
};

/// The app tag's element id template, loaded by every header row builder.
const HEADER_APP_TAG: &[u8] = b"\x0fheader-app-tag-\xc0\x00";
/// The most header row builders a build has had.
pub const MAX_HEADER_BUILDERS: usize = 3;
/// A bundled icon drawn as a node SVG leaf.
const NODE_SVG: &[u8] = b"features_ui/partner.svg";
/// How many steps before the template its id argument is stored.
const ID_REACH: usize = 8;
/// How many steps after `svg_new` the leaf is pushed.
const PUSH_REACH: usize = 24;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageHeader {
    /// The calls adding the name, one per display mode.
    pub sites: Vec<HeaderSite>,
    /// `child_node(node, child) -> node`, adding a node as a child.
    pub child_node: usize,
    /// The node SVG leaf; a miss leaves the header's text and name usable.
    pub svg: Found<NodeSvg>,
}

impl MessageHeader {
    /// The name producer the most display modes share.
    #[must_use]
    pub fn shared_producer(&self) -> Option<usize> {
        let users = |producer: usize| {
            self.sites
                .iter()
                .filter(|site| site.producer == producer)
                .count()
        };
        self.sites
            .iter()
            .map(|site| site.producer)
            .max_by_key(|&producer| users(producer))
    }
}

/// A `child_node` call adding the name wrapper to a header row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeaderSite {
    pub site: usize,
    /// The row builder making the call, itself or through a helper.
    pub builder: usize,
    /// The function whose result is the name wrapper.
    pub producer: usize,
    /// The message id sits at this offset from the frame at the call: `rbp` on
    /// Win64, the stack pointer elsewhere.
    pub slot: usize,
}

/// Discord's node SVG leaf, drawn from an asset path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeSvg {
    /// `svg_new(out, path ptr, path len, size: f32)`.
    pub new: usize,
    /// `push_svg(node, &leaf) -> node`, moving the leaf into a boxed child.
    pub push: usize,
    /// The leaf's color tag (`1` when set); the packed color follows it.
    pub color: usize,
    /// The leaf's size, which `push_svg` copies.
    pub size: usize,
}

/// The register frame slots are addressed from.
const fn frame_reg(isa: Isa) -> Reg {
    match isa {
        Isa::X86_64 { win64: true } => 5,
        _ => isa.sp(),
    }
}

/// Locates [`MessageHeader`].
pub fn message_header(ix: &Index<'_>) -> Found<MessageHeader> {
    ix.memo("message_header", || message_header_now(ix))
}

fn message_header_now(ix: &Index<'_>) -> Found<MessageHeader> {
    // `ix.literal_bases`, not `ix.text`: the compiler can pack this template right after another
    // literal's own start, so nothing loads its own address directly, only that earlier one's
    // (seen live on Canary 2.0.101441, where `ix.text` alone finds a loader for neither).
    let anchor = one("header-app-tag template", &ix.literal_bases(HEADER_APP_TAG))?;
    let builders = ix.flat_loaders(anchor..anchor + 1);
    if !(2..=MAX_HEADER_BUILDERS).contains(&builders.len()) {
        return Err(format!(
            "the app tag template is loaded by {} functions",
            builders.len()
        ));
    }
    let starts = builders.iter().map(|func| func.start).collect::<Vec<_>>();
    let flat = builders
        .iter()
        .map(|func| (func.start, func.flat_steps()))
        .collect::<Vec<_>>();

    let child_nodes = flat
        .iter()
        .flat_map(|(_, steps)| steps)
        .filter_map(|step| match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
        })
        .filter(|&callee| is_child_node(ix, callee))
        .collect::<Vec<_>>();
    let child_node = only(child_nodes, "header child_node")?;

    let sites = flat
        .iter()
        .map(|(builder, steps)| name_site(ix, *builder, steps, &starts, child_node, anchor))
        .collect::<Found<Vec<_>>>()?;
    Ok(MessageHeader {
        sites,
        child_node,
        svg: node_svg(ix, child_node),
    })
}

/// Whether `func` wraps its second argument as a node child: a zero tag and
/// the handle 8 bytes after it, both on the stack.
pub(super) fn is_child_node(ix: &Index<'_>, func: usize) -> bool {
    // 16, not 8: since Canary 2.0.101441 the wrapper has a frame (`push rbp`, `lea rbp`, the
    // `-2` unwind marker) and builds its argument through a second pointer, so the tag and the
    // handle are stored at its 11th and 12th steps.
    const HEAD: usize = 16;
    let Some(child) = ix.isa.arg(1) else {
        return false;
    };
    let Ok(func) = ix.func(func) else {
        return false;
    };
    let steps = func.head(HEAD);
    let regs = regs_of(ix, &steps);
    let stack = |at: usize, base: Reg| match regs[at][usize::from(base)] {
        Val::Stack(sp) => Some(sp),
        _ => None,
    };
    let mut tags = Vec::new();
    let mut handles = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let (value, base, offset, size) = if let Op::Store {
            value,
            base,
            offset,
            size,
        } = step.op
        {
            (value, base, offset, size)
        } else {
            let Some((base, offset, size)) = clears(ix, step) else {
                continue;
            };
            (Value::Imm(0), base, offset, size)
        };
        let Some(sp) = stack(at, base) else {
            continue;
        };
        if size == 4 && ix.isa.is_zero(value) {
            tags.push(sp + offset);
        } else if size == 8 && value == Value::Reg(child) {
            handles.push(sp + offset);
        }
    }
    tags.iter().any(|tag| handles.contains(&(tag + 8)))
}

/// The nearest call before `steps[at]` whose result `reg` holds there, as
/// `(index, callee)`.
fn feeder(isa: Isa, steps: &[Step], at: usize, reg: Reg) -> Option<(usize, usize)> {
    (0..at)
        .rev()
        .filter(|&from| flow::calls(&steps[from]))
        .find_map(|from| {
            let Op::Call(callee) = steps[from].op else {
                return None;
            };
            carries(isa, &steps[from + 1..], at - from - 1, isa.ret(), reg)
                .then_some((from, callee))
        })
}

/// Whether `reg` holds at `steps[at]` what `entry` held on entry.
fn carries(isa: Isa, steps: &[Step], at: usize, entry: Reg, reg: Reg) -> bool {
    let mut kept = false;
    flow::follow(isa, &steps[..=at], entry, |step, holds| {
        if step.at == steps[at].at {
            kept = holds(reg);
        }
    });
    kept
}

/// Where the frame register points before a step, from the function's entry
/// stack pointer.
fn frame_at(isa: Isa, regs: &Regs) -> Option<isize> {
    match regs[usize::from(frame_reg(isa))] {
        Val::Stack(frame) => Some(frame),
        _ => None,
    }
}

/// The one call, in `steps` (`builder`'s) or a helper only `builder` calls,
/// adding what a producer called only by `builders` returned with
/// `child_node`.
fn name_site(
    ix: &Index<'_>,
    builder: usize,
    steps: &[Step],
    builders: &[usize],
    child_node: usize,
    anchor: usize,
) -> Found<HeaderSite> {
    let isa = ix.isa;
    let (Some(node), Some(child)) = (isa.arg(0), isa.arg(1)) else {
        return Err("no argument registers".to_owned());
    };
    // How many builders call `producer`, when only builders do.
    let only_builders = |producer: usize| {
        ix.func(producer)
            .ok()?
            .only_flat_callers(builders)
            .filter(|&callers| callers > 0)
    };
    // `(producer, callers)` for the producer whose result is `child` there. With `wrapped`
    // (the second route, tried only when the first finds no name at all), the result went
    // through one builder method first (`self -> Self`, as Canary 2.0.101441's first builder
    // sets an element id on it), so the producer is what fed that method its `self`.
    let source = |at: usize, wrapped: bool| {
        let (from, producer) = feeder(isa, steps, at, child)?;
        let producer = if wrapped {
            feeder(isa, steps, from, node)?.1
        } else {
            producer
        };
        Some((producer, only_builders(producer)?))
    };
    let regs = regs_of(ix, steps);
    let mut names = Vec::new();
    // The helper route before the direct one, each first strict, then `wrapped`.
    for (through_helper, wrapped) in [(true, false), (true, true), (false, false), (false, true)] {
        if !names.is_empty() {
            break;
        }
        // Each builder hands the name second to a helper only it calls, which styles it and
        // then adds it (every build since 2383); tried first, since a builder can also add
        // another child a builder-only producer made straight (Canary 2.0.101441's first does).
        //
        // An x86-64 call pushes the return address below the caller's stack.
        let pushed = if matches!(isa, Isa::X86_64 { .. }) {
            8
        } else {
            0
        };
        for (at, step) in steps.iter().enumerate() {
            if !through_helper {
                break;
            }
            let Op::Call(helper) = step.op else {
                continue;
            };
            let Ok(helper) = ix.func(helper) else {
                continue;
            };
            if helper.only_flat_callers(&[builder]) != Some(1) {
                continue;
            }
            let Some((producer, users)) = source(at, wrapped) else {
                continue;
            };
            let inner = helper.flat_steps();
            let inner_regs = regs_of(ix, &inner);
            let sp = match regs[at][usize::from(isa.sp())] {
                Val::Stack(sp) => Some(sp - pushed),
                _ => None,
            };
            for (site, call) in inner.iter().enumerate() {
                if call.op != Op::Call(child_node) {
                    continue;
                }
                let adds_name = carries(isa, &inner, site, child, child)
                    || feeder(isa, &inner, site, child)
                        .is_some_and(|(from, _)| carries(isa, &inner, from, child, node));
                if adds_name {
                    let frame = sp
                        .zip(frame_at(isa, &inner_regs[site]))
                        .map(|(sp, at)| sp + at);
                    names.push((*call, producer, users, frame));
                }
            }
        }
        // Before build 2383 the builder added the name itself.
        if !through_helper {
            for (at, step) in steps.iter().enumerate() {
                if step.op != Op::Call(child_node) {
                    continue;
                }
                if let Some((producer, callers)) = source(at, wrapped) {
                    names.push((*step, producer, callers, frame_at(isa, &regs[at])));
                }
            }
        }
    }
    // The display modes share the name's producer, Win64's third builder aside.
    let most = names
        .iter()
        .map(|&(_, _, callers, _)| callers)
        .max()
        .unwrap_or(0);
    names.retain(|&(_, _, callers, _)| callers == most);
    let (call, producer, _, frame) = one("header name add", &names)?;
    if matches!(isa, Isa::X86_64 { .. }) && !rows::hookable(ix, &call) {
        return Err(format!(
            "the header name call at {:#x} cannot be hooked",
            call.at
        ));
    }
    let frame = frame.ok_or("the frame is unknown at the header name call")?;
    let id = id_at(steps, &regs, anchor)?;
    Ok(HeaderSite {
        site: call.at,
        builder,
        producer,
        slot: usize::try_from(id - frame)
            .map_err(|_| format!("header message id below the frame ({id:#x})"))?,
    })
}

/// Where the message id sits from the builder's entry stack pointer: the
/// format argument stored just before the app tag template is loaded holds its
/// address.
fn id_at(steps: &[Step], regs: &[Regs], anchor: usize) -> Found<isize> {
    let template = steps
        .iter()
        .position(|step| matches!(step.op, Op::Addr { target, .. } if target == anchor))
        .ok_or("header app tag load not decoded")?;
    (template.saturating_sub(ID_REACH)..template)
        .rev()
        .find_map(|at| {
            let (reg, ..) = steps[at].op.stored_reg()?;
            match regs[at][usize::from(reg)] {
                Val::Stack(id) => Some(id),
                _ => None,
            }
        })
        .ok_or_else(|| "header message id slot not found".to_owned())
}

/// Locates [`NodeSvg`]: `svg_new` is called right after the bundled icon's path
/// is loaded, and its callers push the leaf, with its color tag set, through
/// `push_svg`, which adds the boxed leaf as `child_node` adds its child.
fn node_svg(ix: &Index<'_>, child_node: usize) -> Found<NodeSvg> {
    /// How many steps after the path load `svg_new` is called.
    const CALL_REACH: usize = 12;
    let news = ix
        .text(NODE_SVG)
        .into_iter()
        .flat_map(|path| ix.loads_of(path..path + 1))
        .filter_map(|(site, _)| {
            let steps = ix.function(site)?.flat_steps();
            let at = steps.iter().position(|step| step.at == site)?;
            steps[at + 1..steps.len().min(at + CALL_REACH)]
                .iter()
                .find_map(|step| match step.op {
                    Op::Call(callee) => Some(callee),
                    _ => None,
                })
        })
        .filter(|&callee| !svg_zeroes(ix, callee).is_empty())
        .collect::<Vec<_>>();
    let new = only(news, "node svg_new")?;

    let mut pushes = ix
        .call_sites(new)
        .into_iter()
        .filter_map(|site| leaf_push(ix, &ix.function(site)?.flat_steps(), site, new))
        .collect::<Vec<_>>();
    pushes.sort_unstable();
    pushes.dedup();
    // Other elements take a leaf too; `push_svg` is the one the node trees
    // `child_node` builds call most.
    let trees = ix.func(child_node)?.flat_callers();
    let score = |outlined: bool| {
        pushes
            .iter()
            .filter_map(|&(push, color)| {
                let size = leaf_size(ix, push, color, outlined).ok()?;
                let shared = ix.func(push).ok()?.flat_callers().and(&trees).len();
                Some((push, color, size, shared))
            })
            .collect::<Vec<_>>()
    };
    let mut scored = score(false);
    // Newer arm64 builds outline the trees' push into a chain of calls, one of
    // which boxes the leaf.
    if scored.iter().all(|&(.., shared)| shared == 0) {
        scored = score(true);
    }
    let most = scored.iter().map(|&(.., shared)| shared).max().unwrap_or(0);
    let common = scored
        .into_iter()
        .filter(|&(.., shared)| shared == most && shared > 0)
        .map(|(push, color, size, _)| (push, color, size))
        .collect::<Vec<_>>();
    let (push, color, size) = one("node SVG leaf push", &common)?;
    if !svg_zeroes(ix, new).contains(&color) || !(4..size.saturating_sub(4)).contains(&color) {
        return Err(format!("node SVG color at {color:#x}"));
    }
    Ok(NodeSvg {
        new,
        push,
        color,
        size,
    })
}

/// The 4-byte fields `func` zeroes in the leaf it returns, if it builds a leaf
/// as `svg_new` does: the return slot kept, then advanced to the path.
fn svg_zeroes(ix: &Index<'_>, func: usize) -> Vec<usize> {
    const HEAD: usize = 24;
    let out = ix.isa.sret();
    let Ok(func) = ix.func(func) else {
        return Vec::new();
    };
    let steps = func.head(HEAD);
    let Some(kept) = steps.iter().find_map(|step| match step.op {
        Op::Move { dst, src } if src == out => Some(dst),
        _ => None,
    }) else {
        return Vec::new();
    };
    let Some(path) = steps.iter().find_map(|step| match step.op {
        Op::Offset { reg, base, offset } if reg == out && base == out && offset >= 8 => {
            Some(offset)
        }
        _ => None,
    }) else {
        return Vec::new();
    };
    steps
        .iter()
        .filter_map(|step| match step.op {
            Op::Store {
                value,
                base,
                offset,
                size: 4,
            } if base == kept && ix.isa.is_zero(value) && (4..path).contains(&offset) => {
                usize::try_from(offset).ok()
            }
            _ => None,
        })
        .collect()
}

/// `(push_svg, color)` after the `svg_new` call at `site` in `steps`: where a
/// `1` was stored in the leaf, and the next call taking a stack address
/// second, the leaf or the copy callers move it to.
fn leaf_push(ix: &Index<'_>, steps: &[Step], site: usize, new: usize) -> Option<(usize, usize)> {
    let isa = ix.isa;
    let leaf_arg = isa.arg(1)?;
    let regs = regs_of(ix, steps);
    let at = steps
        .iter()
        .position(|step| step.at == site && step.op == Op::Call(new))?;
    let Val::Stack(leaf) = regs[at][usize::from(isa.sret())] else {
        return None;
    };
    let mut tag = None;
    for (index, step) in steps.iter().enumerate().skip(at + 1).take(PUSH_REACH) {
        let regs = &regs[index];
        let stack = |base: Reg| match regs[usize::from(base)] {
            Val::Stack(sp) => Some(sp),
            _ => None,
        };
        let is_one = |reg: Reg| regs[usize::from(reg)] == Val::Imm(1);
        match step.op {
            Op::Store {
                value,
                base,
                offset,
                size: 4,
            } if flow::imm_of(value, regs) == Some(1) => {
                tag = stack(base).map(|sp| sp + offset);
            }
            Op::StorePair {
                values,
                base,
                offset,
                size: 4,
            } => {
                if let Some(slot) = values.iter().position(|&reg| is_one(reg)) {
                    tag = stack(base).map(|sp| sp + offset + 4 * slot.cast_signed());
                }
            }
            Op::Call(push) if matches!(regs[usize::from(leaf_arg)], Val::Stack(_)) => {
                return Some((push, usize::try_from(tag? - leaf).ok()?));
            }
            _ => {}
        }
    }
    None
}

/// The leaf's size: `push_svg` boxes it, allocating it with an alignment of 8,
/// itself or in the first function it calls, or in any it calls when
/// `outlined`.
fn leaf_size(ix: &Index<'_>, push: usize, color: usize, outlined: bool) -> Found<usize> {
    let isa = ix.isa;
    let (Some(first), Some(second)) = (isa.arg(0), isa.arg(1)) else {
        return Err("no argument registers".to_owned());
    };
    let push = ix.func(push)?;
    let callees = if outlined {
        push.flat_steps()
            .iter()
            .filter_map(|step| match step.op {
                Op::Call(callee) => ix.func(callee).ok().map(|callee| callee.flat_steps()),
                _ => None,
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let boxes = push.call(0).ok().map(|callee| callee.steps());
    let mut sizes = [Some(push.steps()), boxes]
        .into_iter()
        .flatten()
        .chain(callees)
        .flat_map(|steps| {
            let regs = regs_of(ix, &steps);
            steps
                .iter()
                .zip(&regs)
                .filter_map(|(step, regs)| {
                    if !matches!(step.op, Op::Call(_)) {
                        return None;
                    }
                    let size = match (regs[usize::from(first)], regs[usize::from(second)]) {
                        (Val::Imm(8), Val::Imm(size)) | (Val::Imm(size), Val::Imm(8)) => size,
                        (Val::Imm(size), _) if aligns_by_8(ix, step) => size,
                        _ => return None,
                    };
                    usize::try_from(size)
                        .ok()
                        .filter(|&size| color + 8 <= size && size <= 0x100)
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    sizes.sort_unstable();
    sizes.dedup();
    match sizes[..] {
        [size] => Ok(size),
        [] => Err("node SVG leaf size not found".to_owned()),
        _ => Err(format!("node SVG leaf sizes {sizes:#x?}")),
    }
}

/// Whether `call` goes to an allocator that takes only the size, which 2.0.3
/// uses: a short function that passes alignment 8 to its failure path.
fn aligns_by_8(ix: &Index<'_>, call: &Step) -> bool {
    const SHORT: usize = 0x40;
    let (Op::Call(callee), Some(first)) = (call.op, ix.isa.arg(0)) else {
        return false;
    };
    let Some(callee) = ix.func(callee).ok().filter(|callee| callee.size() <= SHORT) else {
        return false;
    };
    let steps = callee.steps();
    steps.iter().zip(&regs_of(ix, &steps)).any(|(step, regs)| {
        matches!(step.op, Op::Call(_)) && regs[usize::from(first)] == Val::Imm(8)
    })
}

/// Discord's node text: a node of its own, colored, holding a text child.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct NodeText {
    /// `node_new() -> node`, taking nothing.
    pub new: usize,
    /// `text_color(node, rgba: u32) -> node`, `0xRRGGBBAA` as GPUI's `rgba`.
    pub color: usize,
    /// `push_text(node, &text) -> node`, moving a 24-byte `SmolStr` in.
    pub push: usize,
}

/// The typography of the author's name in message headers.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NameStyle {
    /// `typography(node, style: u32) -> node`, setting the font, size, weight
    /// and line height of Discord's text style `style`.
    pub typography: usize,
    /// The name's text style, before a setting adds to it for bolder names.
    pub style: u32,
    /// `scale(px: f32) -> f32`, applying Discord's zoom to a size; where that is inlined
    /// (Canary 2.0.101441), the call reading the zoom factor the height is multiplied by.
    pub scale: usize,
    /// `line_height(node, px: f32) -> node`.
    pub line_height: usize,
    /// The name's line height before `scale`, in px.
    pub height: f32,
}

/// The header name producers taking the name's color, an `Option<Hsla>` by pointer: a `u32` tag,
/// then four `f32`s.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NameColor {
    pub producers: Vec<usize>,
    /// Which argument the color is, from 0: the fourth, or the third since Canary 2.0.102263,
    /// which hands the name over as one pointer, not as a pointer and a length.
    pub arg: usize,
}

/// Locates [`NameColor`]: the producers that read the tag at the start of
/// what their fourth argument points to, or else their third.
pub fn name_color(ix: &Index<'_>, header: &MessageHeader) -> Found<NameColor> {
    [3, 2]
        .into_iter()
        .map(|arg| (arg, color_producers(ix, header, arg)))
        .find(|(_, producers)| !producers.is_empty())
        .map(|(arg, producers)| NameColor { producers, arg })
        .ok_or_else(|| "no header name producer reads a color tag".into())
}

/// The header name producers taking the color as argument `arg`.
fn color_producers(ix: &Index<'_>, header: &MessageHeader, arg: usize) -> Vec<usize> {
    let mut producers = header
        .sites
        .iter()
        .map(|site| site.producer)
        .collect::<Vec<_>>();
    producers.sort_unstable();
    producers.dedup();
    producers.retain(|&producer| reads_color_tag(ix, producer, arg));
    if producers.is_empty() {
        // Canary 2.0.101584 passes the producer's node through several builder methods (an id,
        // a hover closure) before adding it, so the site's feeder is the last of those: the
        // producer is then the builders' own callee, called by no one else, that reads the tag.
        let builders = header
            .sites
            .iter()
            .map(|site| site.builder)
            .collect::<Vec<_>>();
        producers = builders
            .iter()
            .filter_map(|&builder| ix.func(builder).ok())
            .flat_map(|builder| builder.calls())
            .collect();
        producers.sort_unstable();
        producers.dedup();
        producers.retain(|&callee| {
            ix.func(callee).is_ok_and(|func| {
                let callers = func.flat_callers();
                !callers.is_empty()
                    && callers
                        .iter()
                        .all(|caller| builders.contains(&caller.start))
            }) && reads_color_tag(ix, callee, arg)
        });
    }
    producers
}

/// Whether `producer` reads the tag at the start of what its argument `arg` points to, arm64
/// stepping past it to the color with the same load. The third argument was no pointer to a color
/// for long, so there the color's own address must be taken too; on arm64 always, where a producer
/// of Stable 2.0.102170 that is handed a text reads that one's tag the same way.
fn reads_color_tag(ix: &Index<'_>, producer: usize, arg: usize) -> bool {
    const REACH: usize = 0x100;
    let Some(color) = ix.isa.arg(arg) else {
        return false;
    };
    let Ok(func) = ix.func(producer) else {
        return false;
    };
    let flat = func.flat_steps();
    let mut tagged = false;
    let mut stepped = arg == 3 && ix.isa != crate::index::Isa::Aarch64;
    flow::follow(
        ix.isa,
        &flat[..flat.len().min(REACH)],
        color,
        |step, holds| {
            if let Op::Offset {
                base, offset: 4, ..
            } = step.op
            {
                stepped |= holds(base);
            }
            if let Op::CmpMem {
                base,
                offset: 0,
                size: 1 | 4,
                value: 0,
            }
            | Op::Load {
                base,
                offset: 0,
                size: 1 | 4,
                ..
            } = step.op
            {
                tagged |= holds(base);
            }
            if let Native::Arm64(Insn::Writeback {
                rn,
                imm: 4,
                load: true,
                ..
            }) = step.native
            {
                tagged |= holds(rn);
                stepped |= holds(rn);
            }
        },
    );
    tagged && stepped
}

/// The functions holding the header name calls.
/// The calls that put what follows the author's name on the name's own line, one per builder:
/// each builder hands a helper only it calls what goes before the name, then the name
/// (`child_node(child_node(line, before), wrapper(name))`), and the helper adds the badges and the
/// time to that line after it. A node added by the second call so lands after the name and before
/// the time. [`MessageHeader::sites`] can be the call adding the whole line into the message's
/// column (Stable 2.0.102170), where an added node takes a line of its own.
/// Since Canary 2.0.102242 the helper takes the name as its fourth argument, not its third.
pub fn name_line(ix: &Index<'_>, header: &MessageHeader) -> Found<Vec<usize>> {
    builders(header)
        .into_iter()
        .map(|builder| builder_line(ix, builder, header.child_node))
        .collect()
}

fn builder_line(ix: &Index<'_>, builder: usize, child_node: usize) -> Found<usize> {
    let isa = ix.isa;
    let (Some(node), Some(child), Some(third), Some(fourth)) =
        (isa.arg(0), isa.arg(1), isa.arg(2), isa.arg(3))
    else {
        return Err("no argument registers".to_owned());
    };
    let mut sites = Vec::new();
    for step in ix.func(builder)?.flat_steps() {
        let Op::Call(helper) = step.op else {
            continue;
        };
        let Ok(helper) = ix.func(helper) else {
            continue;
        };
        if helper.only_flat_callers(&[builder]) != Some(1) {
            continue;
        }
        let inner = helper.flat_steps();
        for (at, call) in inner.iter().enumerate() {
            if call.op != Op::Call(child_node) {
                continue;
            }
            // Onto what the call adding the helper's second argument gave back.
            let onto_before = feeder(isa, &inner, at, node).is_some_and(|(from, callee)| {
                callee == child_node && carries(isa, &inner, from, child, child)
            });
            // A wrapper of the name.
            let adds_name = feeder(isa, &inner, at, child).is_some_and(|(from, _)| {
                [third, fourth]
                    .into_iter()
                    .any(|name| carries(isa, &inner, from, name, node))
            });
            if onto_before && adds_name {
                sites.push(*call);
            }
        }
    }
    let call = one("header name line add", &sites)?;
    if matches!(isa, Isa::X86_64 { .. }) && !rows::hookable(ix, &call) {
        return Err(format!(
            "the header name line call at {:#x} cannot be hooked",
            call.at
        ));
    }
    Ok(call.at)
}

/// `style_mut(&mut node) -> *mut StyleRefinement`: what every style setter of a node calls first.
/// Read off `text_color`, whose setter calls it and then writes the colour's tag where GPUI's
/// `StyleRefinement` keeps the text colour.
pub fn node_style(ix: &Index<'_>, text: &NodeText) -> Found<usize> {
    /// `StyleRefinement::text.color`, as `element writes` decodes it.
    const TEXT_COLOR: isize = 0x88;
    /// How many steps after `style_mut` the tag is written.
    const REACH: usize = 4;
    let ret = ix.isa.ret();
    let found = ix
        .func(text.color)?
        .flat_steps()
        .iter()
        .filter_map(|step| match step.op {
            Op::Call(setter) => Some(ix.func(setter).ok()?.flat_steps()),
            _ => None,
        })
        .filter_map(|steps| {
            let at = steps.iter().position(flow::calls)?;
            let Op::Call(style_mut) = steps[at].op else {
                return None;
            };
            steps[at + 1..steps.len().min(at + 1 + REACH)]
                .iter()
                .any(|step| {
                    matches!(step.op, Op::Store { base, offset: TEXT_COLOR, size: 4, .. } if base == ret)
                })
                .then_some(style_mut)
        })
        .collect::<Vec<_>>();
    only(found, "node style_mut")
}

fn builders(header: &MessageHeader) -> Vec<usize> {
    let mut builders = header
        .sites
        .iter()
        .map(|site| site.builder)
        .collect::<Vec<_>>();
    builders.sort_unstable();
    builders.dedup();
    builders
}

/// The registers `step` reads.
fn reads(ix: &Index<'_>, step: &Step) -> u32 {
    use iced_x86::{Decoder, DecoderOptions, InstructionInfoFactory, OpAccess};
    let bit = |reg: Reg| 1_u32 << reg;
    if let Native::X86(_) = step.native {
        let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
            return u32::MAX;
        };
        let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
        let mut factory = InstructionInfoFactory::new();
        return factory
            .info(&insn)
            .used_registers()
            .iter()
            .filter(|used| {
                matches!(
                    used.access(),
                    OpAccess::Read
                        | OpAccess::CondRead
                        | OpAccess::ReadWrite
                        | OpAccess::ReadCondWrite
                )
            })
            .filter_map(|used| {
                let full = used.register().full_register();
                if !full.is_gpr64() {
                    return None;
                }
                Reg::try_from(full.number()).ok().map(bit)
            })
            .fold(0, |mask, reg| mask | reg);
    }
    match step.op {
        Op::Move { src, .. } => bit(src),
        Op::Offset { base, .. }
        | Op::Load { base, .. }
        | Op::LoadPair { base, .. }
        | Op::CmpMem { base, .. }
        | Op::TestMem { base, .. }
        | Op::Atomic { base, .. }
        | Op::Store {
            value: Value::Imm(_),
            base,
            ..
        } => bit(base),
        Op::Store {
            value: Value::Reg(value),
            base,
            ..
        } => bit(base) | bit(value),
        Op::StorePair {
            values: [first, second],
            base,
            ..
        } => bit(base) | bit(first) | bit(second),
        Op::LoadIndexed { base, index, .. } => bit(base) | bit(index),
        Op::Cmp { reg, .. } => bit(reg),
        Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Addr { .. } | Op::Imm { .. } | Op::Ret => 0,
        Op::Global { .. } | Op::Other => u32::MAX,
    }
}

/// Whether `func` calls or leaves before reading an argument register.
pub(crate) fn takes_nothing(ix: &Index<'_>, func: usize) -> bool {
    const HEAD: usize = 8;
    let args = (0..4)
        .filter_map(|index| ix.isa.arg(index))
        .fold(0_u32, |mask, reg| mask | 1 << reg);
    let Ok(func) = ix.func(func) else {
        return false;
    };
    for step in func.head(HEAD) {
        if flow::calls(&step) || matches!(step.op, Op::Jump(_) | Op::Ret) {
            return true;
        }
        if reads(ix, &step) & args != 0 {
            return false;
        }
    }
    false
}

/// The calls `func` makes before its first return, a tail jump counting as
/// the last.
fn straight_calls(ix: &Index<'_>, func: usize) -> Vec<(usize, usize)> {
    let Ok(func) = ix.func(func) else {
        return Vec::new();
    };
    let mut calls = Vec::new();
    for step in func.steps() {
        match step.op {
            Op::Call(callee) => calls.push((step.at, callee)),
            Op::Jump(target) if !(func.start..func.end).contains(&target) => {
                calls.push((step.at, target));
                break;
            }
            Op::Ret => break,
            _ => {}
        }
    }
    calls
}

/// Whether `func` converts its second argument into a stack slot with its
/// first call and sets the node's color from that slot with its second, as
/// the child pushes convert their argument before pushing it.
fn converts_color(ix: &Index<'_>, func: usize, push_child: usize) -> bool {
    let (Some(node), Some(color)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
        return false;
    };
    let calls = straight_calls(ix, func);
    let ([(convert, _), (set, callee)], Ok(func)) = (calls.as_slice(), ix.func(func)) else {
        return false;
    };
    if *callee == push_child {
        return false;
    }
    let steps = func.steps();
    let regs = regs_of(ix, &steps);
    let at = |site: usize| steps.iter().position(|step| step.at == site);
    let (Some(convert), Some(set)) = (at(*convert), at(*set)) else {
        return false;
    };
    // arm64 returns the converted color through `x8` and passes the color as the conversion's
    // only argument: `mov x0, x1; add x8, sp, #0x10; bl convert; add x1, sp, #0x10; bl set`.
    let (into_reg, color_in) = match ix.isa.slot() {
        Some(slot) if ix.isa == Isa::Aarch64 => (slot, node),
        _ => (node, color),
    };
    let into = regs[convert][usize::from(into_reg)];
    carries(ix.isa, &steps, convert, color, color_in)
        && matches!(into, Val::Stack(_))
        && regs[set][usize::from(color)] == into
}

/// The argument a color setter's conversion takes the color in: the second after the output, the
/// first on arm64, whose output goes through `x8`.
fn color_arg(ix: &Index<'_>) -> usize {
    usize::from(ix.isa != Isa::Aarch64)
}

/// Whether `func` loads through its argument `index` in its first steps, as a pointer.
fn derefs_arg(ix: &Index<'_>, func: usize, index: usize) -> bool {
    const HEAD: usize = 16;
    let (Some(arg), Ok(func)) = (ix.isa.arg(index), ix.func(func)) else {
        return false;
    };
    let mut derefs = false;
    flow::follow(ix.isa, &func.head(HEAD), arg, |step, holds| {
        if let Op::Load { base, .. } = step.op {
            derefs |= holds(base);
        }
    });
    derefs
}

/// Locates [`NodeText`] from the header builders `header` found.
///
/// `child_node` tags its child 0 and pushes it with one call; the text push
/// tags its `SmolStr` 1 and pushes it with that same call, passing the same
/// node kind or a copy of it. Every node the builders make opens a chain with
/// `node_new`, which reads no argument, and each builder colors its timestamp
/// with `text_color`.
pub fn node_text(ix: &Index<'_>, header: &MessageHeader) -> Found<NodeText> {
    const HEAD: usize = 24;
    let isa = ix.isa;
    let (Some(node), Some(kind_arg)) = (isa.arg(0), isa.arg(2)) else {
        return Err("no argument registers".to_owned());
    };
    let child_node = ix.func(header.child_node)?;
    let kind_of = |steps: &[Step]| {
        steps.iter().find_map(|step| match step.op {
            Op::Addr { reg, target } if reg == kind_arg => Some(target),
            _ => None,
        })
    };
    // Second route: since Canary 2.0.101441 `child_node` passes no node kind (the push is
    // monomorphized) and borrows the node first, so its push is the call handed the slot it
    // tagged 0, not its first call, and a text push is told by its tag alone.
    let child_kind = kind_of(&child_node.head(HEAD));
    let push_child = match child_kind {
        Some(_) => child_node.call(0)?,
        None => ix.func(
            tagged_pushes(ix, &child_node.head(HEAD), 0)
                .pop()
                .ok_or("child_node passes no node kind and pushes no slot it tagged 0")?,
        )?,
    };
    let push = match child_kind {
        Some(child_kind) => kinded_push(ix, &push_child, child_kind, HEAD, kind_of)?,
        // Every crate keeps a copy of the text push, inlined out of the generic one; the one in
        // `child_node`'s own crate sits nearest it, as it does where the kind is passed. Builders
        // that inline the push (hundreds of calls) and pushes of other texts tag a child 1 too.
        None => {
            let nearest = |shape: &dyn Fn(&Func<'_>) -> bool| {
                push_child
                    .flat_callers()
                    .iter()
                    .filter(|func| {
                        tagged_pushes(ix, &func.flat_steps(), 1).contains(&push_child.start)
                    })
                    .filter(|func| shape(func))
                    .map(|func| func.start)
                    .min_by_key(|start| start.abs_diff(child_node.start))
            };
            nearest(&|func| moves_text(ix, func))
                // The shape was read on Windows; elsewhere a miss of it leaves the nearest.
                .or_else(|| {
                    let read = isa == crate::index::Isa::X86_64 { win64: true };
                    (!read).then(|| nearest(&|_| true)).flatten()
                })
                .ok_or("node push_text matched 0 times")?
        }
    };

    let builders = builders(header);
    let ret = isa.ret();
    let mut opens = Vec::<usize>::new();
    let mut colors = Vec::<(usize, usize)>::new();
    for &builder in &builders {
        let steps = ix.func(builder)?.flat_steps();
        for (at, step) in steps.iter().enumerate() {
            let Op::Call(target) = step.op else {
                continue;
            };
            let next = (at + 1..steps.len()).find(|&index| flow::calls(&steps[index]));
            if next.is_some_and(|next| carries(isa, &steps[at + 1..], next - at - 1, ret, node))
                && takes_nothing(ix, target)
            {
                opens.push(target);
            }
            if converts_color(ix, target, push_child.start) {
                colors.push((target, builder));
            }
        }
    }
    // The builders open more nodes than anything else they chain from.
    let count = |func: usize| opens.iter().filter(|&&open| open == func).count();
    let most = opens.iter().map(|&func| count(func)).max().unwrap_or(0);
    let news = opens
        .iter()
        .copied()
        .filter(|&func| most >= 2 && count(func) == most)
        .collect::<Vec<_>>();
    let new = only(news, "node_new")?;
    // Each header colors its timestamp; other colors are set by one builder.
    colors.sort_unstable();
    colors.dedup();
    let shared = colors
        .iter()
        .map(|&(func, _)| func)
        .filter(|&func| {
            colors.iter().filter(|&&(other, _)| other == func).count() == builders.len()
        })
        .collect::<Vec<_>>();
    let mut shared = shared;
    shared.sort_unstable();
    shared.dedup();
    // Second route: since Canary 2.0.101441 another shared setter has the same two-call shape
    // (a `SharedString` one), its conversion reading through its argument; `text_color`'s takes
    // the `u32` itself.
    if shared.len() > 1 {
        shared.retain(|&func| {
            straight_calls(ix, func)
                .first()
                .is_some_and(|&(_, convert)| !derefs_arg(ix, convert, color_arg(ix)))
        });
    }
    let color = only(shared, "node text_color")?;
    Ok(NodeText { new, color, push })
}

/// Whether `func` is the text push alone, `(node, &SmolStr) -> node`: small, with no more than the
/// borrow of the node and the push to call, moving the 24 bytes out of its second argument (the
/// third word is read through it).
fn moves_text(ix: &Index<'_>, func: &Func<'_>) -> bool {
    const SMALL: usize = 0x100;
    const CALLS: usize = 3;
    let steps = func.flat_steps();
    let Some(text) = ix.isa.arg(1) else {
        return false;
    };
    if func.size() > SMALL || steps.iter().filter(|step| flow::calls(step)).count() > CALLS {
        return false;
    }
    let mut moved = false;
    flow::follow(ix.isa, &steps, text, |step, holds| {
        moved |= match step.op {
            Op::Load {
                base,
                offset: 0x10,
                size: 8,
                ..
            } => holds(base),
            Op::LoadPair { base, offset, .. } => holds(base) && offset <= 0x10,
            _ => false,
        };
    });
    moved
}

/// The text push where `child_node` passes its node kind: a caller of `push_child` that tags its
/// child 1 and passes the same kind, or a copy of it.
fn kinded_push(
    ix: &Index<'_>,
    push_child: &crate::index::Func<'_>,
    child_kind: usize,
    head: usize,
    kind_of: impl Fn(&[Step]) -> Option<usize>,
) -> Found<usize> {
    // (push, its size, whether it passes child_node's own kind rather than a
    // copy)
    let pushes = push_child
        .flat_callers()
        .iter()
        .filter_map(|func| {
            let steps = func.head(head);
            let regs = regs_of(ix, &steps);
            let tags_text = steps.iter().zip(&regs).any(|(step, regs)| {
                matches!(
                   step.op,
                   Op::Store { value: Value::Imm(1), base, offset: 0, size: 4 }
                      if matches!(regs[usize::from(base)], Val::Stack(_))
                )
            });
            let kind = kind_of(&steps)?;
            let own = kind == child_kind;
            (tags_text && (own || rows::same_code(ix, kind, child_kind))).then_some((
                func.start,
                func.end - func.start,
                own,
            ))
        })
        .collect::<Vec<_>>();
    let owns = pushes
        .iter()
        .filter(|&&(_, _, own)| own)
        .map(|&(push, ..)| push)
        .collect::<Vec<_>>();
    // 100825 builds keep a copy of the push and its kind per crate, and none
    // in child_node's: any copy works as long as they are all the one function.
    if owns.is_empty() && pushes.windows(2).all(|pair| pair[0].1 == pair[1].1) {
        pushes
            .first()
            .map(|&(push, ..)| push)
            .ok_or_else(|| "node push_text matched 0 times".to_owned())
    } else {
        one("node push_text", &owns)
    }
}

/// The calls in `steps` whose second argument points at a stack slot a 4-byte `tag` was stored
/// to before it: how a node push is handed its tagged child (`{ tag, child }`).
fn tagged_pushes(ix: &Index<'_>, steps: &[Step], tag: u64) -> Vec<usize> {
    let mut pushes = Vec::new();
    let Some(arg) = ix.isa.arg(1) else {
        return pushes;
    };
    let regs = regs_of(ix, steps);
    let mut tagged = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        match step.op {
            Op::Store {
                value,
                base,
                offset,
                size: 4,
            } if crate::locate::stored_imm(ix, &regs[at], value) == Some(tag) => {
                if let Val::Stack(sp) = regs[at][usize::from(base)] {
                    tagged.push(sp + offset);
                }
            }
            Op::Call(callee) => {
                if let Val::Stack(sp) = regs[at][usize::from(arg)]
                    && tagged.contains(&sp)
                {
                    pushes.push(callee);
                }
            }
            _ => {}
        }
    }
    pushes
}

/// Locates [`NameStyle`] in the header builders or the calls they make.
///
/// The name builder picks its style as `reg += style; arg1 = reg; call
/// typography`, then sets the line height by loading the height, calling
/// `scale` and then `line_height`.
pub fn name_style(ix: &Index<'_>, header: &MessageHeader) -> Found<NameStyle> {
    let mut funcs = builders(header);
    for builder in builders(header) {
        funcs.extend(ix.func(builder)?.calls());
    }
    funcs.sort_unstable();
    funcs.dedup();
    let mut styles = funcs
        .into_iter()
        .filter_map(|func| styles_name(ix, func))
        .collect::<Vec<_>>();
    styles.sort_by_key(|style| style.typography);
    styles.dedup();
    one("name style", &styles)
}

/// [`styles_name`] in the `steps` of an arm64 function, where the style is picked well before it is
/// handed on, and `scale` is inlined as on x86-64 (the height times what the zoom's read returns):
///
/// ```text
/// mov w8, #0x13; cinc w21, w8, ne; ..; mov x1, x21; bl typography; ..
/// bl zoom; fmov s1, #22.0; fmul s8, s0, s1; ..; mov x0, node; mov v0.16b, v8.16b; bl line_height
/// ```
fn styles_name_arm64(steps: &[Step]) -> Option<NameStyle> {
    /// How far the style is handed on past its pick (22 steps on 2.0.102263).
    const PICK: usize = 40;
    /// How far past the style the height is set.
    const HEIGHT: usize = 32;
    let word = |step: &Step| match step.native {
        Native::Arm64(Insn::Other(word)) => word,
        _ => 0,
    };
    let field = |word: u32, shift: u32| word >> shift & 0x1F;
    let call = |step: &Step| match step.op {
        Op::Call(callee) => Some(callee),
        _ => None,
    };
    steps.windows(2).enumerate().find_map(|(at, pair)| {
        let Op::Imm { reg, value } = pair[0].op else {
            return None;
        };
        let style = u32::try_from(value).ok().filter(|&style| style < 0x100)?;
        // `cinc wd, wn, cond` is `csinc wd, wn, wn` with the condition turned round.
        let picked = match pair[1].native {
            Native::Arm64(Insn::Csinc { rd, rn, rm, .. }) if rn == reg && rm == reg => rd,
            _ => return None,
        };
        let near = &steps[at + 2..steps.len().min(at + PICK)];
        let given = near.windows(2).position(|pair| {
            pair[0].op
                == Op::Move {
                    dst: 1,
                    src: picked,
                }
                && call(&pair[1]).is_some()
        })?;
        if near[..given]
            .iter()
            .any(|step| step.writes & 1 << picked != 0)
        {
            return None;
        }
        let typography = call(&near[given + 1])?;
        let from = at + 2 + given + 2;
        let after = &steps[from..steps.len().min(from + HEIGHT)];
        after.windows(2).enumerate().find_map(|(load, pair)| {
            // `fmov sd, #imm; fmul sp, s0, sd`.
            let (set, product) = (word(&pair[0]), word(&pair[1]));
            if set & 0xFFE0_1FE0 != 0x1E20_1000
                || product & 0xFFE0_FC00 != 0x1E20_0800
                || field(product, 5) != 0
                || field(product, 16) != field(set, 0)
            {
                return None;
            }
            let height = float_imm(set >> 13 & 0xFF);
            if !(8.0..=64.0).contains(&height) {
                return None;
            }
            let scale = after[..load].iter().rev().find_map(call)?;
            // `mov v0.16b, vp.16b` right before the call it is handed to.
            let px = field(product, 0);
            let handed = 0x4EA0_1C00 | px << 16 | px << 5;
            let line_height = after[load + 2..]
                .windows(2)
                .find_map(|pair| call(&pair[1]).filter(|_| word(&pair[0]) == handed))?;
            Some(NameStyle {
                typography,
                style,
                scale,
                line_height,
                height,
            })
        })
    })
}

/// The number an arm64 `fmov` holds in eight bits, `VFPExpandImm` of the manual.
fn float_imm(imm: u32) -> f32 {
    let sign = (imm >> 7) << 31;
    let exponent = if imm >> 6 & 1 == 1 { 0x7C } else { 0x80 } | imm >> 4 & 3;
    f32::from_bits(sign | exponent << 23 | (imm & 0xF) << 19)
}

/// The [`NameStyle`] `func` sets on a node, if it styles one as a name.
fn styles_name(ix: &Index<'_>, func: usize) -> Option<NameStyle> {
    const PICK: usize = 12;
    const HEIGHT: usize = 48;
    if ix.isa == Isa::Aarch64 {
        return styles_name_arm64(&ix.func(func).ok()?.steps());
    }
    let arg1 = ix.isa.arg(1)?;
    let steps = ix.func(func).ok()?.steps();
    steps.iter().enumerate().find_map(|(at, step)| {
        let Op::Offset { reg, base, offset } = step.op else {
            return None;
        };
        let style = u32::try_from(offset).ok().filter(|&style| style < 0x100)?;
        if reg != base || reg == ix.isa.sp() {
            return None;
        }
        let window = &steps[at + 1..steps.len().min(at + PICK)];
        let call = window
            .iter()
            .position(|step| matches!(step.op, Op::Call(_)))?;
        let moved = window[..call].iter().any(|step| {
            step.op
                == Op::Move {
                    dst: arg1,
                    src: reg,
                }
        });
        let Op::Call(typography) = window[call].op else {
            return None;
        };
        if !moved {
            return None;
        }
        let after = &steps[at + 2 + call..steps.len().min(at + HEIGHT + call)];
        let height_at = |target: usize| {
            let height = f32::from_le_bytes(ix.image.read(target, 4)?.try_into().ok()?);
            (8.0..=64.0).contains(&height).then_some(height)
        };
        let first = after.windows(2).enumerate().find_map(|(load, pair)| {
            let (
                Op::Global {
                    target,
                    store: false,
                },
                Op::Call(scale),
            ) = (pair[0].op, pair[1].op)
            else {
                return None;
            };
            let height = height_at(target)?;
            let line_height = after[load + 2..].iter().find_map(|step| match step.op {
                Op::Call(callee) => Some(callee),
                _ => None,
            })?;
            Some(NameStyle {
                typography,
                style,
                scale,
                line_height,
                height,
            })
        });
        // Second route: since Canary 2.0.101441 `scale` is inlined, `height * zoom` with the
        // zoom read by a call and the height multiplied in from its constant (`mulss`), so
        // the height is a load that no call follows at once; `scale` is then that zoom read.
        first.or_else(|| {
            after.iter().enumerate().find_map(|(load, step)| {
                let Op::Global {
                    target,
                    store: false,
                } = step.op
                else {
                    return None;
                };
                let height = height_at(target)?;
                let scale = after[..load].iter().rev().find_map(|step| match step.op {
                    Op::Call(callee) => Some(callee),
                    _ => None,
                })?;
                let line_height = after[load + 1..].iter().find_map(|step| match step.op {
                    Op::Call(callee) => Some(callee),
                    _ => None,
                })?;
                Some(NameStyle {
                    typography,
                    style,
                    scale,
                    line_height,
                    height,
                })
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{Format, test_eh_frame};
    use crate::image::{Image, Segment};
    use crate::index::Isa;
    use crate::index::test_image::{BASE, arm64_functions, image};

    /// A producer of macOS 2.0.102170 takes the color, another a text whose tag is a byte.
    #[test]
    fn arm64_tells_a_name_color_from_a_text() {
        let reads = |tag: u32| {
            // mov x25, x3; <tag>; ret
            let words = [0xAA03_03F9, tag, 0xD65F_03C0];
            arm64_functions(&words, &[0], |ix| reads_color_tag(ix, BASE, 3))
        };
        assert!(reads(0xB840_4728)); // ldr w8, [x25], #4
        assert!(!reads(0x3940_0328)); // ldrb w8, [x25]
    }

    /// How macOS 2.0.102263 styles a name, with fewer steps in between.
    #[test]
    fn arm64_names_are_styled_with_a_picked_style_and_a_scaled_height() {
        const RET: usize = 14;
        let bl = |at: usize| 0x9400_0000 | u32::try_from(RET - at).expect("ahead");
        let words = |style: u32, height: u32, px: u32| {
            vec![
                0x5280_0008 | style << 5,   // mov w8, #style
                0x1A88_0515,                // cinc w21, w8, ne
                0xD503_201F,                // nop
                0xAA15_03E1,                // mov x1, x21
                bl(4),                      // bl typography
                0xAA00_03FC,                // mov x28, x0
                bl(6),                      // bl zoom
                0x1E20_1001 | height << 13, // fmov s1, #height
                0x1E21_0808,                // fmul s8, s0, s1
                0xAA1C_03E0,                // mov x0, x28
                px,                         // mov v0.16b, v8.16b
                bl(11),                     // bl line_height
                0xD65F_03C0,                // ret
                0xD503_201F,                // nop
                0xD65F_03C0,                // ret
            ]
        };
        let read = |words: Vec<u32>| {
            arm64_functions(&words, &[0, RET], |ix| {
                styles_name(ix, BASE).map(|style| (style.style, style.height))
            })
        };
        assert_eq!(read(words(0x13, 0x36, 0x4EA8_1D00)), Some((0x13, 22.0)));
        // A height no line has, and a call handed another number.
        assert_eq!(read(words(0x13, 0x70, 0x4EA8_1D00)), None);
        assert_eq!(read(words(0x13, 0x36, 0x4EA9_1D20)), None);
    }

    /// [`moves_text`] of one Win64 function of `code`.
    fn moves(code: &[u8]) -> bool {
        const EH: usize = BASE + 0x1000;
        let mut img: Image<'_> = image(Format::Elf, code.to_vec());
        let ranges = [(BASE, BASE + code.len(), None)];
        img.segments.push(Segment {
            addr: EH,
            bytes: test_eh_frame(EH, &ranges).into(),
            executable: false,
            writable: false,
        });
        img.eh_frame_hdr = Some(EH);
        let ix = Index::new(&img, Isa::X86_64 { win64: true });
        moves_text(&ix, &ix.func(BASE).unwrap())
    }

    const CALL: [u8; 5] = [0xe8, 0, 0, 0, 0];

    /// The name line of a builder and its helper, with the name (the helper's third argument)
    /// wrapped when `wraps_name`: the helper adds what goes before the name, then the name.
    fn line(wraps_name: bool) -> Found<usize> {
        const EH: usize = BASE + 0x1000;
        const CHILD_NODE: usize = BASE;
        const WRAPPER: usize = BASE + 0x10;
        const HELPER: usize = BASE + 0x20;
        const BUILDER: usize = BASE + 0x80;
        fn call(code: &mut Vec<u8>, to: usize) {
            let next = BASE + code.len() + 5;
            let rel = i32::try_from(to as i64 - next as i64).unwrap();
            code.push(0xe8);
            code.extend(rel.to_le_bytes());
        }
        let mut code = vec![0xc3];
        code.resize(WRAPPER - BASE, 0xcc);
        code.push(0xc3);
        code.resize(HELPER - BASE, 0xcc);
        // sub rsp, 28h; mov rsi, rdx; mov rdi, r8; mov rdx, rsi
        code.extend([0x48, 0x83, 0xec, 0x28, 0x48, 0x89, 0xd6, 0x4c, 0x89, 0xc7]);
        code.extend([0x48, 0x89, 0xf2]);
        call(&mut code, CHILD_NODE);
        // mov rbx, rax; mov rcx, rdi (or rsi: a wrapper of something else)
        code.extend([
            0x48,
            0x89,
            0xc3,
            0x48,
            0x89,
            if wraps_name { 0xf9 } else { 0xf1 },
        ]);
        call(&mut code, WRAPPER);
        // mov rcx, rbx; mov rdx, rax
        code.extend([0x48, 0x89, 0xd9, 0x48, 0x89, 0xc2]);
        call(&mut code, CHILD_NODE);
        // add rsp, 28h; ret
        code.extend([0x48, 0x83, 0xc4, 0x28, 0xc3]);
        let helper_end = BASE + code.len();
        code.resize(BUILDER - BASE, 0xcc);
        call(&mut code, HELPER);
        code.push(0xc3);
        let ranges = [
            (CHILD_NODE, CHILD_NODE + 1, None),
            (WRAPPER, WRAPPER + 1, None),
            (HELPER, helper_end, None),
            (BUILDER, BASE + code.len(), None),
        ];
        let mut img: Image<'_> = image(Format::Elf, code);
        img.segments.push(Segment {
            addr: EH,
            bytes: test_eh_frame(EH, &ranges).into(),
            executable: false,
            writable: false,
        });
        img.eh_frame_hdr = Some(EH);
        let ix = Index::new(&img, Isa::X86_64 { win64: true });
        builder_line(&ix, BUILDER, CHILD_NODE)
    }

    #[test]
    fn the_name_line_is_the_add_of_the_wrapped_name_after_what_goes_before_it() {
        // The second `child_node` call, not the first: an added node lands after the name.
        let site = line(true).unwrap();
        assert!(site > BASE + 0x20 + 0x12, "{site:#x}");
        assert!(line(false).is_err());
    }

    #[test]
    fn only_a_small_function_moving_its_second_argument_is_the_text_push() {
        // mov rax, [rdx + 10h]
        let text = [0x48, 0x8b, 0x42, 0x10];
        let push = [&text[..], &CALL, &CALL, &[0xc3]].concat();
        assert!(moves(&push));
        // mov rsi, rdx; mov rax, [rsi + 10h]: through a copy.
        let copied = [
            &[0x48, 0x89, 0xd6, 0x48, 0x8b, 0x46, 0x10],
            &CALL[..],
            &[0xc3],
        ]
        .concat();
        assert!(moves(&copied));
        // A push of another text: its second argument is not read.
        assert!(!moves(&[&CALL[..], &CALL, &[0xc3]].concat()));
        // A builder that inlines the push calls much more, or is large.
        let builder = [&text[..], &CALL.repeat(4), &[0xc3]].concat();
        assert!(!moves(&builder));
        let large = [&text[..], &[0x90; 0x100], &CALL, &[0xc3]].concat();
        assert!(!moves(&large));
    }

    /// How macOS's `child_node` tags its child: 0 stored from `xzr`.
    #[test]
    fn arm64_pushes_a_child_tagged_by_the_zero_register() {
        let pushes = |store: u32| {
            let words = [
                store,
                0xF900_1FF3, // str x19, [sp, #0x38]
                0x9100_C3E1, // add x1, sp, #0x30
                0x9400_0002, // bl <push>
                0xD65F_03C0, // ret
                0xD65F_03C0, // push: ret
            ];
            arm64_functions(&words, &[0, 5], |ix| {
                tagged_pushes(ix, &ix.func(BASE).unwrap().steps(), 0)
            })
        };
        assert_eq!(pushes(0xB900_33FF), [BASE + 5 * 4]); // str wzr, [sp, #0x30]
        assert!(pushes(0xB900_33F4).is_empty()); // str w20, [sp, #0x30]
    }

    /// The color setter of macOS 2.0.102170: the conversion's slot is in `x8`.
    #[test]
    fn arm64_converts_a_color_into_a_slot_and_sets_it() {
        let converts = |slot: u32, taken: u32| {
            let words = [
                0xD101_03FF, // sub sp, sp, #0x40
                0xAA00_03F3, // mov x19, x0
                slot,
                taken,
                0x9400_0005, // bl <convert>
                0x9100_43E1, // add x1, sp, #0x10
                0xAA13_03E0, // mov x0, x19
                0x9400_0003, // bl <set>
                0xD65F_03C0, // ret
                0xD65F_03C0, // convert: ret
                0xD65F_03C0, // set: ret
            ];
            arm64_functions(&words, &[0, 9, 10], |ix| converts_color(ix, BASE, 0))
        };
        // add x8, sp, #0x10; mov x0, x1
        assert!(converts(0x9100_43E8, 0xAA01_03E0));
        // Another slot than the one set.
        assert!(!converts(0x9100_63E8, 0xAA01_03E0));
        // mov x0, x2: not the color.
        assert!(!converts(0x9100_43E8, 0xAA02_03E0));
    }
}
