# Phase 2 plugins: the plugins written from scratch

The plugin work of Phase 2 that has no existing code to port: on-screen parts of plugins whose data part is done, plugins not started, the rest of 2.4.16 and 2.4.24, and the plugins of Phase 3's stage 3.2 (moved here, ruling 2026-12-07). Plugins ported from existing code stay in Phase 2 as **2.4.27**. Started 07.12.2026 at Nanda's request.

> The plan is closed and kept as history; its rulings are in [`ai/ledger.md`](ai/ledger.md).

## Status

**Closed 25.12.2026** (owner), release 1.5.11. **108 tasks: 100 done, 1 moved to Phase 4 (P.86), 1 not needed, 6 removed.**

Nothing is open. New plugin work goes to [Phase 4](../phase-4/README.md), plugins on Android to [Phase 5](../phase-5/README.md).

Released, tested on stand-ins and found in the client's code, but nobody of the team has written down seeing them work in a running Discord: P.34, P.37, P.38, P.39, P.45, P.58, P.62, P.69, P.71, P.72, P.73, P.78, P.95, P.97 (new channel list), P.100, P.101, P.103, P.105, P.106. A bug there is reported as any other.

**Reading the table:** ✅ done (with the release it came in, where known), 🛠 work left, ⏸ put off, ⛔ removed by the owner. "Not in it" is what the plugin does not do.

## Who does what

| Developer | Area | Done | Open |
|:--|:--|:--|:--|
| Nanda | loader, sounds, themes, everything not assigned | P.1, P.13, P.27, P.29, P.33, P.46, P.71, P.72, P.74, P.76, P.81, P.84, P.85, P.87, P.88, P.94, P.99, P.100, P.103, P.98, P.104, P.105, P.108 | — |
| ken | profile, Friends, the Linux locators (Phase 2's 2.4.34) | P.2, P.3, P.4, P.32, P.61, P.63, P.70, P.73, P.79 | — |
| meeeooooowwwwwww | message rows, chat input, server rail, DM list | P.6, P.7, P.8, P.9, P.10, P.11, P.14, P.26, P.35, P.36, P.40, P.42, P.45, P.62, P.64, P.69, P.90, P.91, P.101, P.102, P.106 | — |
| jinjer | media, pictures, stickers, role colours in voice; I run the Windows checks | P.16, P.28, P.34, P.44, P.47, P.48, P.49, P.50, P.51, P.52, P.53, P.55, P.56, P.78, P.83, P.96, P.97 | — |
| ctyzc | macOS, plugin windows, settings pages | P.18, P.19, P.22, P.23, P.30, P.31, P.41, P.43, P.60, P.65, P.66, P.68, P.75, P.77, P.89, P.92, P.93, P.95 | — |
| buslan | voice, channel list | P.12, P.25, P.80, P.82 | — |
| ibryew | chat input, message rows | P.37, P.38, P.39, P.107 | — |
| matvee | roles, status marks | P.57, P.58, P.59, P.67 | — |

The toolbar button of P.96 on Windows is by KAVALDi, an outside contributor (#1215); P.20 is by ElPistoleroDev, another one.

Every developer does the RE for his own tasks in his own Ghidra (rulings 2026-11-29, 2026-11-30, 2026-12-03, 2026-12-05; ctyzc since 2026-12-07), with write access to `phoecord-recon`.

## Nobody waits on anybody (ruling 2026-12-07)

Every task here is independent: no task waits on another task, on another developer or on Nanda.
- **RE:** each developer does his own, in his own Ghidra; nobody waits for someone else's addresses.
- **Plugin API:** an additive change a task needs (`crates/phoecord-core/src/plugin.rs`: a new event, menu kind or `Host` method that leaves v1 plugins as they are) is written by the task's owner in his own PR and listed at its top; Nanda reviews it when he merges, it is not asked for in advance. A breaking change still goes to Nanda first.
- **Hooks shared by two tasks** (the message row, the rail, the profile): each PR adds its own part on top of what is in `main`; whoever lands second rebases. Nobody waits for the other to land.
- **Live checks** come after the merge: a PR needs tests on stand-ins and its locators found on the newest Phoenix Stable (2.0.101989 on 2026-12-22), not a live run. 2.5.1, where they were collected, is closed (2026-12-13); tasks nobody has seen live yet are listed under Status.
- **Unclear scope:** the owner of the task decides it and writes it in the PR; Nanda can change it at review.

## Tasks

| Task | Plugin | Status | Owner | Not in it |
|:--|:--|:--|:--|:--|
| **P.1** | PermissionsViewer / ViewIcons | ✅ done | Nanda | the click on a group DM's icon |
| **P.2** | MutualGroupDMs | ✅ done, 0.9.8 | ken | — |
| **P.3** | ShowHiddenThings | ✅ done | ken | the icon in the message header, the invite dialog's banner, the discovery filters |
| **P.4** | ImplicitRelationships | ✅ done | ken | the tab inside the Friends page, avatars |
| **P.5** | BetterFolders | ⛔ removed | meeeooooowwwwwww | — |
| **P.6** | MessageLinkEmbeds | ✅ done | meeeooooowwwwwww | — |
| **P.7** | WhoReacted | ✅ done | meeeooooowwwwwww | — |
| **P.8** | AntiRickroll | ✅ done | meeeooooowwwwwww | a click on the link itself (the check is a window) |
| **P.9** | ShikiCodeblocks | ✅ done | meeeooooowwwwwww | — |
| **P.10** | UserMessagesPronouns | ✅ done | meeeooooowwwwwww | — |
| **P.11** | FavoriteEmojiFirst | ✅ done | meeeooooowwwwwww | — |
| **P.12** | GifProviderSwitcher | ✅ done, 1.0.9 | buslan | — |
| **P.13** | AnonymiseFileNames | ✅ done | Nanda | the per-file switch |
| **P.14** | VoiceMessages | ✅ done | meeeooooowwwwwww | a button in the chat input |
| **P.15** | BlurNSFW | ⛔ removed | jinjer | — |
| **P.16** | VoiceDownload | ✅ done | jinjer | — |
| **P.17** | ServerInfo | ⛔ removed | ctyzc | — |
| **P.18** | FollowUser | ✅ done | ctyzc | the icon in the channel header |
| **P.19** | PauseInvitesForever | ✅ done | ctyzc | the link in Discord's own invites dialog |
| **P.20** | BetterRoleContext | ✅ done, 1.5.6 | ElPistoleroDev | macOS; on Linux "Edit Role" in a profile's role menu |
| **P.21** | CustomRPC | ⛔ archived | ctyzc | — |
| **P.22** | Experiments | ✅ done | ctyzc | Discord's developer menu in the toolbar |
| **P.23** | BetterSessions | ✅ done | ctyzc | the badge and rename inside Discord's own devices page |
| **P.24** | VcNarrator | ⛔ removed | buslan | — |
| **P.25** | CallTimer | ✅ done, 0.9.6 | buslan | — |
| **P.80** | TypingIndicator | ✅ done, 0.9.6 | buslan | — |
| **P.81** | MemberCount | ✅ done, 1.0.3 | Nanda | the member list's counters |
| **P.82** | UserVoiceShow | ✅ done, 0.9.6 | buslan | on Linux, everything but the DM list's icon |
| **P.83** | PictureInPicture | ✅ done, 1.4.1 | jinjer | handing over pause and seek |
| **P.84** | PinDMs | ✅ done | Nanda | — |
| **P.85** | RadialStatus | ✅ done | Nanda | the streaming colour |
| **P.86** | ChannelTabs | ➡️ moved to [Phase 4](../phase-4/README.md), 4.5.1 | ibryew | — |
| **P.87** | CtrlEnterSend | ✅ done | Nanda | — |
| **P.88** | ComposerSelect | ✅ done | Nanda | — |
| **P.89** | macOS UI | ✅ done | ctyzc | — |
| **P.90** | ReviewDB | ✅ done | meeeooooowwwwwww | — |
| **P.91** | CopyUserURLs | ✅ done | meeeooooowwwwwww | — |
| **P.92** | macOS Phoenix discovery | ✅ done | ctyzc | — |
| **P.93** | macOS proxy-only launch | ✅ done | ctyzc | — |
| **P.94** | InstantScreenshare | ✅ done, 1.5.5 | Nanda | Linux, macOS |
| **P.95** | FakeNitro, themes and app icons | ✅ done, 1.3.5 | ctyzc | — |
| **P.96** | Translate, toolbar button | ✅ done, 1.5.8 | jinjer | macOS |
| **P.97** | RoleColorEverywhere (`voiceUsers`) | ✅ done, 1.5.1 | jinjer | — |
| **P.98** | FakeDeafen, voice list mark and menu | ✅ done, 1.5.7 | Nanda | Linux: new channel list built, not seen live |
| **P.99** | ShowVoiceInMutedServers | ✅ not needed | Nanda | nothing to build: Discord 2.0.101989 and later do it themselves |
| **P.100** | Windows notifications (#1096) | ✅ done, 1.4.4 | Nanda | — |
| **P.101** | MessageLogger: remove deleted messages | ✅ done, 1.3.9 | meeeooooowwwwwww | — |
| **P.102** | RoleColorEverywhere (`chatMentions`) | ✅ done, 1.3.9 | meeeooooowwwwwww | the message box; Linux |
| **P.103** | NotificationVolume | ✅ done, 1.4.4 | Nanda | — |
| **P.104** | WebScreenShare | ✅ done, 1.5.8 | Nanda | Linux, macOS; a choice per stream |
| **P.105** | GameActivityToggle | ✅ done, 1.4.1 | Nanda | — |
| **P.106** | TimezoneDB | ✅ done, 1.4.3 | meeeooooowwwwwww | the line in the profile popout |
| **P.107** | ReadReceipts | ✅ done | ibryew | servers ([#1184](https://github.com/Nanda070/phoecord/issues/1184)) |
| **P.108** | QuickSwitcherFilter | ✅ done, 1.5.3 | Nanda | macOS |
| **P.26** | AddAttachments | ✅ done | meeeooooowwwwwww | — |
| **P.27** | BetterGifPicker | ✅ done | Nanda | — |
| **P.28** | BetterUploadButton | ✅ done, 1.3.7 | jinjer | Linux |
| **P.29** | CharacterCounter | ✅ done, 1.0.0 | Nanda | sometimes one key behind |
| **P.30** | CopyEmojiMarkdown | ✅ done | ctyzc | — |
| **P.31** | CopyFileContents | ✅ done | ctyzc | — |
| **P.32** | DontRoundMyTimestamps | ✅ done, 0.10.0 | ken | — |
| **P.33** | GifPaste | ✅ done, 0.10.0 | Nanda | — |
| **P.34** | GreetStickerPicker | ✅ done, 1.2.0 | jinjer | Vencord's right-click menu on the welcome button |
| **P.35** | IrcColors | ✅ done | meeeooooowwwwwww | `memberListColors` |
| **P.36** | MentionAvatars | ✅ done | meeeooooowwwwwww | chat input, reactions and pickers |
| **P.37** | NoMaskedUrlPaste | ✅ done, 1.4.2 | ibryew | — |
| **P.38** | NoMiddleClickPaste | ✅ done, 1.4.3 | ibryew | — |
| **P.39** | NoServerEmojis | ✅ done, 1.4.3 | ibryew | `currentServer`; Linux |
| **P.40** | NoTypingAnimation | ✅ done | meeeooooowwwwwww | — |
| **P.41** | PreviewMessage | ✅ done | ctyzc | — |
| **P.42** | QuickMention | ✅ done | meeeooooowwwwwww | a button in the hover bar |
| **P.43** | RevealAllSpoilers | ✅ done | ctyzc | — |
| **P.44** | StickerPaste | ✅ done, 1.4.4 | jinjer | — |
| **P.45** | SuperReactionTweaks | ✅ done, 1.3.9 | meeeooooowwwwwww | the animation limit; Linux |
| **P.46** | AlwaysAnimate | ✅ done, 1.0.2 | Nanda | status emojis, gradient roles, nameplates, profile effects |
| **P.47** | BetterGifAltText | ✅ done | jinjer | — |
| **P.48** | BetterYouTubeEmbeds | ✅ done | jinjer | — |
| **P.49** | DirectFileDownload | ✅ done | jinjer | — |
| **P.50** | FixSpotifyEmbeds | ✅ done | jinjer | — |
| **P.51** | HideMedia | ✅ done | jinjer | — |
| **P.52** | ImageFilename | ✅ done, 1.0.3 | jinjer | the tooltip on hover |
| **P.53** | ImageLink | ✅ done, 0.10.0 | jinjer | — |
| **P.54** | OpenInApp | ⛔ removed | jinjer | — |
| **P.55** | ReplaceGoogleSearch | ✅ done | jinjer | — |
| **P.56** | UnlockedAvatarZoom | ✅ done | jinjer | — |
| **P.57** | RoleColorEverywhere | ✅ done | matvee | reactors and poll voters |
| **P.58** | BetterRoleDot | ✅ done | matvee | — |
| **P.59** | ColorSighted | ✅ done | matvee | the mobile mark |
| **P.60** | JumpToTop | ✅ done | ctyzc | — |
| **P.61** | KeepCurrentChannel | ✅ done | ken | — |
| **P.62** | MutedServersActivityBadge | ✅ done, 1.4.3 | meeeooooowwwwwww | — |
| **P.63** | NoOnboardingDelay | ✅ done, 0.10.0 | ken | — |
| **P.64** | NoSystemBadge | ✅ done | meeeooooowwwwwww | — |
| **P.65** | OnePingPerDM | ✅ done | ctyzc | — |
| **P.67** | PlainFolderIcon | ✅ done | matvee | — |
| **P.66** | PermissionFreeWill | ✅ done | ctyzc | the bypass inside Discord's own editor |
| **P.68** | SortFriendRequests | ✅ done | ctyzc | — |
| **P.69** | AccountPanelServerProfile | ✅ done, 1.4.3 | meeeooooowwwwwww | Vencord's menu with two "View … Profile" entries |
| **P.70** | BetterActivities | ✅ done, 0.10.0 | ken | `removeGameActivityStatus`, tooltips, the carousel |
| **P.71** | SecretRingToneEnabler | ✅ done, 1.4.4 | Nanda | — |
| **P.72** | SoundboardToVoice | ✅ done, 1.4.4 | Nanda | sounds Discord shows as locked |
| **P.73** | StreamerModeOnStream | ✅ done, 0.10.0 | ken | — |
| **P.74** | VoiceChatDoubleClick | ✅ done | Nanda | — |
| **P.75** | BetterSearch | ✅ done | ctyzc | — |
| **P.76** | BetterSettings | ✅ done, 1.4.4 | Nanda | `organizeMenu` on Linux and macOS |
| **P.77** | FullSearchContext | ✅ done | ctyzc | Discord's own menu on a result |
| **P.78** | LoadingQuotes | ✅ done, 1.5.0 | jinjer | — |
| **P.79** | oneko | ✅ done, 0.10.0 | ken | — |
