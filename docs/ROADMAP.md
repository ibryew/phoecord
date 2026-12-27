# PhoeCord roadmap

The plan from rebuilding the v0 codebase to a v1.0 release on Project Phoenix. How it all fits together: [`ARCHITECTURE.md`](ARCHITECTURE.md). This page is the overview; task status is tracked only in the plans' tables: [`docs/phase-4/`](phase-4/README.md), where new tasks are made, [`docs/phase-5/`](phase-5/README.md) (Android), [`docs/phase-3/`](phase-3/README.md), and the closed [`docs/phase-1/`](phase-1/README.md), [`docs/phase-2/`](phase-2/README.md) and [`docs/phase-2-plugins/`](phase-2-plugins/README.md).

| Phase | When | Goal | Versions |
|:---|:---|:---|:---|
| **0. Foundation** | November 2026 | Workspace, docs, CI | ✅ |
| **1. Before the Phoenix Canary public beta** | until Canary ships | Network layer works on today's Discord, dynamic plugins, installer and loader prototypes, localization | `0.2` – `0.6` |
| **2. Phoenix Canary release** | 25.11.2026 – 12.12.2026 ✅ v1.0 released | Reverse engineering, signatures, UI hooks and themes, v1.0; its plugins written from scratch came in `1.x` ([`docs/phase-2-plugins/`](phase-2-plugins/README.md)); both plans closed 25.12.2026 | `0.7` – `1.0`, plugins in `1.x` |
| **3. After v1.0** | from 04.12.2026; 3.1.2, 3.1.3 and Linux (3.4.1–3.4.5) shipped in `1.0.0` | PDSTheme in the setup; the site's redesign (3.3); Discord Phoenix on Linux (3.4, proxy-only in 1.0.0); the `1.x` plugins (3.2) and macOS (P.89, P.92, P.93, closed) are in `docs/phase-2-plugins/`. Open: the new Canary on macOS (3.5.1) | `1.0` (themes tab, saving as a PhoeCord theme, Linux), then `1.x` |
| **4. Users' wishes** | 25.12.2026 ✅ | Safe mode, new chat and voice tools, themes by link, Quick CSS, icon packs, animated backgrounds; PhoeCord's badges | `1.6.0`, `1.6.1` |
| **5. Android** | from 25.12.2026 | PhoeCord inside Discord Phoenix on Android | a beta in `1.6.2` |

Phase 2 started 25.11.2026: Phoenix Canary is available on the owner's account. **v1.0 was released as `1.0.0` on 12.12.2026** (tag `v1.0.0`). What each release brought is on [GitHub](https://github.com/Nanda070/phoecord/releases) and, in detail, in [`docs/CHANGELOG.md`](CHANGELOG.md).

**Where things stand (27.12.2026, release 1.6.6):**

| Plan | Tasks | Open |
|:---|:---|:---|
| [Phase 1](phase-1/README.md) | 75, closed 26.11.2026 | none |
| [Phase 2](phase-2/README.md) | 79, closed 25.12.2026 | none |
| [Phase 2 plugins](phase-2-plugins/README.md) | 108, closed 25.12.2026: 100 done, 6 removed or archived, 1 not needed, 1 moved to Phase 4 (P.86) | none |
| [Phase 3](phase-3/README.md) | 22 | 3.5.1 (the new Canary on macOS, ctyzc); 3.4.6 deferred |
| [Phase 4](phase-4/README.md) | 31: 29 done, 1 not needed | 1: 4.5.8 (meeeooooowwwwwww) |
| [Phase 5](phase-5/README.md) | 18: 15 closed | 3: 5.1.4, 5.1.5, 5.4.2 (ken, matvee, Nanda) |

---

## Closed phases

- **Phase 0, foundation** (November 2026): the workspace, Plugin API v1, the docs and CI.
- **Phase 1** (closed 26.11.2026): the proxy, the network plugins, WASM plugins, the installer, English and Russian. What was done: [`phase-1/README.md`](phase-1/README.md).
- **Phase 2** (v1.0 released 12.12.2026, closed 25.12.2026): Discord Phoenix on Windows, Linux and macOS, the hooks, themes and signed updates. What was done: [`phase-2/README.md`](phase-2/README.md) and, for the plugins written from scratch, [`phase-2-plugins/README.md`](phase-2-plugins/README.md).

---

## Phase 3. After v1.0

Planned for after the v1.0 release (owner's ruling, 2026-12-04) and closed but for the deferred 3.4.6 and 3.5.1, the new Canary on macOS (ctyzc); the themes tab (3.1.2) and saving as a PhoeCord theme (3.1.3) shipped with v1.0 (owner's ruling, 2026-12-04), 3.1.4 was done before it; Linux (stage 3.4, ruling 2026-12-11) shipped in 1.0.0 as well. Task-level detail: [`docs/phase-3/`](phase-3/README.md).

### 3.1 PDSTheme in the setup ✅

Owners (owner's ruling, 2026-12-04): **ken**, the UI and the RE (the egui editors and live preview, and his own RE in his own Ghidra for whatever Phoenix needs to draw a theme) and saving as a PhoeCord theme with the mapping onto the 2.3.1 tokens (3.1.3); **Nanda**, everything else (the CSS generator, presets, randomizer and `.pds.json` projects in Rust, the credits and licence notices, the UI sounds' licence).

**PDSTheme in the setup** (my words relayed by ken, 2026-11-28: "После релиза: интеграция полного функционала этой программы: https://github.com/PrikolProvider/PDSTheme в наш setup, с указанием в credits в программе и на сайте" (translated: "after the release: integrate the full functionality of this program into our setup, credited in the program and on the site")): [PDSTheme](https://github.com/PrikolProvider/PDSTheme) (MIT, PrikolProvider) is a visual theme studio for Vencord / Vesktop: six editors (general, typography, colours, background, shapes, effects), a live Discord preview, 8 presets, a palette randomizer, `.pds.json` projects, a background image embedded in the CSS, custom CSS on top, CSS export. It is Python + PySide6 / QML; the setup is Rust + egui, so "integrate" means a port into a themes tab of `phoecord-installer-gui` (the CSS generator `pds/cssgen.py`, ~1,500 lines, the presets and the randomizer to Rust; the editors and preview to egui), not bundling Python and Qt. The result is saved as a PhoeCord theme: on Electron clients the CSS works as is (the `phoecord theme` path); on Phoenix there is no CSS, so the theme's values map onto the 2.3.1 token palette, and what has no token there is Electron only, but for the background picture and colours outside the palette, which 3.1.4 draws (blur cannot be drawn). Credits: PDSTheme with its MIT notice in `NOTICE` and `LICENSES/`, a line in the setup's Credits section (today the repository link alone, per the owner's PR #66 review) and a `THANKS` entry on the site's credits page (`site/src/lib/credits.ts`, en + ru). The UI sounds are under PDSTheme's MIT licence and ship with the tab (ruling 2026-12-04); its JetBrains Mono Nerd Font is OFL-1.1, the setup already has its own font.

---

## Phase 4. Users' wishes

Closed 25.12.2026 with 1.6.0; BetterFolders (4.5.4, buslan) came back on 27.12. I picked them the same day: safe mode, new chat and voice tools, themes by link, Quick CSS, icon packs, animated backgrounds. Tasks: [`phase-4/README.md`](phase-4/README.md).

---

## Phase 5. PhoeCord on Android

I opened it on 25.12.2026 as a trial: does our code run inside Discord Phoenix on Android, and is a PhoeCord Mobile worth it. The answer came on 26.12.2026: yes. It goes out in 1.6.2 as a beta, with 42 plugins, PhoeCord's page in Discord's settings, and an installation from a PC or on the phone itself at [phoecord.dev/android](https://phoecord.dev/android). It needs Discord Phoenix, and so Nitro for now; Phoenix without Nitro is 5.1.5 (ken). All of it was seen in an emulator, not on a real phone with Phoenix yet. Tasks: [`phase-5/README.md`](phase-5/README.md).

---

## Later (after 1.0)

- **Every check, by everyone together** (task 2.5.1, owner's ruling, 2026-11-29; closed 2026-12-13, what was not checked stays unchecked): every plugin on Phoenix and today's clients, `phoecord check` on new Phoenix builds, and real Windows, macOS and Linux machines, Desktop Phoenix on Linux and macOS included (2.1.3, 2.1.4; owner's ruling, 2026-11-27), the installers and the 0.5.1 macOS fixes.

- **Built-in DPI bypass for Discord** (in the app since as an experimental feature, off by default: [`BYPASS.md`](BYPASS.md); what follows is the plan as it was; owner's ruling, 2026-11-27): Discord reachable from Russian networks without a separate tool, switched on in the installer, touching Discord's traffic only (its domains, IPs and voice UDP ports; other programs untouched). Based on Flowseal's [zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) (MIT; `winws.exe` and WinDivert from bol-van's zapret), Windows first. The driver needs administrator rights: one UAC prompt and a service when it is turned on. The strategy is picked automatically (Flowseal ships many because providers differ). Updates, proposed and not ruled: binaries and strategies pinned in PhoeCord and shipped through its own signed updates, a daily workflow opening a PR when Flowseal releases (its archives are unsigned and hold a kernel driver), only the Discord domain/IP lists fetched from Flowseal directly and checked. Advertising bypass tools is banned in Russia; using one is not, for individuals, today.

- Plugins for the third-party catalogue: the catalogue itself works (reviewed entries, rights shown before the install, SHA-256 checked, [`catalog/README.md`](../catalog/README.md)) and is empty today.
- UI plugins through WASM: declarative elements the loader turns into GPUI.
- The UI layer on Linux is in 1.0.0 (Phase 3, stage 3.4, ruling 2026-12-11), proxy-only; left for Linux: the in-process transport (3.4.6, deferred), CharacterCounter's reader (Windows only); streamer mode's automatic switch and the owner crown are not planned (ruling 2026-12-12). The UI layer on macOS (Apple Silicon): P.89 of [`docs/phase-2-plugins/`](phase-2-plugins/README.md), closed 2026-12-16 with themes, settings pages and context-menu entries; plugins whose locators exist for x86-64 only stay off there until ported.
- **CSS themes on Phoenix (since 1.2.0; Midnight's layout fixed in 1.3.0; Catppuccin, ClearVision and system24 built in since 1.3.9, Cyberpunk since 1.4.1, Modern Glass since 1.4.4, Dark Matter, Discord+ and NotAnotherAnimeTheme since 1.6.0):** Midnight's palette is a built-in theme, a theme's `[elements]` CSS rules style Discord's own panels ([`docs/element-rules.md`](element-rules.md), Windows x64 Stable first), `phoecord theme elements on|off|dump|reset|tree` records the element IDs to write them against, and PhoeCord's own overlay containers have IDs. Midnight's selector rules and layout (its islands) are done and checked live on Windows Stable; still to do: the other OSes' locators for the element rules where they miss.
- More languages after English, Russian, Polish (1.0.8), Spanish (1.4.1), Turkish (1.5.6) and Indonesian.
- The remaining 🎨 plugins of `docs/PLUGINS.md` until full Vencord parity: they were Phase 3, stage 3.2 (tasks 3.2.1–3.2.6, added 2026-12-04), and are now P.26–P.79 and later of [`docs/phase-2-plugins/`](phase-2-plugins/README.md) or Phase 2's 2.4.27 (ruling 2026-12-07).
