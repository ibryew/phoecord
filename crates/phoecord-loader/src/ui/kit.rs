//! The small design system of what PhoeCord draws inside the client's own views (task 2.4.9):
//! message-row accessories, profile sections. Pure data; `hooks::kit_draw` turns a [`Node`] into
//! the client's elements.
//!
//! The look follows Discord's own (and Vencord's): 4 px grid, 12–14 px text, pills with fully
//! rounded ends, cards with a hairline border. Colours are Discord's semantic ones with an alpha,
//! so a tint reads on a dark theme as on a light one; plain text takes the client's colour.
//!
//! Motion ([`super::motion`]) is already applied when a node is built: a node carries the
//! opacity and the offset of this frame, and the drawing only writes them.

use super::motion::Entrance;

/// A colour role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// The client's own text colour.
    Text,
    /// Secondary text.
    Muted,
    Accent,
    Danger,
    Success,
    Warning,
    /// An exact colour, `0xRRGGBB` (a role's colour).
    Rgb(u32),
}

impl Tone {
    /// `0xRRGGBB`; `None` for [`Tone::Text`].
    pub fn rgb(self) -> Option<u32> {
        Some(match self {
            Tone::Text => return None,
            Tone::Muted => 0x949BA4,
            Tone::Accent => 0x5865F2,
            Tone::Danger => 0xF23F43,
            Tone::Success => 0x23A55A,
            Tone::Warning => 0xF0B232,
            Tone::Rgb(rgb) => rgb & 0xFF_FFFF,
        })
    }
}

/// Text sizes, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// 11 px: a pill's label, a time.
    Caption,
    /// 12 px: notes under a message.
    Small,
    /// 14 px: what a message says.
    Body,
}

impl Size {
    pub fn px(self) -> f32 {
        match self {
            Size::Caption => 11.0,
            Size::Small => 12.0,
            Size::Body => 14.0,
        }
    }
}

/// What a box looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// Layout only.
    Plain,
    /// A tinted panel with a hairline border and 8 px corners.
    Card(Tone),
    /// An opaque panel, for what stands over the client's own content.
    Floating,
    /// Content of a profile card: the card's own side padding.
    Inset,
    /// A quote-like panel: a 2 px bar of the tone on its left, a faint tint.
    Quote(Tone),
    /// A small label with round ends.
    Pill(Tone),
    /// A button: a soft fill of the tone, its text in the tone.
    Button(Tone),
    /// A link-like button: only text, of the tone.
    Link(Tone),
    /// A button under Home in the server list: a pill [`CHIP_WIDTH`] px wide, its text centred.
    Chip,
    /// A button that is only an icon, as the chat input's own: a [`ICON_BUTTON`] px square.
    IconButton,
    /// A hover label positioned outside the action strip layout.
    ActionHint,
    /// Layout: exactly over the first child of the box it is in (its own hover look): takes no
    /// room.
    Over,
    /// A tooltip over the box it is in, `above` px over that box's bottom edge (its height):
    /// takes no room. Its left edge is `left` px from that box's, [`TIP_WIDTH`] px wide.
    Tip { above: f32, left: f32 },
    /// [`Surface::IconButton`] filled with the tone: a switch that is on.
    IconSwitch(Tone),
    /// A button of the server list, a rounded square of [`RAIL_BUTTON`] px as the list's own icons.
    RailIcon,
    /// A small tab hanging from the bottom of Home, [`RAIL_TAB`] px wide and high.
    RailTab,
    /// Exactly over the [`Surface::RailTab`] it is in: its look under the pointer, Home's blue.
    RailTabLit,
    /// Layout: the children centred across a column.
    Centered,
    /// The chat's typing line: one row, its children centred across it,
    /// exactly [`TYPING_LINE`] px tall, no padding: it must fit the client's own slot.
    TypingLine,
    /// A line of its own in the DM list: exactly [`LIST_LINE`] px tall, the room its row is
    /// given for it.
    ListLine,
    /// A round dot, `size` px across.
    Dot { tone: Tone, size: f32 },
    /// A thin diagonal line from the top right to the bottom left of a `size` px square, drawn
    /// over its siblings (out of the flow, at the parent's top left): the red slash over a
    /// switched-on icon, as Vencord's SilentMessageToggle and SilentTyping draw it. `reach` is how
    /// much of it is drawn, 0 to 1 from the top right.
    Slash { tone: Tone, size: f32, reach: f32 },
    /// A solid, round-cornered fill of the tone behind a mark that needs one (a white icon on a
    /// light background).
    Backing(Tone),
    /// A message row's wash: the whole width, a faint tint of the tone.
    Wash(Tone),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

/// A click: `id` differs between every clickable box drawn at once, `key` is what the click
/// reports ([`super::actions::Actions`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    pub id: String,
    pub key: usize,
}

/// How a box takes part in a group hover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hover {
    None,
    /// Hovering this box reveals the boxes of this group.
    Group(&'static str),
    /// Shown at `until` opacity until the group is hovered.
    Reveal {
        group: &'static str,
        until: f32,
    },
}

/// The width of a [`Surface::Chip`]: what fits the server list.
pub const CHIP_WIDTH: f32 = 56.0;
/// The height of a [`Surface::TypingLine`]: no more than the slot the client gives its own line
/// (a taller one spilled over the composer in a DM).
pub const TYPING_LINE: f32 = 16.0;
/// The height of a [`Surface::ListLine`].
pub const LIST_LINE: f32 = 28.0;
/// How far a [`Surface::TypingLine`] sits above the bottom of its slot, as the native line's gap
/// over the composer.
pub const TYPING_LIFT: f32 = 6.0;
/// How far a [`Surface::TypingLine`] starts right of its slot's left edge, so its first dot sits
/// at the composer box's left border (the chat's 16 px side gutter; the composer's own x is not
/// read, so tune this if it is off).
pub const TYPING_INDENT: f32 = 16.0;
/// The side of a [`Surface::IconButton`].
pub const ICON_BUTTON: f32 = 32.0;

/// The side of a [`Surface::RailIcon`]: that of a server's icon.
pub const RAIL_BUTTON: f32 = 40.0;
/// The width and height of a [`Surface::RailTab`].
pub const RAIL_TAB: (f32, f32) = (28.0, 14.0);
/// How wide a [`Surface::Tip`] is.
pub const TIP_WIDTH: f32 = 260.0;

/// The bundled icon `icons/<name>.svg` of a client icon `name` (`Eye`, as a menu entry names it),
/// for a [`Node::Icon`] (its path is `'static`: each name is kept once). `None` for anything but a
/// short run of letters and digits, so a plugin's string never builds an odd path.
pub fn icon_path(name: &str) -> Option<&'static str> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock, PoisonError};
    static KEPT: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    if name.is_empty() || name.len() > 48 || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let mut kept = KEPT
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let path = kept
        .entry(name.to_owned())
        .or_insert_with(|| Box::leak(format!("icons/{name}.svg").into_boxed_str()));
    Some(*path)
}

/// What stands in for an icon the client cannot draw: the first letter of `label`, upper case.
pub fn icon_fallback(label: &str) -> String {
    label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "\u{2022}".into())
}

/// One thing to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text {
        text: String,
        tone: Tone,
        size: Size,
    },
    /// A picture from an `https` URL, `width` by `height` pixels (2.4.10, the client's image
    /// element of 2.4.12); nothing is drawn where it cannot be built.
    Image {
        url: String,
        width: f32,
        height: f32,
    },
    /// One of the client's bundled icons (`icons/Bell.svg`), `size` px square, in `color`
    /// (`0xRRGGBB`); `text` is drawn instead where it cannot be built.
    Icon {
        path: &'static str,
        size: f32,
        color: u32,
        text: String,
    },
    Box(Boxed),
}

/// A box and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Boxed {
    pub surface: Surface,
    pub axis: Axis,
    /// Pixels between children.
    pub gap: f32,
    /// This frame's place in its entrance.
    pub motion: Entrance,
    /// Extra opacity on top of the motion's (a dimmed, struck look).
    pub dim: f32,
    pub press: Option<Press>,
    pub hover: Hover,
    /// Take the whole width of the parent.
    pub fill: bool,
    /// Children that do not fit go on the next line.
    pub wrap: bool,
    /// Stops the pointer here: what lies under the box (a client element it is drawn over) gets
    /// neither its hover nor its clicks.
    pub occlude: bool,
    pub children: Vec<Node>,
}

impl Node {
    pub fn text(text: impl Into<String>, tone: Tone, size: Size) -> Node {
        Node::Text {
            text: text.into(),
            tone,
            size,
        }
    }

    /// A plain box along `axis` holding `children`.
    pub fn stack(axis: Axis, gap: f32, children: Vec<Node>) -> Node {
        Node::Box(Boxed {
            surface: Surface::Plain,
            axis,
            gap,
            motion: Entrance::SETTLED,
            dim: 1.0,
            press: None,
            hover: Hover::None,
            fill: false,
            wrap: false,
            occlude: false,
            children,
        })
    }

    pub fn row(gap: f32, children: Vec<Node>) -> Node {
        Node::stack(Axis::Row, gap, children)
    }

    pub fn column(gap: f32, children: Vec<Node>) -> Node {
        Node::stack(Axis::Column, gap, children)
    }

    /// A pill: `label` on a tinted capsule.
    pub fn pill(label: impl Into<String>, tone: Tone) -> Node {
        Node::stack(Axis::Row, 4.0, vec![Node::text(label, tone, Size::Caption)])
            .surface(Surface::Pill(tone))
    }

    /// A button with `label`.
    pub fn button(label: impl Into<String>, tone: Tone, press: Press) -> Node {
        Node::stack(Axis::Row, 4.0, vec![Node::text(label, tone, Size::Small)])
            .surface(Surface::Button(tone))
            .press(press)
    }

    /// A link-like button with `label`.
    pub fn link(label: impl Into<String>, tone: Tone, press: Press) -> Node {
        Node::stack(Axis::Row, 4.0, vec![Node::text(label, tone, Size::Small)])
            .surface(Surface::Link(tone))
            .press(press)
    }

    pub fn image(url: impl Into<String>, width: f32, height: f32) -> Node {
        Node::Image {
            url: url.into(),
            width,
            height,
        }
    }

    pub fn dot(tone: Tone, size: f32) -> Node {
        Node::stack(Axis::Row, 0.0, Vec::new()).surface(Surface::Dot { tone, size })
    }

    /// A whole [`Surface::Slash`] of `size` px in `tone`.
    pub fn slash(tone: Tone, size: f32) -> Node {
        Node::slash_to(tone, size, 1.0)
    }

    /// A [`Surface::Slash`] on its way: `reach` of it.
    pub fn slash_to(tone: Tone, size: f32, reach: f32) -> Node {
        Node::stack(Axis::Row, 0.0, Vec::new()).surface(Surface::Slash { tone, size, reach })
    }

    /// The box's [`Boxed`]; `None` for text.
    pub fn boxed(&self) -> Option<&Boxed> {
        match self {
            Node::Box(b) => Some(b),
            Node::Text { .. } | Node::Image { .. } | Node::Icon { .. } => None,
        }
    }

    fn map(self, f: impl FnOnce(&mut Boxed)) -> Node {
        match self {
            Node::Box(mut b) => {
                f(&mut b);
                Node::Box(b)
            }
            text => Node::stack(Axis::Row, 0.0, vec![text]).map(f),
        }
    }

    pub fn surface(self, surface: Surface) -> Node {
        self.map(|b| b.surface = surface)
    }

    pub fn press(self, press: Press) -> Node {
        self.map(|b| b.press = Some(press))
    }

    pub fn hover(self, hover: Hover) -> Node {
        self.map(|b| b.hover = hover)
    }

    pub fn motion(self, motion: Entrance) -> Node {
        self.map(|b| b.motion = motion)
    }

    pub fn dim(self, opacity: f32) -> Node {
        self.map(|b| b.dim = opacity.clamp(0.0, 1.0))
    }

    pub fn fill(self) -> Node {
        self.map(|b| b.fill = true)
    }

    /// The pointer stops here: a box drawn over a client element keeps that element from being
    /// hovered or clicked through it.
    pub fn occlude(self) -> Node {
        self.map(|b| b.occlude = true)
    }

    /// Children that do not fit go on the next line (chips, pills).
    pub fn wrap_children(self) -> Node {
        self.map(|b| b.wrap = true)
    }

    /// All text in the tree, depth first: what a test or a plain-text fallback reads.
    pub fn texts(&self) -> Vec<&str> {
        let mut out = Vec::new();
        fn walk<'a>(node: &'a Node, out: &mut Vec<&'a str>) {
            match node {
                Node::Text { text, .. } => out.push(text),
                Node::Image { .. } | Node::Icon { .. } => {}
                Node::Box(b) => b.children.iter().for_each(|c| walk(c, out)),
            }
        }
        walk(self, &mut out);
        out
    }

    /// Every press in the tree, depth first.
    pub fn presses(&self) -> Vec<&Press> {
        let mut out = Vec::new();
        fn walk<'a>(node: &'a Node, out: &mut Vec<&'a Press>) {
            if let Node::Box(b) = node {
                out.extend(b.press.as_ref());
                b.children.iter().for_each(|c| walk(c, out));
            }
        }
        walk(self, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_name_becomes_the_clients_svg_path_once() {
        assert_eq!(icon_path("EyeSlash"), Some("icons/EyeSlash.svg"));
        assert!(std::ptr::eq(
            icon_path("Eye").unwrap(),
            icon_path("Eye").unwrap()
        ));
        for odd in ["", "../x", "a b", "Eye.svg", &"A".repeat(60)] {
            assert_eq!(icon_path(odd), None, "{odd:?}");
        }
        assert_eq!(icon_fallback("jump to top"), "J");
        assert_eq!(icon_fallback("  "), "\u{2022}");
    }

    #[test]
    fn tones_are_discords_colours_and_text_is_the_clients() {
        assert_eq!(Tone::Text.rgb(), None);
        assert_eq!(Tone::Danger.rgb(), Some(0xF23F43));
        assert_eq!(Tone::Rgb(0x12_345678).rgb(), Some(0x345678));
    }

    #[test]
    fn builders_wrap_text_in_a_box_and_keep_settings() {
        let press = Press {
            id: "a".into(),
            key: 3,
        };
        let node = Node::text("Hi", Tone::Muted, Size::Small)
            .surface(Surface::Card(Tone::Accent))
            .press(press.clone())
            .dim(2.0)
            .fill();
        let b = node.boxed().unwrap();
        assert_eq!(b.surface, Surface::Card(Tone::Accent));
        assert_eq!(b.dim, 1.0);
        assert!(b.fill);
        assert_eq!(node.texts(), ["Hi"]);
        assert_eq!(node.presses(), [&press]);
    }

    #[test]
    fn a_pill_and_a_button_hold_their_label() {
        let pill = Node::pill("Deleted", Tone::Danger);
        assert_eq!(pill.boxed().unwrap().surface, Surface::Pill(Tone::Danger));
        let button = Node::button(
            "Dismiss",
            Tone::Muted,
            Press {
                id: "d".into(),
                key: 1,
            },
        );
        assert_eq!(button.texts(), ["Dismiss"]);
        assert_eq!(button.presses().len(), 1);
    }
}
