//! ReadReceipts: Instagram-style receipts under your own last message in a direct message (P.107,
//! GitHub issue #1184).
//!
//! Written for PhoeCord from the behaviour the issue and the README of the userplugin
//! ReadReceiptsVencord describe; that repository carries no license, so none of its code is used.
//!
//! Discord tells nobody whether another user read a message. "Seen" is therefore an estimate,
//! as in the reference: your last message in a 1:1 DM shows "Sent" until the other person shows
//! activity in that DM after it, then "Seen", with their avatar when `showAvatar` is on. What
//! counts as activity, seen by this client after your message:
//!
//! - they send a message there (`MESSAGE_CREATE`, also in history the client loads);
//! - they edit one of their messages there (`MESSAGE_UPDATE` with an `edited_timestamp`);
//! - they start typing there (`TYPING_START`);
//! - they react to a message there (`MESSAGE_REACTION_ADD`).
//!
//! A group DM (4.5.7) says "Seen" once anyone in it showed such activity, with the avatars of the
//! first [`MAX_FACES`] and the number of the others; with `showAvatar` off it says how many. Who
//! leaves the group is taken out of the line, which still says "Seen": somebody saw it. Who joins
//! later counts from their first activity.
//!
//! Server channels are left out. Nothing is sent and
//! nothing is changed: the plugin only keeps notes ([`shared_receipts`]), which the message-row
//! hook in the same process reads to draw the line under the message (`ui::row_extras` in the
//! loader). It records state only, so it may run as the loader's observer behind a proxy.
//!
//! A DM is known by its type: `channel_type` on `MESSAGE_CREATE`, the channels of `READY`,
//! `CHANNEL_CREATE` / `CHANNEL_UPDATE` and the client's `GET /users/@me/channels`. A message
//! without a server whose channel type is not known yet counts as in a 1:1 DM.

use crate::bounded::Bounded;
use crate::state::private_channels;
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub const PLUGIN_ID: &str = "read_receipts";
/// Setting: show "Sent" before the recipient's activity (else nothing until "Seen").
pub const SHOW_SENT: &str = "showSent";
/// Setting: the recipient's avatar next to "Seen".
pub const SHOW_AVATAR: &str = "showAvatar";

/// Channel types of Discord's API.
const DM: i64 = 1;
const GROUP_DM: i64 = 3;

/// Message types of Discord's API: from "someone was added to the group" to "a message was pinned"
/// (added, removed, a call, the name, the icon, a pin) they are notes about the channel.
const ABOUT_CHANNEL: std::ops::RangeInclusive<i64> = 1..=6;
/// "Someone was taken out of the group": by the author, or the author left.
const REMOVED: i64 = 2;

/// The most avatars next to "Seen"; the others are a number.
pub const MAX_FACES: usize = 3;

/// The most DMs, messages and users kept; the oldest go first.
const MAX_CHANNELS: usize = 2_000;
const MAX_USERS: usize = 5_000;
/// The most rows waiting to be drawn again.
const MAX_DIRTY: usize = 256;

/// What the row of one of your messages shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    /// "Seen" (else "Sent").
    pub seen: bool,
    /// Who saw it and their avatar hash (`None`: the default avatar), at most [`MAX_FACES`], when
    /// `showAvatar` is on.
    pub faces: Vec<(u64, Option<String>)>,
    /// How many more than `faces` saw it.
    pub more: usize,
    /// In a group DM with `showAvatar` off: how many saw it, unless all of them left.
    pub count: Option<usize>,
}

/// Your last message in one DM and who showed activity after it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Note {
    message: u64,
    /// The newest message of the channel that said anything about its people, for what comes
    /// without an id of its own (typing, a reaction).
    newest: u64,
    /// Someone did, even if they have left the group since.
    seen: bool,
    /// Who did or left since, the first one first.
    people: Vec<Person>,
}

/// What is known last of somebody in the channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Person {
    id: u64,
    /// The message that said so, or the newest one then. History is read again and again, so an
    /// older message changes nothing.
    at: u64,
    /// They were active and are still there; else they left.
    there: bool,
}

impl Note {
    fn there(&self) -> impl Iterator<Item = u64> + '_ {
        self.people.iter().filter(|p| p.there).map(|p| p.id)
    }
}

struct Inner {
    /// DM and group DM channels with their type.
    types: Bounded<u64, i64>,
    /// Per DM, your last message there.
    last: Bounded<u64, Note>,
    /// Your noted messages, with their channel.
    channel_of: Bounded<u64, u64>,
    /// user -> avatar hash.
    avatars: Bounded<u64, Option<String>>,
    /// Messages whose receipt changed ([`Receipts::take_dirty`]).
    dirty: Vec<u64>,
    show_sent: bool,
    show_avatar: bool,
}

/// The plugin's notes, read by the loader's row hook.
pub struct Receipts {
    inner: Mutex<Inner>,
}

impl Default for Receipts {
    fn default() -> Self {
        Receipts {
            inner: Mutex::new(Inner {
                types: Bounded::new(MAX_CHANNELS),
                last: Bounded::new(MAX_CHANNELS),
                channel_of: Bounded::new(MAX_CHANNELS),
                avatars: Bounded::new(MAX_USERS),
                dirty: Vec::new(),
                show_sent: true,
                show_avatar: true,
            }),
        }
    }
}

impl Inner {
    fn learn_user(&mut self, user: &Val) {
        let Some(id) = user.id_at(&["id"]) else {
            return;
        };
        let hash = user
            .get("avatar")
            .and_then(Val::as_str)
            .filter(|h| crate::mention_avatars::is_hash(h))
            .map(str::to_owned);
        self.avatars.insert(id, hash);
    }

    fn learn_channel(&mut self, channel: &Val) {
        let (Some(id), Some(kind)) = (
            channel.id_at(&["id"]),
            channel.get("type").and_then(Val::as_i64),
        ) else {
            return;
        };
        if kind == DM || kind == GROUP_DM {
            self.types.insert(id, kind);
        }
        if kind != DM && kind != GROUP_DM {
            self.forget_channel(id);
        }
        let recipients = channel.get("recipients").map(Val::as_list).unwrap_or(&[]);
        for user in recipients {
            self.learn_user(user);
        }
        if kind == GROUP_DM && !recipients.is_empty() {
            let there: Vec<u64> = recipients.iter().filter_map(|u| u.id_at(&["id"])).collect();
            let gone: Vec<u64> = self.last.get(&id).map_or(Vec::new(), |note| {
                note.there().filter(|user| !there.contains(user)).collect()
            });
            for user in gone {
                self.heard(id, user, None, false);
            }
        }
    }

    fn forget_channel(&mut self, channel: u64) {
        if let Some(note) = self.last.get(&channel).cloned() {
            self.last.remove(&channel);
            self.channel_of.remove(&note.message);
            self.draw_again(note.message);
        }
    }

    fn draw_again(&mut self, message: u64) {
        if self.dirty.contains(&message) {
            return;
        }
        if self.dirty.len() == MAX_DIRTY {
            self.dirty.remove(0);
        }
        self.dirty.push(message);
    }

    /// Whether a message or event of `channel` (with `guild`, and the `channel_type` it carried)
    /// is in a DM, 1:1 or a group.
    fn is_private(&self, channel: u64, guild: Option<u64>, kind: Option<i64>) -> bool {
        if guild.is_some() {
            return false;
        }
        match kind.or_else(|| self.types.get(&channel).copied()) {
            Some(kind) => kind == DM || kind == GROUP_DM,
            None => true,
        }
    }

    fn is_group(&self, channel: u64) -> bool {
        self.types.get(&channel) == Some(&GROUP_DM)
    }

    /// A message `d` of `user` (`mine`: yours) that is about the group itself and so neither a
    /// message of yours to note nor activity: yours of any such kind, and "left the group", which
    /// also takes the one who is gone out of the line.
    fn about_group(&mut self, channel: u64, user: u64, mine: bool, d: &Val) -> bool {
        if !self.is_group(channel) {
            return false;
        }
        let kind = d.get("type").and_then(Val::as_i64).unwrap_or(0);
        let mut left = false;
        if kind == REMOVED {
            for gone in d.get("mentions").map(Val::as_list).unwrap_or(&[]) {
                if let Some(gone) = gone.id_at(&["id"]) {
                    left |= gone == user;
                    self.heard(channel, gone, d.id_at(&["id"]), false);
                }
            }
        }
        left || (mine && ABOUT_CHANNEL.contains(&kind))
    }

    /// Your message `message` in DM `channel`: the newest one becomes the noted one.
    fn sent(&mut self, channel: u64, message: u64) {
        if self
            .last
            .get(&channel)
            .is_some_and(|n| n.message >= message)
        {
            return;
        }
        self.forget_channel(channel);
        self.last.insert(
            channel,
            Note {
                message,
                newest: message,
                seen: false,
                people: Vec::new(),
            },
        );
        self.channel_of.insert(message, channel);
        self.draw_again(message);
    }

    /// `user` showed activity in DM `channel` (`there`) or left it. `message` is the id of the
    /// message that says so, if one does: one older than yours, or than what is known of them
    /// already, says nothing new.
    fn heard(&mut self, channel: u64, user: u64, message: Option<u64>, there: bool) {
        let Some(mut note) = self.last.get(&channel).cloned() else {
            return;
        };
        if message.is_some_and(|id| id < note.message) {
            return;
        }
        let at = message.unwrap_or(note.newest);
        note.newest = note.newest.max(at);
        let was_seen = note.seen;
        note.seen |= there;
        let person = Person {
            id: user,
            at,
            there,
        };
        let known = note.people.iter().position(|p| p.id == user);
        let was_there = known.is_some_and(|i| note.people[i].there);
        match known {
            Some(i) if message.is_some() && note.people[i].at >= at => {}
            Some(i) if was_there == there => note.people[i] = person,
            Some(i) => {
                note.people.remove(i);
                note.people.push(person);
            }
            None => note.people.push(person),
        }
        let is_there = note.there().any(|id| id == user);
        if note.seen != was_seen || is_there != was_there {
            self.draw_again(note.message);
        }
        self.last.insert(channel, note);
    }

    fn deleted(&mut self, channel: u64, message: u64) {
        if self
            .last
            .get(&channel)
            .is_some_and(|n| n.message == message)
        {
            self.forget_channel(channel);
        }
    }
}

impl Receipts {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the row of message `id` shows: only your last message in a DM has a receipt, and
    /// "Sent" only with `showSent`.
    pub fn of_message(&self, id: u64) -> Option<Receipt> {
        let inner = self.lock();
        let channel = *inner.channel_of.get(&id)?;
        let note = inner.last.get(&channel).filter(|n| n.message == id)?;
        if !note.seen {
            return inner.show_sent.then(Receipt::default);
        }
        let there = note.there().count();
        let mut receipt = Receipt {
            seen: true,
            ..Receipt::default()
        };
        if inner.show_avatar {
            let faces = note.there().take(MAX_FACES);
            receipt.faces = faces
                .map(|user| (user, inner.avatars.get(&user).cloned().flatten()))
                .collect();
            receipt.more = there - receipt.faces.len();
        } else if inner.is_group(channel) && there > 0 {
            receipt.count = Some(there);
        }
        Some(receipt)
    }

    /// The messages whose receipt changed since the last call: a row on screen is drawn again
    /// only when the client is asked to.
    pub fn take_dirty(&self) -> Vec<u64> {
        std::mem::take(&mut self.lock().dirty)
    }

    fn set_options(&self, show_sent: bool, show_avatar: bool) {
        let mut inner = self.lock();
        inner.show_sent = show_sent;
        inner.show_avatar = show_avatar;
    }
}

/// The notes of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_receipts() -> Arc<Receipts> {
    static SHARED: OnceLock<Arc<Receipts>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// The dispatches the plugin reads.
const EVENTS: &[&str] = &[
    "READY",
    "READY_SUPPLEMENTAL",
    "CHANNEL_CREATE",
    "CHANNEL_UPDATE",
    "CHANNEL_DELETE",
    "CHANNEL_RECIPIENT_REMOVE",
    "MESSAGE_CREATE",
    "MESSAGE_UPDATE",
    "MESSAGE_DELETE",
    "TYPING_START",
    "MESSAGE_REACTION_ADD",
];

/// The REST answers the plugin reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// `GET /channels/{id}/messages`: the history the client loads.
    History(u64),
    /// `GET /users/@me/channels`: the DM list.
    Channels,
}

fn route_of(method: &str, route: &str) -> Option<Route> {
    if method != "GET" {
        return None;
    }
    let path = route.split('?').next().unwrap_or_default();
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["channels", channel, "messages"] => channel.parse().ok().map(Route::History),
        ["users", "@me", "channels"] => Some(Route::Channels),
        _ => None,
    }
}

fn bool_setting(host: &dyn Host, key: &str) -> bool {
    host.setting(key).and_then(|v| v.as_bool()).unwrap_or(true)
}

pub struct ReadReceipts {
    manifest: Manifest,
    receipts: Arc<Receipts>,
}

impl ReadReceipts {
    pub fn new() -> ReadReceipts {
        ReadReceipts::with_store(Arc::default())
    }

    /// A plugin that writes its notes to `receipts`.
    pub fn with_store(receipts: Arc<Receipts>) -> ReadReceipts {
        let mut manifest = Manifest::new(
            PLUGIN_ID,
            "ReadReceipts",
            env!("CARGO_PKG_VERSION"),
            "Shows Sent and Seen under your last message in a DM, estimated from the other person's activity",
        );
        manifest.authors = vec!["ibryew".into()];
        manifest.layers = vec![phoecord_core::Layer::Network, phoecord_core::Layer::Ui];
        ReadReceipts { manifest, receipts }
    }

    fn mine(host: &dyn Host, me: Option<u64>, user: u64) -> bool {
        me == Some(user) || host.self_ids().contains(&user)
    }

    fn message(&self, host: &dyn Host, d: &Val, created: bool) {
        let (Some(id), Some(channel)) = (d.id_at(&["id"]), d.id_at(&["channel_id"])) else {
            return;
        };
        let Some(author) = d.at(&["author"]) else {
            return;
        };
        let Some(author_id) = author.id_at(&["id"]) else {
            return;
        };
        let me = host.self_id();
        let mut inner = self.receipts.lock();
        let kind = d.get("channel_type").and_then(Val::as_i64);
        if let Some(kind) = kind.filter(|k| *k == DM || *k == GROUP_DM) {
            inner.types.insert(channel, kind);
        }
        if !inner.is_private(channel, d.id_at(&["guild_id"]), kind) {
            return;
        }
        let mine = Self::mine(host, me, author_id);
        if inner.about_group(channel, author_id, mine, d) {
            return;
        }
        let edited = d
            .get("edited_timestamp")
            .is_some_and(|t| t.as_str().is_some());
        if mine {
            if created {
                inner.sent(channel, id);
            }
            return;
        }
        inner.learn_user(author);
        if created {
            inner.heard(channel, author_id, Some(id), true);
        } else if edited {
            inner.heard(channel, author_id, None, true);
        }
    }

    /// A history page, newest first: your newest message in it, and who wrote after it.
    fn history(&self, host: &dyn Host, channel: u64, messages: &[Val]) {
        let me = host.self_id();
        let mut inner = self.receipts.lock();
        // History carries no channel type: only a channel known as a DM is read.
        if inner.types.get(&channel).is_none() {
            return;
        }
        // Oldest first, as it happened: who wrote and left the group is not in the line.
        let mut messages: Vec<&Val> = messages.iter().collect();
        messages.sort_by_key(|m| m.id_at(&["id"]));
        for m in messages {
            let (Some(id), Some(author)) = (m.id_at(&["id"]), m.at(&["author"])) else {
                continue;
            };
            let Some(author_id) = author.id_at(&["id"]) else {
                continue;
            };
            let mine = Self::mine(host, me, author_id);
            if inner.about_group(channel, author_id, mine, m) {
                continue;
            }
            if mine {
                inner.sent(channel, id);
            } else {
                inner.learn_user(author);
                inner.heard(channel, author_id, Some(id), true);
            }
        }
    }

    fn dispatch(&self, host: &dyn Host, name: &str, d: &Val) {
        match name {
            "READY" | "READY_SUPPLEMENTAL" => {
                let mut inner = self.receipts.lock();
                for user in d.get("users").map(Val::as_list).unwrap_or(&[]) {
                    inner.learn_user(user);
                }
                for channel in private_channels(d) {
                    inner.learn_channel(channel);
                }
            }
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" => self.receipts.lock().learn_channel(d),
            "CHANNEL_DELETE" => {
                if let Some(id) = d.id_at(&["id"]) {
                    self.receipts.lock().forget_channel(id);
                }
            }
            "CHANNEL_RECIPIENT_REMOVE" => {
                let gone = d.id_at(&["user", "id"]);
                if let (Some(channel), Some(gone)) = (d.id_at(&["channel_id"]), gone) {
                    let mut inner = self.receipts.lock();
                    inner.heard(channel, gone, None, false);
                }
            }
            "MESSAGE_CREATE" => self.message(host, d, true),
            "MESSAGE_UPDATE" => self.message(host, d, false),
            "MESSAGE_DELETE" => {
                if let (Some(id), Some(channel)) = (d.id_at(&["id"]), d.id_at(&["channel_id"])) {
                    self.receipts.lock().deleted(channel, id);
                }
            }
            "TYPING_START" | "MESSAGE_REACTION_ADD" => {
                let (Some(channel), Some(user)) = (d.id_at(&["channel_id"]), d.id_at(&["user_id"]))
                else {
                    return;
                };
                if Self::mine(host, host.self_id(), user) {
                    return;
                }
                let mut inner = self.receipts.lock();
                if inner.is_private(channel, d.id_at(&["guild_id"]), None) {
                    inner.heard(channel, user, None, true);
                }
            }
            _ => {}
        }
    }
}

impl Default for ReadReceipts {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ReadReceipts {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => EVENTS.contains(name),
            EventKind::RestResponse { method, route } => route_of(method, route).is_some(),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        self.receipts.set_options(
            bool_setting(host, SHOW_SENT),
            bool_setting(host, SHOW_AVATAR),
        );
        match event {
            Event::RestResponse {
                method,
                route,
                body,
                ..
            } => match route_of(method, route) {
                Some(Route::History(channel)) => self.history(host, channel, body.as_list()),
                Some(Route::Channels) => {
                    let mut inner = self.receipts.lock();
                    for channel in body.as_list() {
                        inner.learn_channel(channel);
                    }
                }
                None => {}
            },
            Event::Dispatch { name, payload, .. } => {
                if let Some(d) = payload.get("d") {
                    self.dispatch(host, name, d);
                }
            }
            _ => {}
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Cfg, j};

    // Made-up ids: the channel, you, the other person, and messages in order.
    const DM_CHANNEL: u64 = 500;
    const GROUP: u64 = 600;
    const ME: u64 = 10;
    const THEM: u64 = 20;
    const M1: u64 = 1_000;
    const M2: u64 = 2_000;
    const M3: u64 = 3_000;
    const HASH: &str = "0123456789abcdef0123456789abcdef";

    fn plugin() -> (ReadReceipts, Arc<Receipts>) {
        let store = Arc::new(Receipts::default());
        (ReadReceipts::with_store(store.clone()), store)
    }

    fn host() -> Cfg {
        Cfg {
            me: Some(ME),
            ..Cfg::default()
        }
    }

    fn dispatch_with(p: &ReadReceipts, host: &mut Cfg, name: &str, d: &str) {
        let mut payload = j(&format!(r#"{{"op":0,"t":"{name}","d":{d}}}"#));
        assert!(p.wants(&EventKind::Dispatch { name }));
        p.on_event(
            host,
            Event::Dispatch {
                name,
                payload: &mut payload,
                extra: &mut Vec::new(),
            },
        );
    }

    fn dispatch(p: &ReadReceipts, name: &str, d: &str) {
        dispatch_with(p, &mut host(), name, d);
    }

    fn message(id: u64, channel: u64, author: u64, extra: &str) -> String {
        format!(
            r#"{{"id":"{id}","channel_id":"{channel}","channel_type":1,"author":{{"id":"{author}","avatar":"{HASH}"}}{extra}}}"#
        )
    }

    fn sent() -> Option<Receipt> {
        Some(Receipt::default())
    }

    fn seen() -> Option<Receipt> {
        Some(Receipt {
            seen: true,
            faces: vec![(THEM, Some(HASH.into()))],
            ..Receipt::default()
        })
    }

    /// A message of type `kind` in the group, with who it is about.
    fn in_group(id: u64, author: u64, kind: i64, about: &[u64]) -> String {
        let about: Vec<String> = about.iter().map(|u| format!(r#"{{"id":"{u}"}}"#)).collect();
        format!(
            r#"{{"id":"{id}","channel_id":"{GROUP}","channel_type":3,"type":{kind},"author":{{"id":"{author}"}},"mentions":[{}]}}"#,
            about.join(",")
        )
    }

    fn typing_in_group(user: u64) -> String {
        format!(r#"{{"channel_id":"{GROUP}","user_id":"{user}"}}"#)
    }

    /// Your message [`M1`] in the group, then `users` typing.
    fn group_seen_by(users: &[u64]) -> (ReadReceipts, Arc<Receipts>) {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &in_group(M1, ME, 0, &[]));
        for &user in users {
            dispatch(&p, "TYPING_START", &typing_in_group(user));
        }
        (p, store)
    }

    /// Whose avatars the line of [`M1`] shows, and how many more; `None` for "Sent".
    fn faces(store: &Receipts) -> Option<(Vec<u64>, usize)> {
        let r = store.of_message(M1).unwrap();
        r.seen
            .then(|| (r.faces.iter().map(|f| f.0).collect(), r.more))
    }

    #[test]
    fn a_group_shows_everyone_who_did_something() {
        let (p, store) = group_seen_by(&[]);
        assert_eq!(faces(&store), None);
        dispatch(&p, "TYPING_START", &typing_in_group(21));
        assert_eq!(faces(&store), Some((vec![21], 0)));
        dispatch(&p, "MESSAGE_CREATE", &in_group(M2, 22, 0, &[]));
        dispatch(&p, "TYPING_START", &typing_in_group(21));
        assert_eq!(faces(&store), Some((vec![21, 22], 0)));
        for user in 23..=27 {
            dispatch(&p, "TYPING_START", &typing_in_group(user));
        }
        assert_eq!(faces(&store), Some((vec![21, 22, 23], 4)));
    }

    #[test]
    fn who_leaves_the_group_goes_and_seen_stays() {
        let (p, store) = group_seen_by(&[21, 22]);
        store.take_dirty();
        let gone = |user: u64| format!(r#"{{"channel_id":"{GROUP}","user":{{"id":"{user}"}}}}"#);
        dispatch(&p, "CHANNEL_RECIPIENT_REMOVE", &gone(21));
        // Discord's own "left the group" is no activity of theirs.
        dispatch(&p, "MESSAGE_CREATE", &in_group(M2, 21, 2, &[21]));
        assert_eq!(faces(&store), Some((vec![22], 0)));
        assert_eq!(store.take_dirty(), [M1]);
        dispatch(&p, "CHANNEL_RECIPIENT_REMOVE", &gone(22));
        assert_eq!(
            faces(&store),
            Some((vec![], 0)),
            "seen, by nobody still there"
        );
        // Leaving without having done anything says nothing.
        let (p, store) = group_seen_by(&[]);
        dispatch(&p, "MESSAGE_CREATE", &in_group(M2, 21, 2, &[21]));
        assert_eq!(faces(&store), None);
    }

    #[test]
    fn who_joins_later_counts_once_they_do_something() {
        let (p, store) = group_seen_by(&[21]);
        dispatch(&p, "MESSAGE_CREATE", &in_group(M2, 21, 1, &[22]));
        assert_eq!(faces(&store), Some((vec![21], 0)));
        dispatch(&p, "TYPING_START", &typing_in_group(22));
        assert_eq!(faces(&store), Some((vec![21, 22], 0)));
    }

    #[test]
    fn a_groups_new_list_of_people_takes_out_who_is_gone() {
        let (p, store) = group_seen_by(&[21, 22]);
        let list = format!(r#"{{"id":"{GROUP}","type":3,"recipients":[{{"id":"22"}}]}}"#);
        dispatch(&p, "CHANNEL_UPDATE", &list);
        assert_eq!(faces(&store), Some((vec![22], 0)));
        dispatch(
            &p,
            "CHANNEL_UPDATE",
            &format!(r#"{{"id":"{GROUP}","type":3}}"#),
        );
        assert_eq!(faces(&store), Some((vec![22], 0)), "no list, no change");
    }

    #[test]
    fn your_note_about_the_group_is_not_your_last_message() {
        let (p, store) = group_seen_by(&[21]);
        dispatch(&p, "MESSAGE_CREATE", &in_group(M2, ME, 4, &[]));
        assert_eq!(store.of_message(M2), None);
        assert_eq!(faces(&store), Some((vec![21], 0)));
    }

    #[test]
    fn without_avatars_a_group_says_how_many() {
        let (p, store) = plugin();
        let mut h = host().with(SHOW_AVATAR, Val::Bool(false));
        dispatch_with(&p, &mut h, "MESSAGE_CREATE", &in_group(M1, ME, 0, &[]));
        for user in [21, 22] {
            dispatch_with(&p, &mut h, "TYPING_START", &typing_in_group(user));
        }
        let receipt = store.of_message(M1).unwrap();
        assert!(receipt.seen && receipt.faces.is_empty() && receipt.more == 0);
        assert_eq!(receipt.count, Some(2));
    }

    #[test]
    fn a_groups_history_is_read_as_it_happened() {
        let (p, store) = plugin();
        let group = format!(r#"{{"id":"{GROUP}","type":3}}"#);
        dispatch(&p, "CHANNEL_CREATE", &group);
        // Newest first: 21 left after writing, 22 wrote, both after your message.
        let mut history = j(&format!(
            "[{},{},{},{}]",
            in_group(M1 + 3, 21, 2, &[21]),
            in_group(M1 + 2, 22, 0, &[]),
            in_group(M1 + 1, 21, 0, &[]),
            in_group(M1, ME, 0, &[]),
        ));
        group_history(&p, &mut history);
        assert_eq!(faces(&store), Some((vec![22], 0)));
        // Read again, it says nothing new.
        store.take_dirty();
        group_history(&p, &mut history);
        assert_eq!(faces(&store), Some((vec![22], 0)));
        assert!(store.take_dirty().is_empty());
    }

    fn group_history(p: &ReadReceipts, page: &mut Val) {
        p.on_event(
            &mut host(),
            Event::RestResponse {
                method: "GET",
                route: &format!("/channels/{GROUP}/messages"),
                status: 200,
                body: page,
            },
        );
    }

    #[test]
    fn an_old_left_the_group_takes_nobody_out_of_a_newer_line() {
        let (p, store) = group_seen_by(&[21]);
        let old = in_group(M1 - 5, 21, 2, &[21]);
        group_history(&p, &mut j(&format!("[{old}]")));
        assert_eq!(faces(&store), Some((vec![21], 0)));
    }

    #[test]
    fn who_came_back_stays_when_their_leaving_is_read_again() {
        let (p, store) = group_seen_by(&[21]);
        let left = in_group(M2, 21, 2, &[21]);
        dispatch(&p, "MESSAGE_CREATE", &left);
        assert_eq!(faces(&store), Some((vec![], 0)));
        dispatch(&p, "MESSAGE_CREATE", &in_group(M3, 22, 1, &[21]));
        assert_eq!(faces(&store), Some((vec![22], 0)), "added, not active yet");
        // Only typing, which has no message of its own.
        dispatch(&p, "TYPING_START", &typing_in_group(21));
        group_history(&p, &mut j(&format!("[{left}]")));
        assert_eq!(faces(&store), Some((vec![22, 21], 0)));
    }

    #[test]
    fn your_message_shows_sent_until_they_reply() {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, ME, ""));
        assert_eq!(store.of_message(M1), sent());
        dispatch(&p, "MESSAGE_CREATE", &message(M2, DM_CHANNEL, THEM, ""));
        assert_eq!(store.of_message(M1), seen());
    }

    #[test]
    fn only_your_last_message_has_a_receipt() {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, ME, ""));
        dispatch(&p, "MESSAGE_CREATE", &message(M2, DM_CHANNEL, THEM, ""));
        dispatch(&p, "MESSAGE_CREATE", &message(M3, DM_CHANNEL, ME, ""));
        assert_eq!(store.of_message(M1), None);
        // A new message starts over at "Sent".
        assert_eq!(store.of_message(M3), sent());
        // Their message is not yours: no receipt.
        assert_eq!(store.of_message(M2), None);
    }

    #[test]
    fn typing_a_reaction_and_an_edit_count_as_seen() {
        for (name, d) in [
            (
                "TYPING_START",
                format!(r#"{{"channel_id":"{DM_CHANNEL}","user_id":"{THEM}","timestamp":1}}"#),
            ),
            (
                "MESSAGE_REACTION_ADD",
                format!(
                    r#"{{"channel_id":"{DM_CHANNEL}","message_id":"{M1}","user_id":"{THEM}","emoji":{{"name":"x"}}}}"#
                ),
            ),
            (
                "MESSAGE_UPDATE",
                message(
                    M1 - 1,
                    DM_CHANNEL,
                    THEM,
                    r#","edited_timestamp":"2026-01-01T00:00:00+00:00""#,
                ),
            ),
        ] {
            let (p, store) = plugin();
            // Their avatar is known from an earlier message.
            dispatch(&p, "MESSAGE_CREATE", &message(M1 - 2, DM_CHANNEL, THEM, ""));
            dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, ME, ""));
            assert_eq!(store.of_message(M1), sent(), "{name}");
            dispatch(&p, name, &d);
            assert_eq!(store.of_message(M1), seen(), "{name}");
        }
    }

    #[test]
    fn your_own_activity_and_an_unedited_update_do_not() {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, ME, ""));
        dispatch(
            &p,
            "TYPING_START",
            &format!(r#"{{"channel_id":"{DM_CHANNEL}","user_id":"{ME}"}}"#),
        );
        dispatch(
            &p,
            "MESSAGE_UPDATE",
            &message(M1 - 1, DM_CHANNEL, THEM, r#","edited_timestamp":null"#),
        );
        assert_eq!(store.of_message(M1), sent());
    }

    #[test]
    fn servers_are_left_out() {
        let (p, store) = plugin();
        dispatch(
            &p,
            "MESSAGE_CREATE",
            &format!(
                r#"{{"id":"{M2}","channel_id":"700","guild_id":"800","channel_type":0,"author":{{"id":"{ME}"}}}}"#
            ),
        );
        assert_eq!(store.of_message(M2), None);
    }

    #[test]
    fn a_group_is_known_from_ready_and_after_it() {
        for (name, key) in [
            ("READY", "private_channels"),
            ("READY_SUPPLEMENTAL", "lazy_private_channels"),
        ] {
            let (p, store) = plugin();
            let mut h = host().with(SHOW_AVATAR, Val::Bool(false));
            let list = format!(r#"{{"{key}":[{{"id":"{GROUP}","type":3}}]}}"#);
            dispatch_with(&p, &mut h, name, &list);
            let mine =
                format!(r#"{{"id":"{M1}","channel_id":"{GROUP}","author":{{"id":"{ME}"}}}}"#);
            dispatch_with(&p, &mut h, "MESSAGE_CREATE", &mine);
            dispatch_with(&p, &mut h, "TYPING_START", &typing_in_group(21));
            assert_eq!(store.of_message(M1).unwrap().count, Some(1), "{name}");
        }
    }

    #[test]
    fn deleting_your_last_message_drops_its_receipt() {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, ME, ""));
        dispatch(
            &p,
            "MESSAGE_DELETE",
            &format!(r#"{{"id":"{M1}","channel_id":"{DM_CHANNEL}"}}"#),
        );
        assert_eq!(store.of_message(M1), None);
    }

    #[test]
    fn the_settings_hide_sent_and_the_avatar() {
        let (p, store) = plugin();
        let mut h = host()
            .with(SHOW_SENT, Val::Bool(false))
            .with(SHOW_AVATAR, Val::Bool(false));
        dispatch_with(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            &message(M1, DM_CHANNEL, ME, ""),
        );
        assert_eq!(store.of_message(M1), None);
        dispatch_with(
            &p,
            &mut h,
            "MESSAGE_CREATE",
            &message(M2, DM_CHANNEL, THEM, ""),
        );
        assert_eq!(
            store.of_message(M1),
            Some(Receipt {
                seen: true,
                ..Receipt::default()
            })
        );
    }

    #[test]
    fn history_of_a_known_dm_is_read_newest_first() {
        let (p, store) = plugin();
        let mut h = host();
        // The DM list says the channel is a DM, with the other person's avatar.
        let mut channels = j(&format!(
            r#"[{{"id":"{DM_CHANNEL}","type":1,"recipients":[{{"id":"{THEM}","avatar":"{HASH}"}}]}}]"#
        ));
        let mut history = j(&format!(
            "[{},{},{}]",
            message(M3, DM_CHANNEL, THEM, ""),
            message(M2, DM_CHANNEL, ME, ""),
            message(M1, DM_CHANNEL, THEM, ""),
        ));
        for (route, body) in [
            ("/users/@me/channels", &mut channels),
            (&*format!("/channels/{DM_CHANNEL}/messages"), &mut history),
        ] {
            assert!(p.wants(&EventKind::RestResponse {
                method: "GET",
                route
            }));
            p.on_event(
                &mut h,
                Event::RestResponse {
                    method: "GET",
                    route,
                    status: 200,
                    body,
                },
            );
        }
        assert_eq!(store.of_message(M2), seen());
    }

    #[test]
    fn history_of_an_unknown_channel_is_not_read() {
        let (p, store) = plugin();
        let route = "/channels/900/messages";
        let mut history = j(&format!("[{}]", message(M1, 900, ME, "")));
        p.on_event(
            &mut host(),
            Event::RestResponse {
                method: "GET",
                route,
                status: 200,
                body: &mut history,
            },
        );
        assert_eq!(store.of_message(M1), None);
    }

    #[test]
    fn an_older_message_of_theirs_does_not_count() {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &message(M2, DM_CHANNEL, ME, ""));
        dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, THEM, ""));
        assert_eq!(store.of_message(M2), sent());
    }

    #[test]
    fn a_changed_receipt_has_its_row_drawn_again_once() {
        let (p, store) = plugin();
        dispatch(&p, "MESSAGE_CREATE", &message(M1, DM_CHANNEL, ME, ""));
        assert_eq!(store.take_dirty(), [M1]);
        let typing = format!(r#"{{"channel_id":"{DM_CHANNEL}","user_id":"{THEM}"}}"#);
        dispatch(&p, "TYPING_START", &typing);
        assert_eq!(store.take_dirty(), [M1]);
        // Seen already: nothing changes.
        dispatch(&p, "TYPING_START", &typing);
        assert!(store.take_dirty().is_empty());
        // A newer message of yours takes the line over from the old one.
        dispatch(&p, "MESSAGE_CREATE", &message(M2, DM_CHANNEL, ME, ""));
        assert_eq!(store.take_dirty(), [M1, M2]);
    }
}
