# Phase 4. Users' wishes: plan for people

What users of Discord mods like most and PhoeCord did not have, as I picked them on 25.12.2026. New tasks are made here; those for Android in [Phase 5](../phase-5/README.md).

> The rulings are in [`ai/ledger.md`](ai/ledger.md). How to work, and the reverse-engineering rules: [`../phase-3/AGENTS.md`](../phase-3/AGENTS.md).

## Status

**I closed it on 25.12.2026** with release 1.6.0; the badges (4.5.3) came in 1.6.1. **34 tasks: 32 closed, 1 not needed (4.2.6), 1 open: 4.5.8 (meeeooooowwwwwww).** Owner of every task of stages 4.1 to 4.4: Nanda.

## Decisions

- Stages 4.1 to 4.4 ship together in one release, 1.6.0, once every task of theirs is closed. Stage 4.5 comes after it. There are no launch posts outside our own channels (owner, 25.12.2026).
- New plugins, settings and effects are off by default, but for GlobalBadges (4.5.3). Safe mode is on, because it protects, and is easy to switch off.
- VoiceTimeMachine records one mixed track without the user's own microphone, writes nothing to disk until the user saves, and always shows that it records.
- Previews of received links tell the user that the mirror sees their IP address and the links.
- "Always super reactions" is a setting of SuperReactionTweaks, not a plugin of its own.

## Tasks

**This table is the only place task status is tracked.** Code merged = task closed: a live check never keeps a row open.

### Stage 4.1. Safety and fixes

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **4.1.1** | Safe mode: after two bad starts in a row PhoeCord starts with every plugin off and says so; easy to switch off | Nanda | ✅ closed (2026-12-25) |
| **4.1.2** | PlatformIndicators keeps the device icons when a presence has no devices in it; PinDMs learns the DMs of `READY_SUPPLEMENTAL`; the same two mistakes looked for in the other plugins | Nanda | ✅ closed (2026-12-25) |
| **4.1.3** | GitHub flags a pull request that makes PhoeCord clearly slower or heavier | Nanda | ✅ closed (2026-12-25) |
| **4.1.4** | The three locators Linux Canary 2.0.102216 lost (#1323): the open server and the picture scaler | Nanda | ✅ closed (2026-12-25) |

### Stage 4.2. Chat

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **4.2.1** | A voice message button in the chat bar, with listening before sending | Nanda | ✅ closed (2026-12-25) |
| **4.2.2** | SuperReactionTweaks: a setting that makes every reaction a super reaction | Nanda | ✅ closed (2026-12-25) |
| **4.2.3** | SplitLargeMessages: a text over the limit goes out as several messages | Nanda | ✅ closed (2026-12-25) |
| **4.2.4** | FormattingBar: bold, code, spoiler, quote and so on for the selected text | Nanda | ✅ closed (2026-12-25) |
| **4.2.5** | FixEmbeds: previews for links other people send, off by default, with a plain note on what the mirror sees | Nanda | ✅ closed (2026-12-25) |
| **4.2.6** | MiddleClickAutoscroll: scrolling with the middle mouse button | Nanda | ✅ closed 2026-12-25, not needed: Discord Phoenix does it itself (I saw it live) |
| **4.2.7** | WriteUppercase: sentences you send begin with a capital letter | Nanda | ✅ closed (2026-12-25) |
| **4.2.8** | StaffTags: Owner, Admin, Manager or Moderator beside the names of server staff | Nanda | ✅ closed (2026-12-25) |
| **4.2.9** | BetterFriendList: sorting, counts and search on the Friends page, as far as Discord lacks them | Nanda | ✅ closed (2026-12-25) |
| **4.2.10** | The server icons Discord leaves empty in the sticker picker (its own bug on Stable 2.0.102170): StickerServerIcons | Nanda | ✅ closed (2026-12-25) |

### Stage 4.3. Voice

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **4.3.1** | VoiceTimeMachine: saves the last minutes of a voice chat to a file; one mixed track, without your own microphone, a recording mark that cannot be switched off (Windows) | Nanda | ✅ closed (2026-12-25) |
| **4.3.2** | Exact volume: a person's volume typed as a number | Nanda | ✅ closed (2026-12-25) |
| **4.3.3** | WaitForSlot: a notice when a full voice channel has room; joining stays the user's click | Nanda | ✅ closed (2026-12-25) |
| **4.3.4** | MediaPlaybackSpeed: speed and loop for videos, audio files and voice messages | Nanda | ✅ closed (2026-12-25) |

### Stage 4.4. Look

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **4.4.1** | Themes installed from a link, Quick CSS on top of any theme, icon packs | Nanda | ✅ closed (2026-12-25) |
| **4.4.2** | Animated backgrounds | Nanda | ✅ closed (2026-12-25) |
| **4.4.3** | HorizontalServerList: the server list as a row | Nanda | ✅ closed (2026-12-25) |
| **4.4.4** | CollapsibleUI: panels of the window hidden and shown by a button or a key | Nanda | ✅ closed (2026-12-25) |
| **4.4.5** | Three popular themes built in: Dark Matter, Discord+ and NotAnotherAnimeTheme | Nanda | ✅ closed (2026-12-25) |

### Stage 4.5. After 1.6.0

These do not hold 1.6.0 back.

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **4.5.1** | ChannelTabs: tabs of channels above the chat, each keeping its scroll and draft, and a bar of bookmarks (was P.86) | ibryew | ✅ closed (2026-12-26) |
| **4.5.2** | BetterGifAltText: a GIF whose name says nothing (`image0.gif`, digits only) shows its file name instead of "image" (UnLedMann's report) | jinjer | ✅ closed (2026-12-25) |
| **4.5.3** | PhoeCord badges: PhoeCord users see each other's badge on the profile; GlobalBadges is on by default, badges of other mods are a setting | Nanda | ✅ closed (2026-12-25) |
| **4.5.4** | BetterFolders comes back, now with an open folder in its own column beside the server list (a user's wish, #1447) | buslan | ✅ closed (2026-12-27) |
| **4.5.5** | ShowHiddenChannels comes back in part: channels you cannot open as "No Access" rows, and a card with what Discord still tells about them. Discord sends no names of them any more | Nanda | ✅ closed (2026-12-26) |
| **4.5.6** | NoServerEmojis: `shownEmojis = currentServer` keeps the emoji of the server the channel is in; none in a DM. Windows | ibryew | ✅ closed (2026-12-26) |
| **4.5.7** | ReadReceipts in group DMs; not in servers | ibryew | ✅ closed (2026-12-27) |
| **4.5.8** | PlatformSpoofer: others see you on another device than the one you are on (a user's wish, #1506). Off by default, with a warning. | meeeooooowwwwwww | open |
| **4.5.9** | Custom plugin sources (a user's wish, #1541) | Nanda | ✅ closed (2026-12-27) |
| **4.5.10** | The community catalog as a page of its own, inside Discord and in the window | Nanda | ✅ closed (2026-12-27) |
| **4.5.11** | PinDMs: an open category's header on a line of its own, as in Vencord (#1526). Windows | ibryew | ✅ closed (2026-12-28) |
| **4.5.12** | PinDMs: group chats in the categories, from their own menu (#1584). Windows and Linux | ibryew | ✅ closed (2026-12-28) |
