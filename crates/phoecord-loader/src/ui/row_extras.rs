//! What the message-row plugins of task 2.4.13 add to a row: the part that does not depend on
//! GPUI. [`add`] puts their [`Node`]s under the client's own element, next to what
//! [`super::row_ui::plan`] made for MessageLogger and Translate.
//!
//! - **ReplyTimestamp**: "replying to the message from 12:30" under a reply, in Vencord's two
//!   forms (the time alone when both messages are from the same day, else the day and the time).
//! - **UserMessagesPronouns**: "• he/him" after the author's name in Vencord; the row hook puts
//!   it there (P.10, `hooks::header_name`), and this muted line is drawn only until that worked.
//! - **ShowTimeoutDuration**: the time left of the author's timeout, counting down, in red; with
//!   `displayStyle` `tooltip` only while the row is hovered.
//! - **MessageLinkEmbeds** (P.6): a preview of each linked message, as Vencord's accessory: the
//!   place ("Server · #channel", "Direct Message"), the author's avatar, name and time, the text
//!   (or "[no content, …]") and the pictures; the automod look leaves the avatar out, and
//!   `messageBackgroundColor` puts the linked message on a panel of its own.
//! - **WhoReacted** (P.7): a row of reactions with up to five avatars and "+N", from this
//!   process's plugin or, on a proxy launch, the proxy's. Linux x86-64 instead uses the native button in `hooks::reaction_nodes`;
//!   it never adds this line.
//! - **ShikiCodeblocks**: the message's code blocks again, coloured with the theme's palette, in
//!   a card (the client's own block stays above it: it cannot be replaced from here).
//! - **ReadReceipts** (P.107): "Sent" or "Seen" under your last message in a DM, "Seen" with the
//!   other person's avatar after it when `showAvatar` is on; in a group DM up to three avatars and
//!   "+N", or "Seen by N" without them. Last of the lines, so it sits at the
//!   bottom of the row as in Instagram (the kit has no right alignment: it starts at the text's
//!   left edge).
//!
//! Each of the others follows its Vencord plugin (GPL-3.0-or-later, by Vendicated and
//! contributors; see the plugins' own files); ReadReceipts is PhoeCord's own (its plugin file
//! says why). MessageClickActions has nothing to draw.

use super::clock;
use super::kit::{Hover, Node, Size, Surface, Tone};
use super::motion::Motions;
use super::row_ui::{ROW_GROUP, RowPlan};
use phoecord_i18n::{Args, Localizer};
use phoecord_plugins::message_link_embeds::{Place, Preview};
use phoecord_plugins::read_receipts::Receipt;
use phoecord_plugins::reply_timestamp::Reply;
use phoecord_plugins::shiki_codeblocks::{Block, Kind, Look, MAX_LINES, Palette, highlight};
use phoecord_plugins::show_timeout_duration::Timeout;
use phoecord_plugins::who_reacted::Shown;
use std::time::{Duration, Instant};

/// The keys of these lines' strings, so a test can check both languages have them.
pub const KEYS: &[&str] = &[
    "phoenix-row-reply-time",
    "phoenix-row-timeout",
    "phoenix-row-code-more",
    "phoenix-row-link-dm",
    "phoenix-row-link-server",
    "phoenix-row-link-channel",
    "phoenix-row-link-server-channel",
    "phoenix-row-link-no-files",
    "phoenix-row-link-no-embeds",
    "phoenix-row-link-no-both",
    "phoenix-row-receipt-sent",
    "phoenix-row-receipt-seen",
    "phoenix-row-receipt-seen-by",
];

/// What the four plugins keep about one message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    pub reply: Option<Reply>,
    pub timeout: Option<Timeout>,
    pub pronouns: Option<String>,
    pub code: Option<(Vec<Block>, Look)>,
    /// MessageLinkEmbeds' previews, one per linked message.
    pub links: Vec<Preview>,
    /// WhoReacted: the reactions with their avatars, and whether more are on their way.
    pub reactions: Option<(Vec<Shown>, bool)>,
    /// ReadReceipts: "Sent" or "Seen" under your last message in a DM.
    pub receipt: Option<Receipt>,
}

impl Extras {
    pub fn is_empty(&self) -> bool {
        self.reply.is_none()
            && self.timeout.is_none()
            && self.pronouns.is_none()
            && self.code.is_none()
            && self.links.is_empty()
            && self.reactions.is_none()
            && self.receipt.is_none()
    }
}

fn t1(tr: &Localizer, key: &str, name: &str, value: &str) -> String {
    let mut args = Args::new();
    args.set(name.to_string(), value.to_string());
    tr.t_args(key, &args)
}

/// Vencord's `CountDown` with `showUnits`: the days, hours, minutes and seconds that are not
/// zero, as `1d 2h 3m 4s`; `0s` for less than a second.
pub fn remaining(ms: i64) -> String {
    let total = (ms.max(0) + 999) / 1000;
    let (d, h, m, s) = (
        total / 86_400,
        total % 86_400 / 3600,
        total % 3600 / 60,
        total % 60,
    );
    let parts: Vec<String> = [(d, 'd'), (h, 'h'), (m, 'm'), (s, 's')]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect();
    if parts.is_empty() {
        "0s".into()
    } else {
        parts.join(" ")
    }
}

/// `text` as a row of its numbers and what stands between them, for a text that changes every
/// second: a string is kept for good once drawn (`hooks::element::intern`), and the pieces of a
/// countdown are the same few over and over.
fn ticking(text: &str, tone: Tone, size: Size) -> Node {
    let mut pieces: Vec<String> = Vec::new();
    let mut last = None;
    for c in text.chars() {
        let digit = c.is_ascii_digit();
        if last != Some(digit) {
            pieces.push(String::new());
            last = Some(digit);
        }
        // A piece's own edge spaces would be dropped.
        let c = if c == ' ' { '\u{a0}' } else { c };
        pieces.last_mut().expect("pushed above").push(c);
    }
    let pieces = pieces.into_iter().map(|p| Node::text(p, tone, size));
    Node::row(0.0, pieces.collect())
}

/// ReplyTimestamp's text: the replied-to message's time, with its day when it is not the day of
/// the reply. `offset` is the local time's offset from UTC at a time, in seconds.
pub fn reply_time(reply: &Reply, offset: &dyn Fn(i64) -> i64) -> String {
    clock::short(reply.referenced_ms / 1000, reply.base_ms / 1000, offset)
}

/// A code line's text as one that keeps its spaces: the row's text would fold them.
fn keep_spaces(text: &str) -> String {
    text.replace('\t', "    ").replace(' ', "\u{a0}")
}

/// One code block as a card: the language, then each line as a row of coloured runs.
fn block_node(block: &Block, look: &Look, palette: &Palette) -> Node {
    let mut lines = highlight(&block.lang, &block.code);
    lines.truncate(MAX_LINES);
    let mut rows = Vec::new();
    if look.language_label && !block.lang.is_empty() {
        rows.push(Node::text(
            block.lang.clone(),
            Tone::Rgb(palette.color(Kind::Comment)),
            Size::Caption,
        ));
    }
    for line in lines {
        let runs: Vec<Node> = line
            .into_iter()
            .map(|(text, kind)| {
                Node::text(
                    keep_spaces(&text),
                    Tone::Rgb(palette.color(kind)),
                    Size::Small,
                )
            })
            .collect();
        // An empty line still takes a line's height.
        rows.push(Node::row(
            0.0,
            if runs.is_empty() {
                vec![Node::text("\u{a0}", Tone::Text, Size::Small)]
            } else {
                runs
            },
        ));
    }
    let card = Node::column(1.0, rows);
    // `bgOpacity` 0 draws no card; the card's own fill is the theme's background.
    if look.opacity == 0 {
        card
    } else {
        card.surface(Surface::Card(Tone::Rgb(palette.background)))
    }
}

/// Adds the extras of message `id` to `plan`.
#[allow(clippy::too_many_arguments)]
pub fn add(
    extras: &Extras,
    tr: &Localizer,
    now: Instant,
    now_ms: i64,
    offset: &dyn Fn(i64) -> i64,
    motions: &mut Motions,
    plan: &mut RowPlan,
) {
    if let Some(reply) = &extras.reply {
        let text = t1(
            tr,
            "phoenix-row-reply-time",
            "time",
            &reply_time(reply, offset),
        );
        plan.below
            .push(Node::text(format!("↩ {text}"), Tone::Muted, Size::Caption));
    }
    if let Some(pronouns) = &extras.pronouns {
        plan.below.push(Node::text(
            format!("• {pronouns}"),
            Tone::Muted,
            Size::Small,
        ));
    }
    if let Some(timeout) = &extras.timeout {
        let left = remaining(timeout.until_ms - now_ms);
        let mut line = ticking(
            &t1(tr, "phoenix-row-timeout", "time", &left),
            Tone::Danger,
            Size::Small,
        );
        if timeout.hover_only {
            line = line.hover(Hover::Reveal {
                group: ROW_GROUP,
                until: 0.0,
            });
            // Hidden, it needs no redraws: the client renders the row when the pointer comes
            // over it or leaves it, so what is revealed is the time left at that moment.
            plan.reveals = true;
        } else {
            plan.counts = true;
        }
        plan.below.push(line);
    }
    for preview in &extras.links {
        plan.below.push(link_preview(preview, tr, now_ms, offset));
    }
    if let Some((shown, waiting)) = &extras.reactions {
        if !shown.is_empty() {
            plan.below.push(reactions_node(shown));
        }
        if *waiting {
            motions.hold(now + WAITING);
        }
    }
    if let Some((blocks, look)) = &extras.code {
        for block in blocks {
            let node = block_node(block, look, &look.palette);
            let hidden = hidden_lines(block);
            plan.below.push(if hidden > 0 {
                Node::column(
                    2.0,
                    vec![
                        node,
                        Node::text(
                            t1(tr, "phoenix-row-code-more", "count", &hidden.to_string()),
                            Tone::Muted,
                            Size::Caption,
                        ),
                    ],
                )
            } else {
                node
            });
        }
    }
    if let Some(receipt) = &extras.receipt {
        plan.below.push(receipt_node(receipt, tr));
    }
}

/// The avatar's side next to "Seen", in pixels.
const RECEIPT_FACE: f32 = 14.0;

/// ReadReceipts' line: the word, then the avatars of who saw it and how many more did.
fn receipt_node(receipt: &Receipt, tr: &Localizer) -> Node {
    let word = match receipt.count {
        Some(n) => t1(tr, "phoenix-row-receipt-seen-by", "count", &n.to_string()),
        None if receipt.seen => tr.t("phoenix-row-receipt-seen"),
        None => tr.t("phoenix-row-receipt-sent"),
    };
    let mut parts = vec![Node::text(word, Tone::Muted, Size::Caption)];
    for (user, hash) in &receipt.faces {
        let url = phoecord_plugins::who_reacted::avatar_url(*user, hash.as_deref());
        parts.push(Node::image(url, RECEIPT_FACE, RECEIPT_FACE));
    }
    if receipt.more > 0 {
        let more = format!("+{}", receipt.more);
        parts.push(Node::text(more, Tone::Muted, Size::Caption));
    }
    Node::row(4.0, parts)
}

/// The avatar's side in a preview, in pixels.
const AVATAR: f32 = 32.0;

/// Where a preview's message is, as its header says.
fn place(tr: &Localizer, place: &Place) -> String {
    let mut args = Args::new();
    let key = match place {
        Place::DirectMessage => "phoenix-row-link-dm",
        Place::Server { guild, channel } => {
            if let Some(g) = guild {
                args.set("server", g.clone());
            }
            if let Some(c) = channel {
                args.set("channel", c.clone());
            }
            match (guild, channel) {
                (Some(_), Some(_)) => "phoenix-row-link-server-channel",
                (None, Some(_)) => "phoenix-row-link-channel",
                (_, None) => "phoenix-row-link-server",
            }
        }
    };
    tr.t_args(key, &args)
}

/// Vencord's `noContent`: what a message with no text holds.
fn no_content(tr: &Localizer, files: usize, embeds: usize) -> Option<String> {
    let mut args = Args::new();
    args.set("files", files as i64);
    args.set("embeds", embeds as i64);
    let key = match (files, embeds) {
        (0, 0) => return None,
        (_, 0) => "phoenix-row-link-no-files",
        (0, _) => "phoenix-row-link-no-embeds",
        _ => "phoenix-row-link-no-both",
    };
    Some(tr.t_args(key, &args))
}

/// One linked message under the row.
fn link_preview(
    preview: &Preview,
    tr: &Localizer,
    now_ms: i64,
    offset: &dyn Fn(i64) -> i64,
) -> Node {
    let mut name = vec![Node::text(preview.author.clone(), Tone::Text, Size::Small)];
    if let Some(time) = preview.time.as_deref().and_then(clock::parse) {
        name.push(Node::text(
            clock::short(time, now_ms / 1000, offset),
            Tone::Muted,
            Size::Caption,
        ));
    }
    let mut body = vec![Node::row(6.0, name)];
    if !preview.text.is_empty() {
        body.push(Node::text(preview.text.clone(), Tone::Text, Size::Small));
    } else if let Some(text) = no_content(tr, preview.attachments, preview.embeds) {
        body.push(Node::text(text, Tone::Muted, Size::Small));
    }
    body.extend(
        preview
            .pictures
            .iter()
            .map(|p| Node::image(p.url.clone(), p.width as f32, p.height as f32)),
    );
    let body = Node::column(2.0, body);
    let mut message = if preview.compact {
        body
    } else {
        Node::row(
            8.0,
            vec![Node::image(preview.avatar.clone(), AVATAR, AVATAR), body],
        )
    };
    if preview.background {
        message = message.surface(Surface::Card(Tone::Muted));
    }
    Node::column(
        6.0,
        vec![
            Node::text(place(tr, &preview.place), Tone::Muted, Size::Caption),
            message,
        ],
    )
    .surface(Surface::Quote(Tone::Muted))
}

/// An avatar's or a custom emoji's side under a reaction, in pixels.
const FACE: f32 = 16.0;
/// How long a row keeps asking for frames after a draw while reactors are on their way.
const WAITING: Duration = Duration::from_millis(250);

/// The reactions with who reacted, as one wrapping row of pills.
fn reactions_node(shown: &[Shown]) -> Node {
    let pills = shown
        .iter()
        .map(|s| {
            let mut parts = vec![match s.emoji.image() {
                Some(url) => Node::image(url, FACE, FACE),
                None => Node::text(s.emoji.name.clone(), Tone::Text, Size::Small),
            }];
            parts.extend(s.avatars.iter().map(|(user, hash)| {
                let url = phoecord_plugins::who_reacted::avatar_url(*user, hash.as_deref());
                Node::image(url, FACE, FACE)
            }));
            if s.more > 0 {
                parts.push(Node::text(
                    format!("+{}", s.more),
                    Tone::Muted,
                    Size::Caption,
                ));
            }
            Node::row(3.0, parts).surface(Surface::Pill(Tone::Muted))
        })
        .collect();
    Node::row(6.0, pills).wrap_children()
}

/// How many of a block's lines [`MAX_LINES`] cuts off.
fn hidden_lines(block: &Block) -> usize {
    block.code.lines().count().saturating_sub(MAX_LINES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_plugins::shiki_codeblocks::extract_blocks;

    fn plan_of(extras: &Extras, now_ms: i64, motions: &mut Motions) -> RowPlan {
        let mut plan = RowPlan::default();
        add(
            extras,
            &Localizer::new("en"),
            Instant::now(),
            now_ms,
            &|_| 0,
            motions,
            &mut plan,
        );
        plan
    }

    #[test]
    fn a_countdown_shows_the_units_that_are_not_zero() {
        assert_eq!(remaining(3_600_000), "1h");
        assert_eq!(remaining(93_784_000), "1d 2h 3m 4s");
        assert_eq!(remaining(61_000), "1m 1s");
        assert_eq!(remaining(1), "1s", "a started second counts");
        assert_eq!(remaining(0), "0s");
        assert_eq!(remaining(-5), "0s");
    }

    #[test]
    fn a_reply_shows_the_time_alone_on_the_same_day_and_the_day_otherwise() {
        let same = Reply {
            referenced_ms: 1_796_385_600_000,
            base_ms: 1_796_385_660_000,
        };
        assert_eq!(reply_time(&same, &|_| 0), "12:00");
        let other = Reply {
            referenced_ms: 1_796_385_600_000 - 86_400_000,
            base_ms: 1_796_385_660_000,
        };
        assert_eq!(reply_time(&other, &|_| 0), "03.12 12:00");
    }

    #[test]
    fn the_lines_are_drawn_under_the_row_in_both_languages() {
        let extras = Extras {
            reply: Some(Reply {
                referenced_ms: 1_796_385_600_000,
                base_ms: 1_796_385_660_000,
            }),
            timeout: Some(Timeout {
                until_ms: 1_796_385_660_000 + 61_000,
                hover_only: false,
            }),
            pronouns: Some("he/him".into()),
            code: None,
            links: Vec::new(),
            reactions: None,
            receipt: None,
        };
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 1_796_385_660_000, &mut motions);
        let texts: Vec<String> = plan
            .below
            .iter()
            .flat_map(|n| n.texts().into_iter().map(str::to_string))
            .collect();
        assert_eq!(
            texts,
            [
                "↩ replying to the message from 12:00",
                "• he/him",
                "1",
                "m\u{a0}",
                "1",
                "s\u{a0}timeout\u{a0}remaining"
            ]
        );
        assert!(!plan.reveals);
        assert!(plan.counts, "the countdown asks for the next second");
        assert!(
            !motions.moving(Instant::now()),
            "and not for every frame until then"
        );
        for lang in ["en", "ru"] {
            let tr = Localizer::new(lang);
            for key in KEYS {
                assert!(tr.try_t(key).is_some(), "{lang}: {key} missing");
            }
        }
    }

    #[test]
    fn an_hour_of_countdown_draws_from_few_strings() {
        let mut seen = std::collections::HashSet::new();
        for ms in (0..3_600).map(|s| s * 1000) {
            let line = ticking(&remaining(ms), Tone::Danger, Size::Small);
            seen.extend(line.texts().into_iter().map(str::to_string));
        }
        assert!(seen.len() < 70, "{}", seen.len());
    }

    #[test]
    fn a_receipt_is_the_last_line_with_the_avatar_when_seen() {
        let sent = Extras {
            receipt: Some(Receipt::default()),
            ..Extras::default()
        };
        assert!(!sent.is_empty());
        let plan = plan_of(&sent, 0, &mut Motions::new(false));
        assert_eq!(plan.below.last().unwrap().texts(), ["Sent"]);
        let seen = Extras {
            pronouns: Some("they/them".into()),
            receipt: Some(Receipt {
                seen: true,
                faces: vec![(20, Some("0123456789abcdef0123456789abcdef".into()))],
                ..Receipt::default()
            }),
            ..Extras::default()
        };
        let plan = plan_of(&seen, 0, &mut Motions::new(false));
        let last = plan.below.last().unwrap();
        assert_eq!(last.texts(), ["Seen"]);
        let children = &last.boxed().unwrap().children;
        assert!(matches!(
            &children[1],
            Node::Image { url, .. } if url.contains("/avatars/20/0123456789abcdef")
        ));
    }

    #[test]
    fn a_groups_receipt_has_avatars_and_a_number() {
        let last = |receipt| {
            let extras = Extras {
                receipt: Some(receipt),
                ..Extras::default()
            };
            let plan = plan_of(&extras, 0, &mut Motions::new(false));
            plan.below.last().unwrap().clone()
        };
        let many = last(Receipt {
            seen: true,
            faces: vec![(20, None), (21, None), (22, None)],
            more: 4,
            count: None,
        });
        assert_eq!(many.texts(), ["Seen", "+4"]);
        assert_eq!(many.boxed().unwrap().children.len(), 5);
        let counted = last(Receipt {
            seen: true,
            count: Some(2),
            ..Receipt::default()
        });
        assert_eq!(
            counted
                .texts()
                .concat()
                .replace(['\u{2068}', '\u{2069}'], ""),
            "Seen by 2"
        );
    }

    #[test]
    fn a_tooltip_timeout_is_revealed_by_the_row() {
        let extras = Extras {
            timeout: Some(Timeout {
                until_ms: 10_000,
                hover_only: true,
            }),
            ..Extras::default()
        };
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 0, &mut motions);
        assert!(plan.reveals);
        // Nothing is asked for while it is hidden; a render on hover shows the time left then.
        assert!(!plan.counts);
        assert!(!motions.moving(Instant::now()));
        let hovered = plan_of(&extras, 4_000, &mut motions);
        assert_eq!(
            hovered.below[0].texts(),
            ["6", "s\u{a0}timeout\u{a0}remaining"]
        );
        let node = plan.below[0]
            .boxed()
            .expect("hover wraps the text in a box");
        assert!(matches!(
            node.hover,
            Hover::Reveal {
                group: ROW_GROUP,
                ..
            }
        ));
    }

    #[test]
    fn code_is_drawn_in_the_themes_colours_and_keeps_its_spaces() {
        let look = Look::default();
        let blocks = extract_blocks("```rust\nlet x = 1;\n    // done\n```");
        let extras = Extras {
            code: Some((blocks, look.clone())),
            ..Extras::default()
        };
        let plan = plan_of(&extras, 0, &mut Motions::new(false));
        let card = plan.below[0].boxed().unwrap();
        assert!(matches!(card.surface, Surface::Card(Tone::Rgb(0x1E1E1E))));
        let texts = plan.below[0].texts();
        assert_eq!(texts[0], "rust", "the language label");
        assert!(texts.contains(&"let"));
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("\u{a0}\u{a0}\u{a0}\u{a0}")),
            "{texts:?}"
        );
        // The keyword is in the keyword colour.
        let keyword = card.children[1].boxed().unwrap().children[0].clone();
        assert!(matches!(
            keyword,
            Node::Text { tone: Tone::Rgb(c), .. } if c == look.palette.color(Kind::Keyword)
        ));
    }

    #[test]
    fn a_zero_opacity_has_no_card_and_a_long_block_is_cut_and_counted() {
        let look = Look {
            opacity: 0,
            language_label: false,
            ..Look::default()
        };
        let long = format!("```js\n{}```", "x\n".repeat(MAX_LINES + 5));
        let extras = Extras {
            code: Some((extract_blocks(&long), look)),
            ..Extras::default()
        };
        let plan = plan_of(&extras, 0, &mut Motions::new(false));
        let texts = plan.below[0].texts();
        assert!(
            texts.iter().any(|t| t.contains("5 more lines")),
            "{texts:?}"
        );
        let inner = plan.below[0].boxed().unwrap().children[0].boxed().unwrap();
        assert_eq!(inner.surface, Surface::Plain);
        assert_eq!(inner.children.len(), MAX_LINES);
    }

    fn preview(compact: bool, background: bool) -> Preview {
        use phoecord_plugins::message_link_embeds::Picture;
        Preview {
            url: "https://discord.com/channels/1/2/3".into(),
            place: Place::Server {
                guild: Some("Dev".into()),
                channel: Some("general".into()),
            },
            author: "Zed".into(),
            avatar: "https://cdn.discordapp.com/avatars/5/abc.png?size=64".into(),
            time: Some("2026-12-04T12:00:00Z".into()),
            text: "hello world".into(),
            attachments: 1,
            embeds: 0,
            pictures: vec![Picture {
                url: "https://media/x.png".into(),
                width: 400,
                height: 200,
            }],
            compact,
            background,
        }
    }

    #[test]
    fn a_linked_message_is_drawn_as_vencords_preview() {
        let extras = Extras {
            links: vec![preview(false, false)],
            ..Extras::default()
        };
        assert!(!extras.is_empty());
        let mut motions = Motions::new(false);
        let plan = plan_of(&extras, 1_796_385_660_000, &mut motions);
        assert_eq!(plan.below.len(), 1);
        let card = plan.below[0].boxed().unwrap();
        assert_eq!(card.surface, Surface::Quote(Tone::Muted));
        assert_eq!(
            plan.below[0].texts(),
            ["Dev · #general", "Zed", "12:00", "hello world"]
        );
        // The avatar, then the picture.
        let images = |n: &Node| -> Vec<(String, f32)> {
            fn walk(n: &Node, out: &mut Vec<(String, f32)>) {
                match n {
                    Node::Image { url, width, .. } => out.push((url.clone(), *width)),
                    Node::Box(b) => b.children.iter().for_each(|c| walk(c, out)),
                    Node::Text { .. } | Node::Icon { .. } => {}
                }
            }
            let mut out = Vec::new();
            walk(n, &mut out);
            out
        };
        assert_eq!(
            images(&plan.below[0]),
            [
                (
                    "https://cdn.discordapp.com/avatars/5/abc.png?size=64".into(),
                    32.0
                ),
                ("https://media/x.png".into(), 400.0)
            ]
        );
        // The automod look has no avatar; the panel setting puts the message on a card.
        let extras = Extras {
            links: vec![preview(true, true)],
            ..Extras::default()
        };
        let plan = plan_of(&extras, 1_796_385_660_000, &mut motions);
        assert_eq!(images(&plan.below[0]).len(), 1);
        let message = plan.below[0].boxed().unwrap().children[1].boxed().unwrap();
        assert_eq!(message.surface, Surface::Card(Tone::Muted));
    }

    #[test]
    fn a_linked_message_without_text_says_what_it_holds_in_both_languages() {
        let en = Localizer::new("en");
        let ru = Localizer::new("ru");
        assert_eq!(no_content(&en, 0, 0), None);
        assert_eq!(no_content(&en, 1, 0).unwrap(), "[no content, 1 attachment]");
        assert_eq!(no_content(&en, 0, 2).unwrap(), "[no content, 2 embeds]");
        assert_eq!(
            no_content(&en, 2, 1).unwrap(),
            "[no content, 2 attachments and 1 embed]"
        );
        assert_eq!(no_content(&ru, 3, 0).unwrap(), "[без текста, вложений: 3]");
        assert_eq!(place(&en, &Place::DirectMessage), "Direct Message");
        assert_eq!(
            place(
                &en,
                &Place::Server {
                    guild: None,
                    channel: Some("general".into())
                }
            ),
            "Server · #general"
        );
        assert_eq!(
            place(
                &ru,
                &Place::Server {
                    guild: None,
                    channel: None
                }
            ),
            "Сервер"
        );
    }

    #[test]
    fn who_reacted_shows_the_emoji_the_avatars_and_the_rest() {
        use phoecord_plugins::who_reacted::Emoji;
        let face = |n: u64| (n << 22, None);
        let extras = Extras {
            reactions: Some((
                vec![
                    Shown {
                        emoji: Emoji {
                            name: "👍".into(),
                            id: None,
                            animated: false,
                        },
                        count: 7,
                        avatars: (0..5).map(face).collect(),
                        more: 2,
                    },
                    Shown {
                        emoji: Emoji {
                            name: "party".into(),
                            id: Some(555),
                            animated: false,
                        },
                        count: 1,
                        avatars: vec![face(1)],
                        more: 0,
                    },
                ],
                false,
            )),
            ..Extras::default()
        };
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 0, &mut motions);
        assert_eq!(plan.below.len(), 1);
        assert_eq!(plan.below[0].texts(), ["👍", "+2"]);
        let row = plan.below[0].boxed().unwrap();
        assert!(row.wrap);
        let pills: Vec<usize> = row
            .children
            .iter()
            .map(|p| p.boxed().unwrap().children.len())
            .collect();
        assert_eq!(
            pills,
            [7, 2],
            "emoji, five avatars, +2; custom emoji and one avatar"
        );
        assert!(!motions.moving(Instant::now()));
        // Still waiting: nothing drawn yet, but frames are asked for.
        let extras = Extras {
            reactions: Some((Vec::new(), true)),
            ..Extras::default()
        };
        let now = Instant::now();
        let mut motions = Motions::new(true);
        let plan = plan_of(&extras, 0, &mut motions);
        assert!(plan.below.is_empty());
        assert!(motions.moving(now));
    }
}
