//! The DM list (task 2.3.19), as plain data: the order PinDMs gives it, and the mark a DM row
//! gets. `hooks::lists` hands the client this order at the place it reads it (found live on 0.1.0.2208, private recon
//! note `re-2-3-19-list-ids-2026-12-05.md`):
//!
//! The DM list: one function returns the DM channel ids the list shows, in order; every row
//!   reads its id from it by index. The hook returns a reordered copy ([`dm_order`]).
//!
//! What can be done there: reorder. Adding is not: a DM row for a channel the
//! client dropped (a closed DM) is drawn empty and opens nothing (live runs 9 and 12). Decorations: a pin after the name of a
//! pinned DM ([`dm_mark`]), or with PinDMs' categories drawn, each category's header above its
//! first DM ([`dm_header`]) and the DMs of a collapsed one left out; the DM row's state holds its
//! channel id ([`DM_ROW_STATE`]). Since a row cannot be added, a header is part of its first DM's
//! row, and it sits under the client's own "Direct Messages" header, not above it as Vencord's.
//!
//! The plugin counts when it was on at start ([`On`]); PinDMs' pins are read live.

use crate::theme::Theme;
use crate::ui::kit::{LIST_LINE, Node, Press, Size, Surface, Tone};
use phoecord_plugins::pin_dms::Header;
use std::sync::atomic::{AtomicU32, Ordering};

/// The most DMs reordered; a longer list is left as it is.
pub const MAX_ENTRIES: usize = 4096;
/// Where 0.1.0.2208's `DmRowView` holds its channel id (live runs 9 and 12). Only UserVoiceShow's
/// icon (archived) still reads it.
pub const DM_ROW_CHANNEL: usize = 0x60;
/// How much of a `DmRowView` is searched for a pinned channel id. Where the id sits differs
/// between builds (`+0x60` on 0.1.0.2208, not read there by 0.1.0.2498's render), and a channel
/// id is no other value a row holds. 0.1.0.2498's render reads the row up to here.
pub const DM_ROW_STATE: usize = 0x1b0;

/// Which list plugins were on at start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct On {
    pub pin_dms: bool,
}

/// What a click on a category's header does, as its key less the headers' base: the category's
/// index times [`HEADER_KEYS`], plus one of these.
pub const KEY_TOGGLE: usize = 0;
/// Opens the category's dialog.
pub const KEY_EDIT: usize = 1;
/// How many keys each header takes.
pub const HEADER_KEYS: usize = 2;

/// The header of the category at `index`, Vencord's section header: its name in its colour with
/// the chevron (a click collapses or opens it), then an edit mark (a click opens the category's
/// dialog, Vencord's "Edit Category").
pub fn dm_header(index: usize, header: &Header) -> Node {
    header_node(index, header, &header.name).fill()
}

/// The same header on a line of its own above the category's first DM.
pub fn dm_line(index: usize, header: &Header) -> Node {
    header_node(index, header, &header.name)
        .surface(Surface::ListLine)
        .fill()
}

/// The longest category name the chip over a DM row shows, in characters.
pub const CHIP_NAME: usize = 14;

/// The chip's fill with no theme, the dark theme's popout colour: the client's own theme is not
/// known here.
const CHIP_FILL: u32 = 0x232428;

/// [`chip_fill`] of the theme in effect.
static FILL: AtomicU32 = AtomicU32::new(CHIP_FILL);

/// The solid colour behind the chip under `theme`: the first of its popout and panel colours that
/// is not see-through, else [`CHIP_FILL`].
pub fn chip_fill(theme: &Theme) -> u32 {
    [
        "background-surface-high",
        "panel-bg",
        "background-base-lowest",
    ]
    .iter()
    .filter_map(|&name| theme.colors.get(name))
    .find(|color| color.a >= 1.0)
    .map_or(CHIP_FILL, |color| color.to_packed_rgba() >> 8)
}

/// The theme in effect changed: the chips drawn from now on have its fill.
pub fn note_theme(theme: &Theme) {
    FILL.store(chip_fill(theme), Ordering::Relaxed);
}

/// The same header as a small chip drawn over the right of the category's first DM row, for a
/// row that cannot be given the room for a line ([`dm_line`]), which would push the row's content onto
/// the next row.
/// The chip has a solid fill, so that it can be read over a name plate.
pub fn dm_chip(index: usize, header: &Header) -> Node {
    let name: String = if header.name.chars().count() > CHIP_NAME {
        let cut: String = header.name.chars().take(CHIP_NAME - 1).collect();
        format!("{cut}\u{2026}")
    } else {
        header.name.clone()
    };
    header_node(index, header, &name)
        .surface(Surface::Backing(Tone::Rgb(FILL.load(Ordering::Relaxed))))
}

fn header_node(index: usize, header: &Header, name: &str) -> Node {
    let chevron = if header.collapsed {
        "\u{25b8}"
    } else {
        "\u{25be}"
    };
    let toggle = Press {
        id: format!("phoecord-dm-head-{index}"),
        key: index * HEADER_KEYS + KEY_TOGGLE,
    };
    let edit = Press {
        id: format!("phoecord-dm-head-{index}-edit"),
        key: index * HEADER_KEYS + KEY_EDIT,
    };
    Node::row(
        6.0,
        vec![
            Node::stack(
                crate::ui::kit::Axis::Row,
                4.0,
                vec![
                    Node::text(name, Tone::Rgb(header.color), Size::Caption),
                    Node::text(chevron, Tone::Muted, Size::Caption),
                ],
            )
            .press(toggle),
            Node::text("\u{270e}", Tone::Muted, Size::Caption).press(edit),
        ],
    )
    .surface(Surface::Inset)
}

/// The category index and action of a header click's key (less the headers' base).
pub fn header_click(key: usize) -> (usize, usize) {
    (key / HEADER_KEYS, key % HEADER_KEYS)
}

/// The DM list's ids in PinDMs' order; `None` when it is off or nothing moves.
pub fn dm_order(ids: &[u64], pinned: &[u64], on: On) -> Option<Vec<u64>> {
    if !on.pin_dms || ids.len() > MAX_ENTRIES {
        return None;
    }
    phoecord_plugins::pin_dms::order(ids, pinned)
}

/// The DM list's ids in PinDMs' order with its sections drawn ([`dm_header`]): a collapsed
/// category's rows, but its header's, moved to the end ([`phoecord_plugins::pin_dms::section_order`]).
/// `None` when it is off or nothing moves.
pub fn dm_section_order(
    ids: &[u64],
    cats: &[phoecord_plugins::pin_dms::categories::Category],
    on: On,
) -> Option<Vec<u64>> {
    if !on.pin_dms || ids.len() > MAX_ENTRIES {
        return None;
    }
    phoecord_plugins::pin_dms::section_order(ids, cats)
}

/// The mark drawn after a DM's name: a pin for a pinned DM.
pub fn dm_mark(channel: u64, pinned: &[u64], on: On) -> Option<&'static str> {
    (on.pin_dms && channel != 0 && pinned.contains(&channel)).then_some("📌")
}

/// The DM list's last answer and the reordered copy made of it, so the same list is not
/// reordered again for each row, and the copies handed out stay alive.
#[derive(Default)]
pub struct DmCache {
    input: Vec<u64>,
    version: u64,
    /// The copies handed out, newest last; a few are kept after they are replaced, since a
    /// caller may still read the one it was given while a newer one is made.
    out: Vec<Box<[u64]>>,
}

/// How many replaced copies stay alive.
const KEEP: usize = 8;

impl DmCache {
    /// The slice to hand the client for its `ids` (pins at `version`): the cached copy when
    /// nothing changed, else a new one; `None` to hand back the client's own.
    pub fn answer(
        &mut self,
        ids: &[u64],
        version: u64,
        reorder: impl FnOnce(&[u64]) -> Option<Vec<u64>>,
    ) -> Option<&[u64]> {
        let same = self.version == version && self.input == ids;
        if !same {
            self.input = ids.to_vec();
            self.version = version;
            // The client indexes the slice with its own row count, so a copy of another length
            // is never handed out.
            let new = reorder(ids);
            debug_assert!(new.as_ref().is_none_or(|n| n.len() == ids.len()));
            match new.filter(|n| n.len() == ids.len()) {
                Some(new) => self.out.push(new.into_boxed_slice()),
                // Nothing to change: no copy is current (an empty one marks that, once), the old
                // ones stay alive.
                None if self.out.last().is_some_and(|b| b.is_empty()) => {}
                None => self.out.push(Box::default()),
            }
            // Trimmed after every push, so the list stays bounded whatever the changes are.
            if self.out.len() > KEEP {
                self.out.drain(..self.out.len() - KEEP);
            }
        }
        self.out.last().filter(|b| !b.is_empty()).map(|b| &b[..])
    }
}

/// Which of the DM list's rows draws which DM.
#[derive(Default)]
pub struct Lines {
    /// The DM ids as the list was last given them, in its order.
    ids: Vec<u64>,
    /// The list's row that draws the first of [`Lines::ids`], once a sync told it.
    first: Option<usize>,
}

impl Lines {
    pub const fn new() -> Self {
        Lines {
            ids: Vec::new(),
            first: None,
        }
    }

    /// The list was given these ids (none when PinDMs leaves the list alone).
    pub fn listed(&mut self, ids: &[u64]) {
        if self.ids != ids {
            self.ids = ids.to_vec();
        }
    }

    /// The DM drawn by the list's row `row` of `rows`, as its sync counts them: the DMs come last
    /// but for one row, the space after them.
    pub fn dm_of(&mut self, row: usize, rows: usize) -> Option<u64> {
        if let Some(first) = rows.checked_sub(self.ids.len() + 1) {
            self.first = Some(first);
        }
        self.drawn(row)
    }

    /// Whether a sync told which rows draw the DMs.
    pub fn known(&self) -> bool {
        self.first.is_some()
    }

    /// The DM the list draws as its row `row`.
    pub fn drawn(&self, row: usize) -> Option<u64> {
        self.ids.get(row.checked_sub(self.first?)?).copied()
    }

    /// The list's DMs down to number `at`, its own included.
    pub fn down_to(&self, at: usize) -> &[u64] {
        &self.ids[..at.saturating_add(1).min(self.ids.len())]
    }
}

/// The height the client's `dm_list_scroll_to` takes every DM row for, before the zoom.
const SCROLL_ROW: f64 = 44.0;

/// The DM list's offset that shows its DM number `at` under `lines` header lines, from the
/// client's own `scroll(offset, at)`, which counts no lines: asked for a list without them, the
/// lines added back. The zoom is read off the client's answers, how far apart it puts two
/// neighbouring rows.
pub fn scroll_with_lines(
    offset: f64,
    at: usize,
    lines: usize,
    scroll: impl Fn(f64, usize) -> f64,
) -> f64 {
    // Scrolled far past every row, the client answers with a row's own top.
    const FAR: f64 = 1e12;
    if lines == 0 {
        return scroll(offset, at);
    }
    // The first row's margin is cut at 0, so not asked for.
    let row = scroll(FAR, at + 2) - scroll(FAR, at + 1);
    if !(SCROLL_ROW * 0.2..SCROLL_ROW * 5.0).contains(&row) {
        return scroll(offset, at);
    }
    let room = lines as f64 * f64::from(LIST_LINE) * (row / SCROLL_ROW);
    scroll(offset - room, at) + room
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client's rule: 44 px rows with a margin of 8 px, at `zoom`, in a view of 200 px.
    fn client(zoom: f64) -> impl Fn(f64, usize) -> f64 {
        move |offset, at| {
            let top = at as f64 * 44.0 * zoom;
            let bottom = top + 60.0 * zoom;
            if offset <= top && offset + 200.0 >= bottom {
                offset
            } else if offset > top {
                top
            } else {
                bottom - 200.0
            }
        }
    }

    #[test]
    fn a_selected_dm_scrolls_into_view_under_the_lines_above_it() {
        for zoom in [1.0, 0.8, 1.5] {
            let scroll = client(zoom);
            // No lines: the client's own answer.
            assert_eq!(scroll_with_lines(0.0, 9, 0, &scroll), scroll(0.0, 9));
            let room = 2.0 * f64::from(LIST_LINE) * zoom;
            // Below the view: its bottom is two lines further down.
            let down = scroll_with_lines(0.0, 9, 2, &scroll);
            assert!((down - (scroll(0.0, 9) + room)).abs() < 1e-3);
            // Above the view: so is its top.
            let up = scroll_with_lines(5000.0, 9, 2, &scroll);
            assert!((up - (9.0 * 44.0 * zoom + room)).abs() < 1e-3);
            // In view already: nothing moves.
            let kept = scroll_with_lines(up, 9, 2, &scroll);
            assert!((kept - up).abs() < 1e-3);
        }
        // An answer that is no row's height: the client's own.
        assert_eq!(scroll_with_lines(3.0, 1, 2, |offset, _| offset), 3.0);
    }

    #[test]
    fn a_row_is_matched_to_its_dm_from_the_end_of_the_list() {
        let mut lines = Lines::default();
        lines.listed(&[7, 8, 9]);
        assert_eq!(lines.dm_of(0, 2), None, "fewer rows than DMs");
        assert!(!lines.known() && lines.drawn(0).is_none());
        // Three rows above the DMs, one after them.
        let dms: Vec<_> = (0..8).map(|row| lines.dm_of(row, 7)).collect();
        assert_eq!(
            dms,
            [None, None, None, Some(7), Some(8), Some(9), None, None]
        );
        // Drawn by the same rows, a DM more or not.
        lines.listed(&[7, 8, 9, 10]);
        assert_eq!((lines.drawn(3), lines.drawn(6)), (Some(7), Some(10)));
        lines.listed(&[7, 8, 9]);
        assert_eq!([0, 2, 50].map(|at| lines.down_to(at).len()), [1, 3, 3]);
        lines.listed(&[]);
        assert_eq!(lines.dm_of(2, 4), None);
    }

    const BOTH: On = On { pin_dms: true };

    #[test]
    fn a_collapsed_categorys_rows_go_to_the_end_and_the_length_stays() {
        use phoecord_plugins::pin_dms::categories::Category;
        let mut cat = Category::new("1", "A");
        cat.channels = vec![10, 11, 12];
        cat.collapsed = true;
        let cats = [cat];
        let ids = [1, 12, 2, 11, 10];
        let mut cache = DmCache::default();
        let out = cache.answer(&ids, 1, |ids| dm_section_order(ids, &cats, BOTH));
        assert_eq!(out, Some(&[10, 1, 2, 11, 12][..]));
        assert_eq!(dm_section_order(&ids, &cats, On::default()), None, "off");
    }

    #[test]
    fn unpinning_with_an_empty_cache_or_list_hands_back_the_clients_own() {
        let mut cache = DmCache::default();
        assert_eq!(cache.answer(&[], 1, |ids| dm_order(ids, &[], BOTH)), None);
        assert_eq!(
            cache.answer(&[1, 2], 2, |ids| dm_order(ids, &[], BOTH)),
            None
        );
        let mut fresh = DmCache::default();
        assert_eq!(fresh.answer(&[], 0, |ids| dm_order(ids, &[], BOTH)), None);
    }

    #[test]
    fn unpinning_hands_back_the_clients_list_and_keeps_the_old_copy_alive() {
        let ids = [1, 2, 3];
        let mut cache = DmCache::default();
        let pinned = [3];
        let old = cache
            .answer(&ids, 1, |ids| dm_order(ids, &pinned, BOTH))
            .unwrap()
            .as_ptr();
        assert_eq!(cache.answer(&ids, 2, |ids| dm_order(ids, &[], BOTH)), None);
        assert!(
            cache.out.iter().any(|b| b.as_ptr() == old),
            "a caller may still be reading it"
        );
        let again = cache.answer(&ids, 3, |ids| dm_order(ids, &pinned, BOTH));
        assert_eq!(again, Some(&[3, 1, 2][..]));
    }

    #[test]
    fn a_category_header_names_it_in_its_colour_with_two_clicks() {
        let header = Header {
            name: "Work".into(),
            color: 0x5865F2,
            collapsed: false,
        };
        let node = dm_header(3, &header);
        assert_eq!(node.texts(), ["Work", "\u{25be}", "\u{270e}"]);
        let keys: Vec<usize> = node.presses().iter().map(|p| p.key).collect();
        assert_eq!(
            keys,
            [3 * HEADER_KEYS + KEY_TOGGLE, 3 * HEADER_KEYS + KEY_EDIT]
        );
        assert_eq!(header_click(keys[0]), (3, KEY_TOGGLE));
        assert_eq!(header_click(keys[1]), (3, KEY_EDIT));
        let ids: Vec<&str> = node.presses().iter().map(|p| p.id.as_str()).collect();
        assert_ne!(ids[0], ids[1], "every clickable box has an id of its own");
        let closed = dm_header(
            0,
            &Header {
                collapsed: true,
                ..header
            },
        );
        assert_eq!(closed.texts()[1], "\u{25b8}");
    }

    #[test]
    fn the_chip_has_the_headers_clicks_and_a_short_name() {
        let header = Header {
            name: "A very long category name".into(),
            color: 0x5865F2,
            collapsed: false,
        };
        let chip = dm_chip(1, &header);
        assert_eq!(chip.texts()[0].chars().count(), CHIP_NAME);
        assert!(chip.texts()[0].ends_with('\u{2026}'));
        let keys: Vec<usize> = chip.presses().iter().map(|p| p.key).collect();
        let full: Vec<usize> = dm_header(1, &header)
            .presses()
            .iter()
            .map(|p| p.key)
            .collect();
        assert_eq!(keys, full);
    }

    #[test]
    fn the_chip_has_a_solid_fill_and_the_header_line_is_unchanged() {
        let header = Header {
            name: "Work".into(),
            color: 0x5865F2,
            collapsed: false,
        };
        let surface = |node: Node| node.boxed().unwrap().surface;
        assert!(matches!(
            surface(dm_chip(0, &header)),
            Surface::Backing(Tone::Rgb(_))
        ));
        assert_eq!(surface(dm_header(0, &header)), Surface::Inset);
    }

    #[test]
    fn the_chips_fill_follows_the_theme() {
        let theme = |text: &str| Theme::from_toml(text, "x").expect("a theme").0;
        let light = include_str!("../../../../themes/light.toml");
        assert_eq!(chip_fill(&theme(light)), 0xFF_FFFF);
        let none = include_str!("../../../../themes/default.toml");
        assert_eq!(chip_fill(&theme(none)), CHIP_FILL);
    }

    #[test]
    fn pinned_dms_go_first_and_get_a_pin() {
        assert_eq!(dm_order(&[1, 2, 3], &[3], BOTH), Some(vec![3, 1, 2]));
        assert_eq!(dm_order(&[1, 2, 3], &[3], On::default()), None);
        assert_eq!(dm_mark(3, &[3], BOTH), Some("📌"));
        assert_eq!(dm_mark(2, &[3], BOTH), None);
        assert_eq!(dm_mark(3, &[3], On::default()), None);
        assert_eq!(dm_mark(0, &[0], BOTH), None);
    }

    #[test]
    fn the_dm_cache_reorders_once_per_list_and_pin_version() {
        let mut cache = DmCache::default();
        let mut calls = 0;
        let mut ask = |cache: &mut DmCache, ids: &[u64], v: u64| {
            cache
                .answer(ids, v, |ids| {
                    calls += 1;
                    dm_order(ids, &[2], BOTH)
                })
                .map(<[u64]>::to_vec)
        };
        assert_eq!(ask(&mut cache, &[1, 2], 1), Some(vec![2, 1]));
        assert_eq!(ask(&mut cache, &[1, 2], 1), Some(vec![2, 1]));
        assert_eq!(ask(&mut cache, &[1, 2, 3], 1), Some(vec![2, 1, 3]));
        assert_eq!(ask(&mut cache, &[2, 3], 1), None, "nothing to move");
        assert_eq!(ask(&mut cache, &[2, 3], 2), None);
        assert_eq!(calls, 4);
    }

    #[test]
    fn replaced_copies_stay_alive_for_a_while() {
        let mut cache = DmCache::default();
        let first = cache
            .answer(&[1, 2], 1, |_| Some(vec![2, 1]))
            .unwrap()
            .as_ptr();
        for v in 2..2 + KEEP as u64 - 1 {
            cache.answer(&[1, 2], v, |_| Some(vec![2, 1]));
        }
        assert!(cache.out.iter().any(|b| b.as_ptr() == first));
        assert!(cache.out.len() <= KEEP);
    }

    #[test]
    fn the_dm_cache_stays_bounded_when_nothing_is_to_move() {
        // PinDMs on, no pin out of place: every list or pin change answers `None`.
        let mut cache = DmCache::default();
        for v in 0..100 {
            assert_eq!(cache.answer(&[1, 2, v], v, |_| None), None);
        }
        assert!(cache.out.len() <= 1, "one empty marker, not one per change");
        for v in 100..200 {
            let moved = v % 2 == 0;
            cache.answer(&[1, 2, v], v, |ids| {
                moved.then(|| ids.iter().rev().copied().collect())
            });
        }
        assert!(cache.out.len() <= KEEP);
    }
}
