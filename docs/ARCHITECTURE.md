# PhoeCord architecture

How PhoeCord is built, why it is built this way, and what breaks when Discord ships an update.

Checked against code: 2026-12-25, 1.5.11; what 1.6.0 changed, 1.6.0; the crates and Android, 2026-12-26, 1.6.2; the crate list, the listen address and intercept list, the default plugins, the languages and the self-updating themes, 2026-12-28, 1.6.12.

---

## The core problem

Vencord patches the JavaScript of Discord's web client: the code arrives as text, so it can be found with a regex and rewritten. Project Phoenix is a native Rust + GPUI binary. It has:

- no JavaScript and no source to patch;
- **no stable ABI**: struct layout, symbol names, inlining and function order change from build to build, and symbols are stripped;
- frequent updates, so anything tied to addresses lives until the next patch.

The UI and theme layers target **Phoenix only**; on today's Electron client PhoeCord uses the network layer alone.

So PhoeCord splits the work into two layers by one rule: **everything that can be done with data is done on the network; we go into the client process only for what is visible on screen.**

| Layer | What it touches | Depends on | Breaks on a Discord update |
|:---|:---|:---|:---|
| **Network** | REST API, Gateway (websocket) | Discord's protocol: public, stable, versioned (`/api/v9`, `v=10`) | Almost never |
| **Theme** | GPUI palette, fonts, spacing | The client's theme structure | Rarely |
| **UI** | The client's own code: settings tab, message rendering | One specific binary build | On every large update; fixed by updating signatures |

---

## Crates

```text
                         phoecord-cli ───────────────┐
                        /     |      \               │
          phoecord-proxy  phoecord-plugin-runtime  phoecord-installer
                 │          │          │                 │
                 │   phoecord-plugins  │ (wasmtime)      │
                  \         │         /                  │
                   └── phoecord-core ┘ ◄─────────────────┘

   phoecord-loader (cdylib, inside the client) ── IPC ──► phoecord-proxy
   phoecord-plugin-sdk (+ phoecord-plugin-sdk-macros; wasm32, used by plugin authors) — no host dependencies

   Android:
   phoecord-loader-android (libpcl.so, inside the app) ──► android-bridge, android-ui, core, plugins, plugin-runtime, transport
   phoecord-installer-gui ──► phoecord-android-install ──► android-check ──► android-bridge, android-ui, android-patcher
   phoecord-android-web (wasm32, the page /android) ──► phoecord-android-patcher
```

| Crate | Responsibility | Must not |
|:---|:---|:---|
| `phoecord-core` | `Val`, ETF, routes, Plugin API | Do I/O or async, depend on our other crates |
| `phoecord-proxy` | TCP/TLS, `CONNECT`, MITM, REST, Gateway, codecs, CA, trust | Know about specific plugins |
| `phoecord-plugin-runtime` | Plugin chain, manifest loading, WASM host, limits | Do network I/O |
| `phoecord-plugin-sdk` | WIT bindings, the guest `Plugin` trait and the `#[phoecord::plugin]` macro (from `phoecord-plugin-sdk-macros`); example `examples/hello-plugin` | Depend on `phoecord-core` or host crates |
| `phoecord-plugins` | Built-in native plugins | Bypass `Host` |
| `phoecord-loader` | Proxy DLL, AOB, hooks, theme engine, IPC with the proxy | Be required by network plugins |
| `phoecord-installer` | Client discovery, CA, DLL install/remove, Vencord import | Act without an explicit user action |
| `phoecord-cli` | `phoecord …` commands | Hold logic that is not in a library |

For Android ([Phase 5](phase-5/README.md), in beta since 1.6.2; how it works: [Phoenix on Android](#phoenix-on-android-phase-5)): `phoecord-loader-android` (the loader inside Discord's app), `phoecord-android-bridge` (the bytes between Phoenix's Rust and its Java), `phoecord-android-ui` (reads and changes what Phoenix draws), `phoecord-android-patcher` (patches the user's own APK), `phoecord-android-check` (tells from the APKs whether PhoeCord fits a build), `phoecord-android-install` (puts it on a phone from the desktop) and `phoecord-android-web` (the patcher for the page `/android` of the site).

Also: `phoecord-transport` (the boundary between a transport and the plugin chain), `phoecord-sigs` (structural locators), `phoecord-installer-gui` (the window), `phoecord-catalog` (plugin packages and the catalog), `phoecord-i18n`, `phoecord-bypass` and `phoecord-flow` (the experimental bypass, [`BYPASS.md`](BYPASS.md)).

---

## Network layer

The base is the proxy, which works with today's Discord; its migration is in the [Phase 1 plan](phase-1/README.md).

1. The client sends `CONNECT host:443` to `127.0.0.1:18463`. Non-loopback connections are refused.
2. A host on the `intercept` list (`discord.com`, `canary.discord.com`, `ptb.discord.com`, `discordapp.com`, `gateway.discord.gg`, `gateway-*.discord.gg`) → TLS is terminated with a certificate from the local CA, and a separate TLS connection to Discord is opened and verified against `webpki-roots`. Everything else is `copy_bidirectional` without decryption.
3. **REST**: the path is normalized (`/api/v9/x` → `/x`). The JSON body is decoded only if `Chain::wants(EventKind::RestRequest{..})`. `Verdict::Reply` answers locally (that is how `NoTrack` works).
4. **Gateway**: encoding and compression come from the query (`encoding=json|etf`, `compress=zlib-stream|zstd-stream`). Every frame → `Val` → chain → back. Once any frame has been changed, everything after it is compressed with PhoeCord's own context, so the client always sees a valid stream.
5. If no active plugin wants the Gateway, frames pass through without decoding.

| Plugin | Events |
|:---|:---|
| `NoTrack` | `RestRequest` `POST /science`, `/metrics`, `/error-reporting-proxy` → `Reply 204` |
| `SilentTyping` | `RestRequest` `POST /channels/{id}/typing` → `Reply 204` |
| `MessageLogger` | `Dispatch` `MESSAGE_DELETE` / `MESSAGE_UPDATE` + a `MESSAGE_CREATE` cache; the deletion is kept: drawn by the row hook where the loader subscribes, else the event is rewritten into an update |
| `FakeNitro` | `RestRequest` `POST …/messages` (emoji → links), `Dispatch` `READY` (Nitro flags) |
| `ClearURLs` | `RestRequest` `POST`/`PATCH …/messages`: strip tracking parameters |
| Slash commands | `RestRequest` `POST /interactions` for PhoeCord-prefixed commands → local `Reply`; the command list is merged into `GET …/application-commands` |

### Phoenix and the proxy

The Electron client honours `--proxy-server` and trusts the system store. Phoenix on Windows does too (seen on 0.1.0.2208): **option 1 is chosen, no hook** (ruling, 2026-11-26). It ignores `HTTPS_PROXY`, so the proxy is passed with `--proxy-server` (the system proxy works as well). Seen from one account up to the gateway `READY`; no pin on `discord.com` and `gateway.discord.gg`. The other options stay here in case a later build changes:

1. Phoenix honours a proxy setting and the system store: no hook is needed, `phoecord launch` is enough.
2. It ignores the proxy but trusts the system: the loader sets the proxy at startup (a hook on HTTP client creation).
3. Pinning or its own root set (`webpki-roots` built into the binary): the loader adds the local CA to the process's root set. The name constraint still applies.

Error reporting (`o64374.ingest.sentry.io`) goes around the proxy.

### Two transports: proxy and in-process

The plugin chain does not know where an event comes from, so the same `Chain`, native plugins and WASM sandbox run behind two transports:

| | Proxy | In-process (Phoenix) |
|:---|:---|:---|
| Where | `phoecord run`: a local proxy on `127.0.0.1` with a per-install CA | Inside `Discord.exe`: the plugin runtime is linked into the loader, which `phoecord launch` injects at start (2.1.7), and hooks the client's own network read/write functions next to the UI hooks |
| Clients | Today's Electron client on Windows, macOS, Linux; Phoenix when in-process is not chosen (every 2.0.x build so far) | Phoenix on Windows; on Linux Phoenix runs proxy-only in 1.0.0 (the in-process transport there is task 3.4.6); on macOS (Apple Silicon) Phoenix runs through the proxy (P.93) and, since #884, with the loader in a re-signed copy (P.89: settings pages, themes, context-menu entries and the plugins whose locators are found on arm64) |
| Needs | A trusted local CA, a port, a background process | No CA, no port, no extra process; VPNs and zapret see only `Discord.exe` |
| Survives client updates | Yes: only Discord's wire protocol matters | No: network hooks need fresh signatures after an update, like UI hooks |
| Install | CA trust + autostart | A "Discord Phoenix (PhoeCord)" shortcut that runs `phoecord launch --channel phoenix`; nothing is copied into the client's folder (2.2.8). The CA is trusted anyway, for the fallback. Windows autostart: a `PhoeCord` entry runs the proxy (`run`); the setup's "Open Discord with PhoeCord at sign-in" option (default on, `phoecord autostart discord on\|off`, `setup --no-discord-autostart`) adds an entry that starts Discord through PhoeCord and takes Discord's own entries away, `uninstall` puts them back. The shortcuts carry the client's icon and PhoeCord's AppUserModel ID (`PhoeCord.DiscordPhoenix`), so the taskbar shows Discord's icon |

**The boundary between them** is `Engine` in `crates/phoecord-transport` (task 1.1.12). It owns the `Chain`, the host state (account facts, KV store, rate limits, timers, strings) and the live config, and knows nothing about sockets, TLS or HTTP. A transport calls its entry points and acts on what they return:

| Entry point | Event | Gives back |
|:---|:---|:---|
| `Engine::on_request(method, route, body)` | REST request | `RequestOutcome` (forward, forward with a rewritten body, or a local reply) and `Effects` |
| `Engine::on_response(method, route, status, body)` | REST response | whether the body was rewritten, and `Effects` |
| `Engine::on_dispatch(payload)` | Gateway, server → client | `DispatchResult`: the payload, extra payloads, changed/drop, sends the plugins queued |
| `Engine::on_send(payload)` | Gateway, client → server | `SendResult`: changed/drop, queued sends, local payloads |

Around them: `Engine::chain_queued` runs queued sends through the Send chain once, `Engine::fire_timer` runs a due timer (the transport owns the clock: `Timers::next_due` / `take_due`), and `Engine::apply` / `sync_packages` follow config and `plugins/`. `Effects` is what plugins queued outside a gateway frame: `locals` go to the client, `frames` (already through the Send chain) go to the server.

What each transport supplies:

| | Proxy (`phoecord-proxy`) | In-process (loader, Windows) |
|:---|:---|:---|
| Event source | `rest.rs` and `gateway.rs` decode HTTP and WebSocket frames from the intercepted TLS streams | Inline detours on the client's own functions: REST `send` and its response future's `poll` (`hooks/detour.rs`, 2.2.2), the gateway frame inflater (`hooks/gateway_recv.rs`, 2.2.3) and `send_text`, the one function every outgoing text frame ends in (`hooks/gateway_send_text.rs`, 2.2.4; the frame encoder detour `hooks/gateway_send.rs` is the fallback when that signature is missing) |
| `Network` (`Host::rest`, `Host::fetch`) | `hostnet::Net`: session headers copied from the client's own requests, Discord's rate-limit buckets, TLS, the `upstream` proxy | `phoecord_loader::net::LoaderNet` (2.2.7): the same rules (`phoecord_transport::net_rules`) over a small blocking HTTPS client (`ureq`, rustls) of its own; the session comes from the `send` detour, which reads a Discord API request's headers (`abi::read_headers`) only while there is no session or the last refresh is over 60 s old. An `upstream` proxy is refused in-process for now (the call fails with an error, it is never sent directly) |
| Timer clock | A tokio task (`timers::drive`) | One thread (`transport::Clock`) |
| Delivering `Effects` | `locals` to a broadcast the gateway tasks read (each with the account it is for), `frames` to the newest live gateway connection (`live.rs`) | `locals` queue until the dispatch detour takes them (dropped without that hook); `frames` would need a way to originate a send: the outgoing hook (2.2.4) only sees, rewrites and drops frames the client itself sends, so plugin frames are dropped and logged (`transport::Delivery`) |
| Not needed | | CA, port, TLS, extra process |

Why not in-process on today's client: Electron's network stack is Chromium's (BoringSSL) and the Gateway lives in the sandboxed renderer process, so hooks there are fragile and plugins could not read their config or data. Why not proxy-only on Phoenix: the loader is needed there anyway for the UI, so moving the network hooks into the same DLL removes the CA, the port and the extra process. Stage 2.1 showed what Phoenix's network stack is: a `reqwest` transport with a hookable `send` and response `poll`, a gateway registry built per instance at run time (hooked through its build/insert path, not a static table) and an outgoing send path. So in-process is Phoenix's main transport on Windows (2.2.2–2.2.4, 2.2.7; ruling of 2026-11-29, issue #232), and the proxy stays as the fallback when signatures for a new build are missing. Phoenix's error reports (Sentry) connect directly, so on the proxy transport NoTrack cannot block them.

**On today's builds that fallback is what runs.** On every 2.0.x build so far the client streams its REST answers (`Response::Streamed`), which the response hook does not read (`HookPlan::response_layout`), so `auto` takes the proxy and the loader does the UI. `--transport in-process` still forces in-process on Windows, but there the plugins do not see REST answers.

**Choosing the transport for Phoenix (rulings, 2026-11-26; task 2.2.8).** `phoecord launch` decides before the client starts, because `--proxy-server` is a command-line flag. It checks the client with the same locators and `phoecord_loader::plan` as `phoecord check`, and caches the result (`phoenix-check.json`, `choice::CheckCache`) by the client's `.text` hash and a hash of the signature folder, so a Phoenix update or a signature hot-fix re-runs the check. `--transport auto|proxy|in-process` (or `[phoenix] transport` in `config.toml`) overrides the choice.

- **All or nothing per launch.** Every entry point found: in-process, no proxy process; the loader builds its own `Engine` from `config.toml` (built-in plugins and WASM packages), starts the transport, its timer clock and the detours (`phoecord_loader::start`). Any one missing: the whole launch goes through the proxy and the loader does the UI only, so traffic never passes the chain twice. macOS and Linux always use the proxy.
- **Observer mode (2.4.28), the one read-only exception.** On a proxy launch the loader still hooks the gateway inflater, without writing to it, and hands each dispatch to a second engine (`start::observer_engine_from`) that runs only `phoecord_plugins::OBSERVER_PLUGINS`, the plugins that record UI state, on a `Shared::read_only` host: no network, toasts, disk writes or timers, and its answer is thrown away. The proxy keeps the wire.
- **A failure during a session** is not switched to the proxy live: network plugins stay off until the client restarts, and the build is marked failed (`choice::mark_failed`), so the next launch uses the proxy until a signature hot-fix. The CA is installed up front for that fallback.
- **Handover.** `phoecord_installer::phoenix::choose` decides from `check::transport_plan` and `Plan::all_in_process`; `launch` passes the decision to the injected loader in its environment (`PHOECORD_TRANSPORT`, the cache path, the signature folder's hash).
- **Same rules on both.** `Host::rest`, `rest_files`, `fetch` and `fetch_with` use `phoecord_transport::net_rules` on both transports; in-process they go through `LoaderNet` with the session the `send` detour reads. An `upstream` proxy is not supported in-process, and what plugins queue for the server has no way out there (`transport::Delivery`).


For VPN and zapret users on the proxy transport, the proxy can send its upstream connections through an upstream proxy (SOCKS5 or HTTP), so Discord traffic takes the same tunnel it would without PhoeCord (task 1.1.11).

---

## Plugin API v1

Developer documentation for third-party plugin authors (quick start, every event, every right, publishing, localization) is in [`docs/plugins/`](plugins/README.md); this section is the design.

The v0 proxy gave each plugin a trait with eight hooks and direct access to `Config` and `Account`. That cannot cross a sandbox boundary. PhoeCord reduces the contract to three types (`crates/phoecord-core/src/plugin.rs`):

```rust
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> &Manifest;
    fn wants(&self, event: &EventKind) -> bool;          // cheap filter: do not decode what nobody needs
    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict;
}

pub enum Event<'a>   { RestRequest{..}, RestResponse{..}, Dispatch{..}, Send{..}, Ui(UiEvent) }
pub enum UiEvent<'a> { MenuAction { entry, channel_id, message_id }, .. }
pub enum Verdict     { Pass, Changed, Drop, Reply { status, body } }
pub trait Host       { setting, kv_get, kv_set, self_id, notify, log, emit_send, emit_dispatch,
                       plugin_enabled, set_plugin_enabled, set_setting, append_data, trim_data, guild_emojis, channel_guild, rest, fetch,
                       t, schedule, schedule_as_event, cancel_schedule, fetch_with, request_query,
                       open_modal, close_modal, open_link_in_client, .. }
pub trait ChainHost: Host { begin_plugin, set_fetch_hosts }   // host side, only the chain calls it
```

`Event`, `EventKind`, `UiEvent`, `Verdict` and `Layer` are `#[non_exhaustive]`; `Manifest`, `MenuEntry`, `SettingSpec` and `HostResponse` too, built with `Manifest::new(id, name, version, description)`, `MenuEntry::new(id, label)` and `HostResponse::new(status)` and then filled through their public fields. A host treats a verdict it does not know as `Pass`. Fallible `Host` methods return `Result<_, String>`; the text is for logs and people, not a contract to match on.

UI events come from the Phoenix loader's UI hooks (Phase 2.3) and go to the declaring plugin only (`Chain::ui_to`). `UiEvent::MenuAction` is a click on one of the plugin's `Manifest.menu` entries, `MenuEntry { id, label, menu, icon, when }`:

- `label` is a key of the plugin's `.ftl`; `icon` is the name of one of the client's `icons/<Name>.svg`, or none (#497). On a `chat_bar` or `server_list` button the icon is the button and the label its tooltip (1.0.3).
- `menu` (`MenuKind`) picks the place: `Message`, `User`, `Channel`, `Server`, or something that is not a menu (`ChatBar`, a shortcut, `TitleBar`, ...); each has its own event (`UserMenuAction`, `ChannelMenuAction`, `ServerMenuAction`, `TitleBarAction`, ...).
- `when` (`MenuWhen`: `always`, `own_message`, `has_attachments`, `has_images`, `has_videos`, `has_text_files`, `has_custom_emoji`, `has_media`, `has_pdfs`) says on which messages the entry is drawn, decided from the flags the transport keeps of every message it sees (`phoecord_core::message_facts`; the proxy pushes them to the loader).

Every UI event has a stable `snake_case` name (`UiEvent::name`) and a `Val` form (`to_val` / `from_val`, ids as strings): that is what the loader's `ui.event` IPC message and WASM plugins carry, and what `plugin.toml` filters on (`events = ["ui:menu_action"]`). The client's optimistic delete is not a UI event but a dispatch, `PHOECORD_LOCAL_DELETE` (`LOCAL_DELETE_EVENT`, `d` shaped like `MESSAGE_DELETE`), which `Engine::on_request` sends when the client's `DELETE /channels/{c}/messages/{m}` goes out, so it works on both transports with no UI hook (ruling 2026-11-27).

**`open_modal`** takes a `Modal` of plain data (`phoecord-core/src/modal.rs`): a `body` and a `side` pane of `ModalItem`s, and buttons. The host refuses one that `Modal::check` does (too many items, too long a text, a picture that is not `https`). `ModalItem` is `#[non_exhaustive]`, so a new item is a minor change. `ModalItem::Tiles` is a group of pictures to pick from (`ModalTile { action, image, label, selected }`; a click is a `UiEvent::ModalAction` with the tile's `action`), and `ModalItem::Avatar { url, decoration }` a round avatar with a decoration over it for the `side`. `ModalItem::Swatches { action, colors, picked }` is colours to click, ten in a row; a click is a `UiEvent::ModalAction` with `action:i`, and the host marks the box itself. Built-in plugins only: WASM plugins have no host function for modals.

What the network and timer methods of `Host` do, on both transports:

- **`rest(method, route, body)`** calls Discord's API as the user's own client session. The client's `Authorization` and headers are kept in memory only (never on disk, in logs or in a plugin's hands; dropped after 30 minutes without client traffic or on a 401). It sends only to the client's own API host with a plain route, at 5 calls per 5 s per plugin, 5/s overall and Discord's own rate-limit buckets; a refusal says `retry in X s`. **`rest_files`** sends files the same way as `multipart/form-data` (at most 10 files and 25 MB).
- **`fetch`** calls an outside HTTPS host only if the plugin lists it (`fetch = [...]` in `plugin.toml`, `Manifest.fetch` for built-ins; `*.example.com` matches exactly one more label) or the user added that exact host for the plugin in `config.toml` (`[plugins.<id>] fetch_hosts`); a plugin cannot widen its own list. No Discord credentials, no cookies, no redirects, a 16 MB answer cap. **`fetch_with`** adds the plugin's own headers, refusing `Host`, `Authorization`, `Cookie`, `Proxy-*`, hop-by-hop names and any CR/LF. A `Val::Bin` body goes out as those bytes, with the plugin's own `Content-Type` (else `application/octet-stream`); every other body as JSON.
- **`HostResponse`** carries status, selected headers, JSON body or text, and the raw `bytes` when the answer is not JSON.
- **`schedule(after_ms, tag)`** asks for a `PHOECORD_TIMER` dispatch (`d.tag`) for the calling plugin only (50 ms minimum, 24 h maximum, 64 pending per plugin, memory only); `cancel_schedule(tag)` drops it. `schedule_as_event` keeps the account of the event being handled, for its REST calls. A `rest` or `fetch` inside a gateway dispatch holds up every message behind it: let the frame go on and ask from a timer (`phoecord_plugins::late` for messages).
- **Queued sends.** Sends queued outside a gateway frame go to the newest live gateway connection at once (`live.rs`, proxy), and every plugin-queued send passes the Send chain once. A plugin that sends from a timer should want gateway events, or the connection may be a raw passthrough and the send is dropped with a log line.

`rest`, `rest_files` and `fetch` go through `upstream` when it is set.

`RestResponse.body` is mutable: a plugin that returns `Changed` makes the proxy send the rewritten JSON. `emit_dispatch` queues a server → client frame only this client sees (used for local slash command answers); from a REST event the proxy broadcasts it to open gateway connections. `append_data` is the only way a plugin writes a file: one line into `data/plugins/<id>/<file>`.

Translate uses the existing local dispatch to apply and restore displayed message content. These partial updates do not pass through the inbound plugin chain; as they go out the transport asks Translate once more (`Engine::local_goes_out`: `Delivery::take_locals` in-process, each gateway connection in the proxy), so one overtaken by a server edit or deletion is withdrawn. The transport tells Translate about server deletions before the normal chain, so its translation state is cleared even when MessageLogger retains the row.

Chain rules (`phoecord-plugin-runtime::Chain`): plugins run in load order; the first `Drop` or `Reply` stops the chain; `Changed` from any plugin means re-encoding.

Versioning: `API_VERSION` in the manifest; **v1 is frozen** (2.4.3). Minor (old plugins keep working, `API_VERSION` stays 1): a new `Host` method with a default, a new variant of the `#[non_exhaustive]` enums, a new field of `Manifest`, `MenuEntry` or `HostResponse`, a new dispatch name. Changing or removing anything is major; the host keeps an adapter for the previous major version for one cycle.

The WIT boundary (`wit/phoecord.wit`) is stricter, because wasmtime type-checks a component's imports and exports when it loads: a WIT `variant`, `enum` or `record` with one case or field more or less than the host's makes every plugin built against the old one fail to load (seen in 2.4.3: a guest built before the `ui` case was refused with `expected variant of 5 cases, found 4 cases`). So at the WIT boundary only these are minor: a new function in `interface host`, a new UI event *name* under the generic `ui(ui-event { name, payload })` case, a new dispatch name. `wit/frozen/phoecord-1.0.0.wit` is the frozen copy; `crates/phoecord-plugin-runtime/tests/frozen_wit.rs` fails when `interface types` or the world drift from it or a host function changes, and loads a guest built against it (`tests/compat-guest/`). A WASM package built for PhoeCord 0.5 or earlier (before the `ui` case) must be rebuilt with the v1 SDK; the runtime says so when it refuses one.

### The `plugin.toml` manifest

```toml
id = "clear_urls_wasm"
name = "ClearURLs (WASM example)"
version = "0.1.0"
description = "Strips tracking parameters from links you send"
authors = ["someone"]
vencord = "ClearURLs"
layers = ["network"]
api = 1
events = ["rest_request:POST /channels/*/messages"]   # what the host lets into the plugin: kind or kind:glob
rights = []                                            # kv, notify, emit_send, emit_dispatch, guilds, fetch, rest, plugins, data
fetch = []                                             # outside hosts for the `fetch` right

[[menu]]                                               # optional: message context menu entries (Phoenix)
id = "copy_clean_link"                                 # comes back as `ui:menu_action`'s `entry`
label = "menu-copy-clean-link"                         # a key of the plugin's i18n/<lang>.ftl
icon = "Link"                                          # optional: the client's icons/<Name>.svg beside it

[[setting]]                                            # optional: what the settings tab shows
key = "keep_utm"                                       # the config key Host::setting reads
kind = "bool"                                          # bool, number, text, choice (+ options) or list
default = false                                        # must fit the kind
label = "setting-keep-utm"                             # a key of the plugin's i18n/<lang>.ftl
```

Unknown fields are refused. There is no `[settings]` and no `[i18n]` table: a user's settings are `[plugins.<id>]` in `config.toml`, and a package's strings are `i18n/<lang>.ftl` files. A REST filter matches `"METHOD route"` with a space (`rest_request:POST /channels/*/messages`). A plugin with menu entries lists `"ui:menu_action"` in `events` to receive the clicks. The full field list, the event filters, the rights and the packaging are in [`docs/plugins/`](plugins/README.md) (developer docs for third-party plugin authors).

---

### Archived plugins

A built-in plugin that cannot work on the current client is archived, not deleted (ruling 2026-12-09): its id and reason go into `phoecord_core::archived::ARCHIVED`. It is then absent from the settings, `phoecord plugins` and the site, has no commands or hooks, and `enabled = true` for it is ignored with one log line. Its code stays and is still tested; the list is in [`PLUGINS.md`](PLUGINS.md#archived).

### Licensing of plugins

PhoeCord is GPL-3.0-or-later. The plugin SDK (`phoecord-plugin-sdk` and `phoecord-plugin-sdk-macros`), the WIT contract (`wit/`) and the plugin templates are MIT, so a third-party WASM plugin, which only talks to PhoeCord through that contract, may use any license. A plugin that adapts Vencord code is GPL-3.0 itself.

## Dynamic plugins: choosing a runtime

| | WASM (wasmtime, Component Model) | Lua (mlua) | QuickJS (rquickjs) |
|:---|:---|:---|:---|
| Sandbox | Strong: isolated memory, only explicit imports | Weak: the stdlib must be scrubbed | Medium |
| Author languages | Rust, Go, C, AssemblyScript, JS (via componentize-js) | Lua | JS/TS, familiar to Vencord authors |
| Speed on the hot path (every Gateway frame) | Close to native | Good | Worse, GC pauses |
| Limits | Fuel and epoch interruption, memory limits built in | Instruction hooks | Memory limit and interrupt handler |
| Typed contract | WIT → generated bindings for host and guest | None | None (only `.d.ts`) |
| Size | wasmtime ≈ 10–15 MB | ≈ 0.5 MB | ≈ 1 MB |

**Decision (23.11.2026, see `docs/DECISIONS.md`):** the main runtime is **WASM (wasmtime + WIT)**. The contract is written once in `wit/phoecord.wit` and mirrors `phoecord-core::plugin`. JS authors write TypeScript and build a component with `componentize-js`, so a separate QuickJS is not needed. Lua is rejected: too weak a sandbox for code that sees every message.

How it is built (`crates/phoecord-plugin-runtime/src/wasm.rs`, `package.rs`): WIT has no recursive types, so a `Val` crosses the boundary as a `tree`, an index arena whose `nodes[0]` is the root; the host checks bounds, depth and single use of every node a guest returns. Each plugin has its own `Store` on a worker thread, and `host` imports are served over channels, so no `unsafe` is needed. A package is `plugins/<id>/plugin.toml` + `plugin.wasm`; `events` globs become `wants`, and `rights` (`kv`, `notify`, `emit_send`, `emit_dispatch`, `guilds`, `fetch`, `rest`, `plugins` for reading and switching other plugins, `data` for `append_data`; none by default) gate `Host` methods: a denied call returns an error to the guest. The chain has a built-in segment and a dynamic segment synced from the data folder's `plugins/` the moment a file-system notification arrives (`watch.rs`, 50 ms debounce; a 2 s scan replaces the notifications if they fail, a 30 s scan backs them up): a new package loads, a removed one unloads, a changed one is swapped in at once, and a broken new version leaves the old one running. A built-in id wins over a package with the same id.

Guest limits: no WASI files or sockets (WASI imports trap, except `insecure-seed`, a fixed number that seeds `std`'s hash maps); a per-event time limit (wall time minus host calls): over the 50 ms soft limit the event still completes but counts as a strike, and 3 strikes in 60 s disable the plugin; at the 1 s hard ceiling epoch interruption stops the guest and disables it at once. Measured overhead of the WASM path: about 26 µs per event per plugin on a MESSAGE_CREATE payload (Windows, release, `cargo bench -p phoecord-plugin-runtime`); a memory limit (32 MB by default); on a panic or a limit hit the plugin is disabled until restart and the event passes as `Pass`; `Chain::stopped` gives the reason (`StopKind`), which the settings page and the dev console show.

**Hiding parts of Discord** (#1571): `hide = [...]` in `plugin.toml` (`Manifest::hide`) names parts from a fixed list (`HidePart`), never an element or a function, and is declarative: the WIT is untouched. The names are a permission of their own, not a name in `rights`, so that a catalog entry stays readable to older PhoeCords, which refuse a whole list over a right they do not know. `Chain::hidden_parts` is the union over the plugins that run; the loader asks its own engine or the proxy (`parts.get`) every two seconds and hides them with element rules of its own (`hooks::plugin_parts`), as CollapsibleUI does.

Plugins in one `.js` file (`src/js.rs`, `js-engine/`): the ruling above stands, JavaScript runs inside the WASM sandbox. One guest component holds a JavaScript engine (Boa, pure Rust) and is instantiated once per plugin; it exports the same `plugin` world, and gets the source through one more import, `phoecord:js-engine/source` (`js-engine/wit/engine.wit`), which is not a part of the Plugin API and which other packages do not get. The header of `plugin.js` is turned into the text of a `plugin.toml`, so the parser, the rights dialog and the event filters are the same code. The engine is compiled once per process (`WasmRuntime::shared`), about 3 s, and shared by all `.js` plugins and the check at install. `PackageSet` does not wait for it: a `.js` plugin that is switched on is started on a thread of its own and gets no events until then. An event that would not fit into the guest's 32 MB (`js::fits`, an estimate; the memory limit itself is unchanged) is not given to a `.js` plugin. The engine is in the build only when `PHOECORD_JS_ENGINE` names the component; `package.yml` builds it once, gives it to every program and stops when one lacks it.

**The compiled engine is kept on disk on Windows only** (`<data>/cache/js-engine-<engine>-<wasmtime, target and settings>.bin`, written whole or not at all). wasmtime runs such a file as native code, and the SHA-256 in it finds damage, not a forgery. It is safe on one assumption: whoever can write there can already replace PhoeCord's own files. That holds on Windows, where the setup installs per user into `%LOCALAPPDATA%` and PhoeCord Portable keeps program and data in one folder. It does not hold on Linux, where the program belongs to root, nor on macOS, where the user may have given PhoeCord.app access to other apps' files, which a forged file would then run with. There the code that reads and writes the file is not compiled in, and the engine is compiled at each start.

Built-in plugins stay native for now (`phoecord-plugins`); once the WASM runtime is stable they move to WASM packages, except those where every percent of CPU matters.

---

## UI layer: the loader

### Getting into the process (Windows)

**DLL sideloading.** Windows looks for DLLs in the application folder first. `phoecord-loader` is built as `version.dll` (or `winhttp.dll`, chosen from Phoenix's import table) and placed next to the client exe.

1. `DllMain(DLL_PROCESS_ATTACH)`: nothing heavy (loader lock). Load the real `version.dll` from `System32` by full path and start a worker thread.
2. All exports (`GetFileVersionInfoW` and so on) forward to the system DLL.
3. Worker thread: check the client version → load the signature set → install hooks → report to `phoecord-proxy` over IPC (see "Loader ↔ proxy IPC").
4. Discord's updater puts a new version into a new `app-x.y.z` folder → `ensure_loader` copies the DLL there on the next `phoecord launch` or autostart (see "Installer and releases", loader step).

macOS (Apple Silicon) is reached with `DYLD_INSERT_LIBRARIES` into a re-signed copy of Phoenix (below, P.89); Linux Phoenix is reached with `LD_PRELOAD` (below).

**Phoenix is different (2.1.7): launcher injection, not sideload.** `phoecord dev inject` (`crates/phoecord-loader/src/inject.rs`): `CreateProcess` suspended, `QueueUserAPC` to call `LoadLibraryW` on PhoeCord's DLL on the target's own main thread, then `ResumeThread`. Confirmed live on a real Phoenix process with PhoeCord's own loader (not a third party): `version.dll` stays the real one from `system32`; the payload is mapped by an ordinary `LoadLibraryW`, `DllMain` and the worker ran, detected the build and degraded cleanly (no signature table for it yet), no crash. A third-party tool already on the owner's machine had shown the same method working, in 858 ms, before this. `phoecord launch --channel phoenix` uses the same injection on every launch (2.2.8), in both transport modes, with the loader DLL found next to `phoecord` (`version.dll`, `loader::default_source`); without it, Phoenix starts plainly through the proxy. The above sideload steps remain how today's Electron client is reached.

**Early-access Phoenix inside ordinary Stable Discord (2026-12-11): launcher injection, not sideload.** Discord's early access (User Settings → Phoenix → Switch to Phoenix) installs Phoenix as `%LOCALAPPDATA%\Discord\phoenix-<version>\Discord.exe` beside the Electron `app-<version>` folders (data in `Discord\phoenix`), and Discord's own launcher starts it when `launcher_settings.toml` says `distribution = "phoenix"`. A `version.dll` beside that exe is never loaded (live check, 2026-12-11: Phoenix resolved `C:\Windows\SYSTEM32\version.dll`; an earlier 0.10.x build tried it), so PhoeCord gets in only through `phoecord launch --channel phoenix`, which starts the newest `phoenix-*\Discord.exe` in place with its own data (never downloading or placing anything in Discord's folder) and always injects the loader (`phoenix::dlls_to_inject`). Users open it with the "Discord Phoenix (PhoeCord)" shortcut (`early_access::ensure_shortcuts`: made by `setup`, `run` and `launch`; a second one, "Discord Phoenix (PhoeCord, other install)", only when PhoeCord's own install exists too). A Stable launch through PhoeCord whose `launcher_settings.toml` says `distribution = "phoenix"` starts the early-access Phoenix. After Discord updates Phoenix the shortcut just starts the newer folder; a build that does not pass `phoecord check` starts gate-only. `uninstall` still removes a `version.dll` and `phoecord-loader.txt` the 0.10.x build placed in the `phoenix-*` folders. PhoeCord's own Phoenix install (`DiscordPhoenix\app`) keeps its way (`launch --client <DIR>`).

### Getting into the process (Linux, 3.4.3)

`phoecord launch --channel phoenix` starts Phoenix (`bin/discord-phoenix`, or Discord's `Discord` script that runs it) with `LD_PRELOAD=libphoecord_loader.so` (beside `phoecord`, in its `loader` folder or in `/usr/lib/phoecord-installer`, `loader::default_source`) and the same `PHOECORD_*` variables as on Windows (`crates/phoecord-cli/src/linux_launch.rs`). The proxy transport is the default: `--proxy-server`, `HTTPS_PROXY` and `ALL_PROXY`; in-process needs the network detours' System V entries (follow-up 3.4.6), so `auto` does not choose it: Linux Phoenix is proxy-only in 1.0.0. Linux Phoenix has no access screen, so there is no gate-only start and no access-gate hook; the build is read from its `phoenix-x.y.z` folder. Before the start, the structural locators run on the ELF file when its build has no cached result (`linux::locate`, `locators.json` in the data folder), as `warm_structural` does on Windows.

1. **Constructor** (`linux/entry.rs`, an `.init_array` entry): runs before the client's `main`, single-threaded, like `DllMain` in an injected Phoenix. `LD_PRELOAD` is inherited by every program the client starts, so it acts only in an executable named exactly `discord-phoenix` without `--type=` (not Phoenix's own crash handler) (`linux/start.rs`) and returns at once anywhere else. It places the early hooks (`linux/early.rs`) and starts the worker thread; it does not log.
2. **Worker**: reads its own image (`/proc/self/exe`, `/proc/self/maps`, the program headers through `process_vm_readv`), identifies the build (its `phoenix-x.y.z` folder and the SHA-256 of its code segment in the file), takes the structural targets from the cache or runs them, logs them and the network plan to `loader.log` in PhoeCord's data folder, and reports `hello` / `status` to the proxy over the socket.
3. **Hooks**: the engine is `hook.rs` on both systems. On Linux the detour is PhoeCord's own (`linux/detour.rs`; `retour` does not build for x86-64 Linux): the prologue is relocated by iced's block encoder into a page mapped within ±2 GB, the target gets a 5-byte `jmp`; the other threads are held by a real-time signal whose handler parks each one and records its `rip` (`linux/suspend.rs`). Nothing in that window allocates.
4. **3.4.4 (1.0.0)**: every detour of the Windows loader reads Win64 registers and the Windows build's layouts, so on Linux a located target is hooked only through a System V entry written for it (`early::sysv_entry` for the early hooks; the worker's steps shared with Windows in `worker.rs` for the rest). Hooked on Linux: the gateway observer, the overlay and toasts, the theme, PhoeCord's settings section and pages, the context menus (message, user, channel, the server's "PhoeCord" submenu), profile sections, plugin windows, the 2.4.23 client patches, avatar and banner clicks, the plugins' surfaces in the chat, lists and window, the account panel and toolbox. **Not on Linux**: the network detours (the in-process transport, 3.4.6), CharacterCounter's draft reader (it reads the draft from the client's mapped image, Windows only), streamer mode's automatic switch and the owner crown. A target that cannot be hooked leaves the client untouched, which is also what any failure leads to.

### Phoenix on macOS (P.93: proxy; P.89: the loader)

`phoecord launch --channel phoenix` starts Discord's own early-access Phoenix (`~/Library/Application Support/discord/phoenix-<version>/Discord.app`, found by P.92) through LaunchServices; P.93 started that bundle in place, since P.89 (#884) it starts PhoeCord's re-signed copy of it (`phoecord_installer::mac_copy`, `<data>/phoenix-macos/Discord.app`, ad hoc, no hardened runtime), the same way: `open -W -n -a <bundle> --env HTTPS_PROXY=… --env HTTP_PROXY=… --env ALL_PROXY=… --env NO_PROXY=… --args --proxy-server=…` (`launch::client_command`). The client is then its own responsible process for TCC, which keeps Discord's folder and `libdiscord` its own; `-W` makes `open` return only when that Phoenix quits, so the launch's proxy stops with it, as on Windows and Linux. Discord's own bundle keeps the hardened runtime, which ignores `DYLD_INSERT_LIBRARIES`, so the loader (`libphoecord_loader.dylib`, `crates/phoecord-loader/src/macos/`, found in PhoeCord.app's `Contents/Frameworks`) goes only into the copy, and its loader and proxy variables are also baked into the copy's `LSEnvironment`, so Phoenix's own restart (Cmd+R) keeps PhoeCord. The plugins that work on traffic run, and on Apple Silicon so does the UI layer for the plugins whose locators are found on arm64 (PhoeCord's settings page and the plugins listed under P.89 in `docs/PLUGINS.md`); the others stay off. Without the loader (P.93 alone) an account Discord does not let into Phoenix got Discord's own "No Access" screen (checked on Stable 2.0.101321, 2026-12-13); the loader patches the access gate and `client_access::enforced` as on Windows (`[phoenix] access_gate = false` leaves them). Its TLS trusts the system's store, so the start stops before Discord runs when macOS does not trust PhoeCord's CA: `trust::is_trusted` asks `security verify-cert`, because `add-trusted-cert` can leave the certificate in the keychain with no trust setting.

### Phoenix on Android (Phase 5)

In beta since 1.6.2, arm64 only. Phoenix's logic in Rust is the desktop's, its interface is not GPUI but the system's own, drawn by Java. There is no proxy and no fixed address in Discord's library: everything passes a bridge between the two.

- **Getting in.** The user's own APK is patched on the user's side. `libapp.so` (Phoenix) gets our `libpcl.so` as a library it needs, in place of `liblog.so`, whose one function `libpcl.so` passes on. All parts are signed again with a key that every user has for themselves. The installer window does it over USB or an ADB server, the page `/android` of the site in the phone's browser, as one APK, beside the normal Discord (`dev.phoecord.discord`) or instead of it.
- **Network plugins.** Requests, answers and gateway events pass the bridge as bytes; `phoecord-android-bridge` decodes them and runs the same plugin chain as the desktop. What the client itself sends to the gateway is not seen, and plugins cannot send frames there yet (5.4.2).
- **On screen.** Phoenix's Rust sends drawing operations to Java. `phoecord-android-ui` reads them and adds, hides or recolours views: PhoeCord's page in Discord's settings, entries in a message's menu, ReviewDB's section in a profile, hidden buttons, ClientTheme. A batch it cannot read goes on unchanged.
- **When it breaks.** After two starts in a row that crashed the plugins go off. Discord has a guard of its own as well: it goes back to its old client, where PhoeCord does not run ([`RUNBOOK.md`](RUNBOOK.md), "Android").
- **What it needs.** Discord Phoenix. The user switches to it in Discord's settings, which needs Nitro. The patcher can make the app choose it (5.1.5: `PhoenixLaunch`'s reader of `launch_client` in `classes*.dex`), but that is off since 1.6.5: without Nitro Phoenix answers "No Access" after the sign-in.

Details, with what is read and what was seen: [`phase-5/ai/`](phase-5/ai/).

### Loader ↔ proxy IPC

A Windows named pipe per user, `\\.\pipe\phoecord-<user SID>`; on Linux a Unix socket per user, `$XDG_RUNTIME_DIR/phoecord/loader.sock` (or `/tmp/phoecord-<uid>/loader.sock`): its folder `0700` and owned by the user or the proxy refuses to bind, the socket `0600`, every peer's uid checked (`SO_PEERCRED`), the same API (`pipe_unix.rs`). The proxy (`phoecord run` / `launch`) is the server; the loader, in the main client process only, is the client. On macOS the socket is served too, and the loader connects to it since P.89.

- **Who may connect.** The pipe's security descriptor is `D:P(A;;GA;;;<your SID>)`: a protected ACL with one entry, generic-all for the user running the proxy. No `Everyone`, no `SYSTEM`, no `Administrators`; remote clients are refused (`PIPE_REJECT_REMOTE_CLIENTS`); the proxy creates it with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a second `phoecord run` gets an error instead of sharing the name. The client opens it with an anonymous impersonation level.
- **Protocol.** JSON lines (UTF-8, newline-terminated), one message per line, each with `v` (protocol version, now 1) and `type`: `hello` (loader version, client build, `.text` hash, pid, detection time), `status` (UI layer on/off and why), `settings.get` / `settings.set` (answered by the proxy with `settings.value`, from the `[loader]` table of `config.toml`; keys are 1-64 characters of letters, digits, `_`, `-`; values are booleans, numbers or strings) `ui.event` (name + JSON payload; `menu_action` runs a plugin's context-menu entry through the proxy's chain, others are logged) and `menu.get` / `menu.items` (the entries of the running plugins for the loader's context-menu hook, each with its menu kind; 2.3.5, 2.3.11). `phoenix.store` (loader → proxy, once, no answer: Phoenix's data folder, whose `store/<account>/cache.sqlite` MessageLogger reads read-only, `Host::phoenix_message`) and `logger.sub` / `logger.push` (a connection the loader keeps open while its message rows know which message they draw: the proxy pushes MessageLogger's marks, all of them first and then what changed, and meanwhile its MessageLogger drops the deletions it keeps and leaves the text alone; 2026-12-13). A line over 64 KiB, invalid JSON, an unknown `type` or another `v` drops the connection.
- **AntiRickroll and TimezoneDB.** On proxy launches the loader asks the proxy about each drawn message with `rickroll.get` and `zone.get` (a message id only) and keeps the answers for 30 seconds. `rickroll.value` says whether there is a link and which kind of list matched, never the link; `zone.value` is an offset from UTC. New messages' rickrolls come from the loader's own observer copy, which also gives MessageLatency's clock; the proxy is asked only where that copy has nothing.
- **SpotifyControls while Invisible.** No gateway event names your track then, so the proxy's plugin asks Spotify's player API on a timer. The loader keeps a `spotify.sub` connection where the card is hooked; `spotify.push` carries the whole answer each time (title, artists, album, the cover's hash and the start and end times; no token), and the cover's link is built on Spotify's image host. It is empty while you are visible: the card then reads the observer's track as before.
- **FakeNitro's pictures.** Where the rows draw pictures, the loader keeps a `fakenitro.sub` connection. `fakenitro.push` carries message, emoji and sticker ids and whether each is animated; the rows build the addresses on Discord's CDN from them. While a loader is subscribed the proxy's plugin hides the embeds the pictures replace, and only messages whose embeds were hidden are pushed, so none is shown twice. The plugin or a `transform*` setting turned off is noticed within two seconds and takes the pictures back.
- **Names of a late observer.** On the first start of a build the loader's gateway hook goes in after the accounts' `READY`s. Once it is in, the loader sends `names.get` one time; the proxy answers with its names model (accounts and their servers, roles, owners, nicknames, user names and avatar hashes) in `names.value` lines of at most 48 KiB of facts, the last without `more`. The proxy reads every dispatch before the client does, so the answer covers all the hook missed; the loader only fills gaps with it. An older proxy closes the connection.
- **SoundboardToVoice.** With the plugin on at start and its detour in the voice engine, the loader opens a `mic.sub` connection. The proxy's plugin sends a clicked sound over it as `mic.push` lines and waits up to 2 seconds for `mic.done` (taken, muted, not in a call, too many sounds); without an answer the click goes to Discord unchanged. With several clients the sound goes to the process that sent the click.
- **TimezoneDB in the user menu.** `zone.user.get` (a user id) is answered with `zone.value`; the menu waits at most 40 ms for the proxy and never for the service.
- **WhoReacted.** On proxy launches the loader's worker sends `reactions.get` with a drawn message id, never a channel, emoji or route. `reactions.value` returns just the groups to draw (emoji, count and up to five user ids and avatar hashes each) and whether more are pending. Only the enabled plugin's existing timer fetches reactors, for reactions it already knows from client traffic. An older proxy closes this separate connection; the client's own reactions still work.
- **Where it is defined.** `crates/phoecord-loader/src/ipc.rs` holds the message types and the line codec, with no OS code; the proxy depends on `phoecord-loader` with the `dll` feature off and uses the same types, so there is one definition and the loader never depends on the proxy. The pipe itself and all its `unsafe` are in `crates/phoecord-loader/src/pipe.rs`; the proxy serves it through that safe API (`crates/phoecord-proxy/src/ipc.rs`), which keeps the rule that `unsafe` lives in the loader crate only.
- **The loader never blocks the client.** The worker connects after detecting the build and sends `hello` and `status`. Opening the pipe does not wait; it tries five times (0, 0.5, 2, 5 and 15 s apart) on its own thread and then gives up quietly, with one line in `loader.log`. A client started without a proxy runs as before.
- **The proxy logs one line per loader connection:** `loader connected: build …, hash …, UI layer on (loader …, pid …, detected in … ms)` ("UI layer off (unknown client build)" when no table matches).

### Finding functions

On Phoenix 2.0.x the hook targets and layouts are found structurally, from the code flow (`crates/phoecord-sigs`), with no table per build ([RUNBOOK](RUNBOOK.md) 3h). The byte signatures below are the older way.

**AOB signatures** (`crates/phoecord-loader/src/aob.rs`): a byte mask with `??` for addresses and offsets. A signature counts as found only if the match is **unique**.

```toml
# signatures/phoenix.toml (public, compiled in)
[build."0.0.123"]              # version from exe resources + .text hash
theme_palette   = { aob = "48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8B D8", rip = 3 }
settings_tabs   = { aob = "...", rip = 3 }
message_render  = { aob = "..." }
```

Process: Ghidra/IDA + the open GPUI (Zed) sources → find the function → make the signature robust (anchor on strings and on calls into GPUI crates, not on Discord's inlined code) → test on a `.text` dump of two adjacent builds. Signatures live apart from the code and update without rebuilding the loader.

**Where tables come from (2.2.10, ruling 2026-11-27).** The tables are public: `signatures/phoenix.toml` is compiled into the loader and `phoecord` (`signatures::BUILTIN`) and reaches users with PhoeCord's signed updates. `%LOCALAPPDATA%\PhoeCord\signatures` is read on top: a table there replaces the compiled-in one of the same build key (a hot-fix, `phoecord signatures install`). The loader, `phoecord check` and the Phoenix launch choice all read them through `SignatureSet::load_with_builtin`.

### Surviving a new Discord build (2.4.30)

What broke from 0.1.0.2498 to Discord 2.0.x, and the second route each chain got, so one lost anchor costs one locator, not a subtree:

| Chain | What broke | Second route |
|:---|:---|:---|
| HTTP transport → `http_send`/`poll`, allocator, `frame_schedule`, `app_notify` | the anchor string is copied into 21 code units | the one loader a `dyn Transport` vtable holds as its first method |
| GPUI builders → layouts, styles, modal, overlay, clickable, folder grid | the tester sign-in button is gone | the Phoenix sign-in button; `on_click` told by its `Rc` handler store; the call after `ActionRow` followed through a jump |
| `mana_html::…` type names (text fields, modal) | the crate is renamed `leyline` | `fields::renamed` tries every known name |
| `App::notify` | no argument reshuffle | its two `u32` arguments spilled side by side |
| handler `Ok` word | a 51/32 vote | the gateway sender's own `Ok` tag settles it |
| settings label, visibility guard | a second `PHOENIX` loader; the guard past a flag test | packed name and id; the sidebar's callees scanned deeper |
| forward switch, emoji check | inlined | the inlined check is matched in place |
| quick reactions | no longer under the chat list | the default reactions' `&str` table |
| message menu, GIF picker | more loaders of the anchor | every loader tried, the one that decodes kept; a second string |
| view renders (`*_render`) | one AOB per view, per build | `views::view_render`: the type name, the closures the code naming it builds, the one whose `call_mut` borrows the entity (two GPUI `app.rs` panics) and hands its long call's output slot to an `into_any_element`; the loader takes it before the table (17 of 20 on 2.0.x; the rest fall back) |
| relationship tallies → pending counts, Home count and badge, NoPendingCount | Canary 2.0.102037 memoizes each tally in a small wrapper | the tally one call further, through the wrapper |
| `Window::present`, `Window::refresh` | present sets its cell to a flag; `set_dirty(&self)` takes the invalidator's field; the draw sits in a step of its own | the cell set from a register; the field's address (`WindowRefresh::by_ref`, the loader passes it); the draw one call further |
| settings sidebar list | the list method moved to vtable slot `0xc8` | a nearer slot where no far one matches |
| user menu rows pass, DM row menu | the wrapper and the DM builder are inlined into one large caller | the pass among the calls after the builder; `dm_menu_inline`, whose DM channel the loader reads behind the fifth argument |

**Single points of failure left.** Each of these still rests on one anchor: the access gate (`desktop_access_gate_blocked`, from Canary 2.0.101917 `access gate shown blocked`, the reference mod shape; gate-only depends on it), `client_state` (`ClientStateguild_versions`), the gateway registry walk, `ManaTheme`'s type name, the settings section (`account-loading`, which 2.0.101081 already lacks), the message header (`header-app-tag` template), the member row (`member-{}-{}`), and the DM row (`dm-name-bounds`). The AOB tables of `signatures/phoenix.toml` cover 0.1.0 builds only; the loader's per-build layout tables (`switch`, `settings_page`, `view_layout` and others) are used where one exists for the build. When the structural locators miss, the launcher starts the build **gate-only** (`[phoenix] gate_only = "auto"`): the access bypass and the message alerts alone, so a new Discord build always opens. The build watch (`.github/workflows/discord-watch.yml`, twice an hour) runs `phoecord sigs` on Discord's newest build of each channel (Windows, Linux, macOS arm64) and opens an issue with the misses.

### Hooks and themes

- **Hooks**: inline detours (`retour` or our own trampoline), installed with threads suspended, removed on unload.
- **Themes**: GPUI draws from a palette (`Hsla` colours in the theme struct). A hook on fetching the active theme replaces palette values from the user's `theme.toml`. The client's theme type is `ManaTheme` (2.3.1, `hooks::mana_theme`).
- **Settings tab**: a hook on the user settings section render adds PhoeCord's page under the developer page, as text and the client's own switch rows with PhoeCord's click; since 2.3.24 PhoeCord also has a section of its own in the settings sidebar (`hooks::settings_sidebar`, pages laid out by `hooks::settings_host`); settings are read and written over IPC to the proxy on the proxy transport, and from `config.toml` directly when Phoenix runs in-process (2.2.8). The page itself is plain data built by `phoecord_loader::ui::settings` (manifests, `SettingSpec`s and the config in, a `Page` out; user edits checked against the manifests and saved through `Shared::persist`), so the native page only draws it; in-process it is wired to the loader's own `Engine` (`engine_page`, `engine_commit`); on the proxy transport the plugins come over the loader IPC (`plugins.get` → `plugins.list`, split into lines under the IPC's line limit, labels translated by the proxy) and an edit is written to `config.toml` (`ipc_page`, `file_commit`), which the proxy reloads live.
- **Where UI hooks attach** (proposed from the GPUI notes): the exit of `DiscordApp::render` for overlays and toasts, `MenuView::render` for context menus, and the router and workspace regions for tabs and panels.
- **Other context menus (2.3.11, live: user and channel; server hooked).** The user, channel and server menus are built the same way, each with its own copy of the append helper. Their ids come from the anchor entry's own click handler: its closure captures what the menu is for ("Block": server, channel, user; "Copy Link": the channel; "Mark As Read": the server). A plugin picks the menu with `MenuEntry::menu` (`kind` in `[[menu]]`) and gets `UiEvent::UserMenuAction`, `ChannelMenuAction` or `ServerMenuAction` (ruling 2026-11-27). An entry appended right after a menu's first entry is not drawn, so the anchors are later entries. Signatures: `user_menu_push` / `user_menu_after_anchor`, the same for `channel` and `server`.
- **Message context menu (2.3.5).** The right-click menu and the "..." button share one build function, rebuilt on every frame while the menu is open; each entry is a record in a `Vec` with its own label and click handler. `hooks::context_menu` detours the helper that appends a record and, right after the native "Copy Message Link", appends one record per plugin entry: a copy of that native record with PhoeCord's label, element id and handler. The build function's `call` is pointed at a stub that records the menu's channel and message ids, so a click becomes `UiEvent::MenuAction`: through `Engine::menu_action` in-process, over the loader IPC (`menu.get`, `ui.event`) through the proxy. An entry with `when` is drawn only on a message the condition holds for (`hooks::menu_gate`, from `message_facts`; the proxy pushes the flags as id sets over `menu.gate`); a message never seen fits no condition. Signatures: `message_menu_push`, `message_menu_after_anchor`, `message_menu_build_call`.
- **Deleted messages**: `MessageLogger` keeps the message and draws it as Vencord's does: a red tint under the row (`deleteStyle` `overlay`, the default) or red text (`text`), earlier versions of an edit above or below the text or behind a "History" link, a collapsed line if wanted. Where the loader's row hook runs in the same process, the plugin drops the deletion and `hooks::row_ui` draws it; through the proxy the loader subscribes to the plugin's marks (`logger.sub`) and it looks the same; with no subscribed loader the deletion becomes an update with those lines written into the text as Discord markup. On 2.0.x the body is made only at layout, so `hooks::message_body` and `hooks::body_tint` write into the body's own element, and a red cover (`COVER_ALPHA`) lies over the row's content; a GIF or video keeps its colours, because its player draws after the cover (never wrap a picture in its own slot: that crashed the client). Your own deletion goes through Phoenix's pending actions, not the gateway: `hooks::pending_delete` gives it up so the row stays. A message deleted before PhoeCord saw it is read from Phoenix's own cache (`phoecord_transport::phoenix_store`, read-only). A kept message never carries mentions, so it never pings.
- **The account area's panel stack (1.0.5).** The voice, activity and account panels sit in one stack (`user-panels`). Two inline hooks found structurally (`user_panel_render`, `user_panel_wrap`; `hooks::user_stack`) pin PhoeCord's pieces onto the finished stack `Div`, so they are laid out against the stack, not the window: CallTimer's time (from the stack's top right, moved down for a stream's panel and for the Spotify card's room) and SpotifyControls' card, which makes its own room first in the stack's children. The overlay on `PanelView`'s root at fixed pixels stays as the call time's fallback. Windows Canary 2.0.101917 returns the stack `Div` itself, with no wrapper: there only the render is hooked, and the pieces go onto the `Div` in its return slot once it is back. **The room under the lists (Windows).** The stack floats over the foot of the sidebar, and the client pads the lists (`#channels`, the rail) by a height it keeps in an `Rc<Cell<Pixels>>` shared by the root view and `PanelView`. It does not measure the stack for it: it takes the bounds of the `user-panels` card inside `user-panels-host` and adds an extra `PanelView`'s render works out for what lies above the card, so PhoeCord's room, a child of the host, was in neither. `hooks::panel_room` adds it to both after each render and asks for a full redraw when it changes; the fields come from the render itself (`locate::panel_height`), and are compared at run time before anything is written.
- **The DM list's order (PinDMs).** A detour on the function that returns the DM list's channel ids gives the client a reordered copy (categories, pinned DMs, a collapsed category's rows moved to the end so no gap stays under its header). The client takes a new order only in a forced sync, which it runs when its DM data changes, so a change of the categories makes `hooks::lists` force the sync step once on the next layout (`dm_list_sync`). On Windows an open category's header is a line above the list row of its first DM. No row is added, so every row keeps its index and its DM; that row is made taller instead, in two places: the height the sync asks for before a row is drawn (`dm_list_row_height`), and the drawn row itself (`dm_list_row`, the line composed above the finished element), which the list measures. `dm_list_scroll_to` gets the lines above the selected DM. The list is drawn from a cache of the client's own, so a change of the categories also marks the view that holds it dirty: the last one on the window's stack of drawn views (`window_view_stack`) while a row is drawn. With any of these but the scroll missing, the header stays a label over the DM's row.
- **Shipped themes update themselves (1.0.5).** At start the loader (`ui::themes::refresh`) overwrites a shipped theme file (Default, High Contrast, Light, Midnight, the four Catppuccins, ClearVision, system24, Cyberpunk, Modern Glass, Modern Glass Light, Dark Matter, Discord+, NotAnotherAnimeTheme) with PhoeCord's new text when the user has not edited it (it equals what PhoeCord last wrote, kept in a record next to the files), the active file too while it is still a copy of it; an edited file is kept and `loader.log` says so once.
- **A complete `READY` for plugins that need it.** The proxy empties the cached versions in `IDENTIFY`'s `client_state` (`phoecord_transport::full_ready`) so the gateway sends every guild in full, every DM when PinDMs or ReadAllNotificationsButton is on, and every read state (`read_state_version` 0) when ReadAllNotificationsButton is on; without that Phoenix's own cache hides most of them from the plugin (#782). It also drops `initial_guild_id`: with it Discord sends the server last open ahead of `READY`, in `INITIAL_GUILD`, and leaves it out of `READY`.
- **Element IDs for CSS themes (a hook put in and taken out at run time).** Phoenix has no DOM, so a CSS theme's element rules need the IDs Phoenix lays its containers out with. While `phoecord theme elements on` holds, `hooks::element_ids` detours GPUI's container layout (`locate::elements`) and counts, for each container with a named ID, its path: the names on the window's element ID stack from the root down, `div` for a container without one. For each path it also keeps the place among the parent's children, the base style Discord gave it and, on Windows, its bounds (a second detour on `layout_bounds`, `phoecord theme elements tree`). It only reads; a panic turns it off for the run. The hook goes in and comes out while Discord runs, with the other threads held (`hook::HookSet`), and passes every argument place on as it came (naked stubs on Win64, eight integer and eight float registers on System V and arm64). The CLI and the loader talk through two JSON files in PhoeCord's data folder (`element-ids-control.json`, `element-ids.json`), not the pipe, which an in-process launch does not have.
- **Element rules (CSS for Phoenix's elements, hooks put in and taken out with the theme).** A theme's `[elements]` CSS (`theme::elements`, the reference mod reader; `docs/element-rules.md`) is applied by `hooks::element_rules`, the reference mod engine: the recorder's container layout detour, shared and in while either needs it, writes each matching rule into the `Div`'s base or hover `StyleRefinement` box as its layout begins, before Discord reads it (never after prepaint), and adds `::before`/`::after` as children of their own built with the client's element builders; `Svg`'s layout and the layout request take `svg` and `node` rules; `Window::paint_glyph`/`paint_image`/`paint_svg`/`paint_quad` get a changed copy of their colour, corners or quad for `::text`/`::image`/`::icon`/`::box`. The locators are `locate::elements::element_rules` and `locate::paint` (the reference mod's, `Targets::element_rules`). Each theme load publishes the rules with a generation number the hooks check on Discord's UI thread, and puts in only the hooks they need. `@font-face` files go to `TextSystem::add_fonts` on the UI thread and Discord's families are mapped in a `resolve_font` detour. Any failure turns element rules off for the run; the palette is untouched.

### Degradation

| What happened | What PhoeCord does |
|:---|:---|
| Unknown client build | The UI layer stays off, network plugins work, a notice says "UI plugins are waiting for a signature update" |
| A signature is missing or ambiguous | Only the feature that depends on it is disabled |
| A panic in a hook | The hook is removed, the error is logged; the client keeps running |
| The proxy is not running | The loader does not interfere with the client and intercepts nothing |

Which entry points and UI features run is decided in one place, `phoecord_loader::plan`, from the locator results: an unknown build is proxy only without UI, and a failed locator costs its own entry point or feature. Two entry points also depend on another one: `on_response` on `on_request` (it needs the method and route), `on_send` on `on_dispatch` (one gateway connection). `on_dispatch` does not depend on `on_send`, because Phoenix may have no send function to hook. `transport::InProcessTransport` asks the plan before every entry point; the detours of 2.2.2–2.2.4 call it.

---

## Installer and releases

- **GUI toolkit: [egui](https://github.com/emilk/egui) (`eframe`).** Pure Rust, one small static binary, mature on Windows, macOS and Linux, no runtime to install. GPUI was considered for practice before Phase 2, but it is heavier and its API still moves; GPUI knowledge comes from the research stage (1.6) instead. The GUI is a thin layer over `phoecord-installer`, so the toolkit can change later without touching install logic. Cyrillic needs an embedded font with Cyrillic glyphs (egui's default font has none). Look: a dark red theme, tabs and motion (egui's `animate_*` helpers with custom easing); the first screen is the terms of use, which must be accepted before anything is installed.
- **Install log and rollback.** Every change outside plain files goes through the `System` trait; each step is appended to `install.log` only after it succeeds, and uninstall undoes the log newest-first, so it never removes what PhoeCord did not create.
- **Loader step (1.5.6, Windows, opt-in).** `phoecord setup --loader` logs the choice (`LoaderWanted`: channel and channel folder) and copies `version.dll` from next to the `phoecord` binary into the newest `app-x.y.z` folder (`phoecord-installer::loader`). Ownership is by content: each copy is logged as `LoaderCopy` with the SHA-256 of what was written; a `version.dll` already in the target whose hash PhoeCord did not record for that file is foreign and is refused, never overwritten. Reconcile: `ensure_loader` runs first in `phoecord run` (the autostart path) and `phoecord launch`, before the client starts, and copies the DLL into a new `app-x.y.z` after a Discord update; it is idempotent, does nothing without the opt-in, and turns every problem into a logged warning instead of failing the command. Uninstall removes every logged copy (old app folders included) that still holds bytes PhoeCord wrote, and keeps a file that was replaced since. On Electron clients the loader only forwards to the system DLL: the UI layer stays off there.
- **Packages per OS (2.4.5, rulings Q1–Q3).** One installer per OS, built by `.github/workflows/package.yml` from `crates/phoecord-installer-gui/Cargo.toml`: Windows gets the NSIS setup `.exe` only (per-user, no administrator prompt; the WiX `.msi` was dropped), macOS `PhoeCord.app` in a `.dmg` (arm64 only since 0.10.1; Intel Macs build from source), Linux a `.deb` (cargo-packager) and an `.rpm` (cargo-generate-rpm), x86-64, built on Ubuntu 22.04 for its older glibc and test-installed in CI on Ubuntu and in a Fedora container. Every package carries both binaries side by side, the window (`phoecord-installer`) and `phoecord`. The Windows setup also carries the loader, in `loader\version.dll`: never next to `phoecord.exe`, where the DLL search order would load it into PhoeCord's own programs; `loader::default_source` looks next to the binary first (the release `.zip`, a build from source), then in `loader\`. The Linux packages carry the loader (`libphoecord_loader.so`, 3.4.3–3.4.5) and `PhoeCord.app` has it in `Contents/Frameworks` (Apple Silicon, P.89). Since 1.6.2 the desktop installers and the Windows zip also carry `libpcl.so`, the library for Android, built once by the same workflow.
- **The Windows setup is PhoeCord's own NSIS template** (`assets/installer/nsis/installer.nsi`, a marked copy of cargo-packager's, MIT). Before it copies files it runs `phoecord stop` and then ends any `phoecord.exe` still running, because a running binary is locked (Q7). Removing PhoeCord in Windows' Installed apps runs `phoecord uninstall` first, so the CA, autostart, shortcuts and loader copies go too (Q6); the reinstall page passes `/UPDATE` to the old uninstaller, which then keeps them. On macOS and Linux the OS has no such hook: press Uninstall in the window (or run `phoecord uninstall`) before removing the app or the package.
- **Automatic updates (2.4.5, rulings Q4, Q5, Q7; `phoecord-installer::update`).** `[update] auto` in `config.toml` (default on), a switch in Settings; `phoecord upgrade` checks at once.
  - **When.** At most once an hour (`CHECK_EVERY`): in the background of the window and of `phoecord run`, and a few seconds after `phoecord launch` started the client, so Discord's start is never held.
  - **What.** This repository's GitHub release list; the newest release that is not a draft, not a prerelease and has no `-` in its tag. If it is newer, the file for this kind of install (setup `.exe`, `.dmg`, `.deb` or `.rpm`), `SHA256SUMS` and its minisign signature go to `<data>/updates/`.
  - **Trust.** The signature must verify with one of the public keys compiled in (`crates/phoecord-installer/update-key-2.pub`, used since 1.0.0, or `update-key.pub`, used up to 0.10.4) and carry the trusted comment `phoecord <version>` of that release; a missing or bad signature or any hash mismatch is refused, the reason kept in `updates/state.json` and shown in Settings. A compromised GitHub account or release cannot ship an update; `release.yml` leaves a draft, so nobody sees a half-uploaded or unsigned release.
  - **Install.** At the next start of the window or of `phoecord run` (both only while no Discord runs; the "Update now" button installs at once), before `phoecord launch` starts the client if none runs, or by the hourly look of a running `phoecord run` once no Discord and no loader is there. Windows runs the setup silently (`/S`, `/R`, `/LAUNCHPROXY`, `/LAUNCHCLIENT` with `phoecord resume-launch`), macOS swaps the `.app` from the `.dmg`, Linux runs `pkexec dpkg -i` / `pkexec rpm -U` from the window only. CLI archives and builds from source are only told that a release is out.
  - **Reading the client ahead (Windows).** The first start of a Discord build by a PhoeCord release searches the client's exe for the hook targets. `phoecord warm-client` does that before (idle priority, at most two threads, one search at a time): after a setup, for a downloaded update (its verified setup, started with `/WARMCLIENT`, runs its own `phoecord.exe` from the temporary folder and installs nothing), and for a build that Discord or PhoeCord downloaded. Results of both releases stand side by side in `locators.json`. An entry one release cannot read goes back into the file unchanged. A start that comes meanwhile waits for the search (at most 40 s) and lets it use every core. On battery, behind a full-screen program or with less than 2 GB of free memory `warm-client` starts no search and exits with 75: the loader asks again every minute, an update at its next check; a search that fails is started three times at most.
  - **Telling the user.** The window says once what changed; when it skips a download because a Discord is open it says that too, and a download that waits has "Update now" in the sidebar and in Settings (#1630); on Phoenix a toast says "updated to" once and once per version that a download waits (`ui::update_notice`).
- **Discord Phoenix builds (2.4.22 b, 2.4.31).** The user follows a release, Stable or Canary, and PhoeCord takes its newest build from Discord's own manifest (`discord.com/api/updates/distributions/phoenix/manifests/latest`, `phoenix_release`, `discord_build::latest`): the app's Install tab when it is open, `phoecord phoenix install`, and on Windows `phoecord launch` in the background (`phoecord phoenix-update`) when Phoenix is PhoeCord's own install. A package is accepted only from Discord's download hosts, with a SHA-256 and a size up to 1 GiB; it is downloaded in 4 MB ranges into `<data>/discord/`, hashed before anything is unpacked, unpacked with every path checked, and installed beside the current build. The launch starts the newest build that passes the check, else an older one that did, else the newest gate-only (`phoenix_release::pick`). Nothing downloaded is run or changed. `signatures/discord.json` (`phoecord_loader::supported`, compiled in) is what 2.4.22 b had before: it still names 0.1.0.2498, and only the loader's one log line about a differing build reads it. On macOS `[phoenix] no_expiry` (off by default) keeps a build running after Discord's 14 days.
- **No paid code signing.** PhoeCord ships without a publisher certificate, like Vencord's installer (Vencord cites a cost of over 300 € a year); the Mac app is signed with PhoeCord's own certificate (`scripts/package/sign-macos.sh`). Users get a SmartScreen warning on first run; releases carry `SHA256SUMS` from reproducible CI builds and a README note on the warning. Because a proxy `version.dll` next to the client is a pattern antivirus engines watch, the loader is submitted to Microsoft Defender's false-positive portal with each release.

## Localization

The app ships in **English** first; **Russian** is the full translation (ROADMAP 1.7), **Polish** (1.0.8), **Spanish** (1.4.1), **Turkish** (1.5.6) and **Indonesian** are community translations that may be partial. Docs and code comments stay English-only.

- Format: [Fluent](https://projectfluent.org/) (`fluent-bundle`), `.ftl` files per language (`en`, `ru`, `pl`, `es`, `tr`, `id`): `crates/phoecord-i18n/i18n/<lang>/main.ftl` for the app, `crates/phoecord-plugins/i18n/<lang>/<plugin id>.ftl` for the built-in plugins.
- Language choice: `language` in `config.toml`, defaulting to the OS language, falling back to English for any missing key.
- What is translated: CLI output, installer GUI, notifications, the in-client settings tab, slash command descriptions. Log lines stay English.
- Plugins: `Host::t(key, args) -> String` (additive, `API_VERSION` stays 1; the default returns the key) answers from the calling plugin's own bundle in the user's language (`--lang`, `language`, OS language, `en`), then from its English bundle, then with the key. `args` are string values for `{ $name }` placeholders. A WASM package ships `i18n/<lang>.ftl` next to `plugin.toml` (loaded with the package and on every hot reload; WIT `host.t`, no right needed). A built-in plugin ships `crates/phoecord-plugins/i18n/<lang>/<plugin id>.ftl`, one file per plugin, listed in `phoecord_plugins::I18N`. The proxy keeps them in `Shared::strings` (`phoecord_i18n::PluginStrings`). `/phoecord` answers are built while the `commands` plugin runs, so their keys live in `commands.ftl`.
- `scripts/check_i18n.py` (in CI) fails when a key of `en` is missing in `ru`; in `pl`, `es`, `tr` and `id` a missing key falls back to English, but every key there must exist in `en` with the same variables.

---

## Security model

- A local CA per install, name-constrained to Discord's domains; the key never leaves the computer ([`SECURITY.md`](../SECURITY.md)).
- The proxy is loopback-only; only hosts on `intercept` are decrypted.
- WASM plugins run in a sandbox with explicit rights in the manifest; native plugins are only the built-in ones: PhoeCord loads no other native code as a plugin.
- The loader loads the real system DLL only by full path from `System32`, so it never becomes a DLL hijacking point itself.
- No telemetry; `NoTrack`, `GlobalBadges`, `StickerServerIcons`, `FixCodeblockGap` and `ValidReply` are on by default. What PhoeCord contacts on its own, beside what plugins you turn on ask for:
  - **GitHub, for updates**: at most once an hour `api.github.com` (the release list), then the release files; `[update] auto = false` turns it off (2.4.5, Q5).
  - **Discord, for Phoenix builds**: `discord.com/api/updates/…/manifests/latest`, when the app's Install tab shows Phoenix and, on Windows, at a launch of a Phoenix that PhoeCord installed; a newer build comes from Discord's download hosts (2.4.31).
  - **GitHub, for PhoeCord's badges**: `badges.json` of `phoecord/phoecord-badges` from `raw.githubusercontent.com`, once an hour while GlobalBadges is on. The whole list is downloaded and matched on the computer.
  - **GitHub, for the plugin catalog**: `plugins.json` of `phoecord/phoecord-plugins` from `raw.githubusercontent.com`, and the lists of the sources the user added (`[catalog] sources` in `config.toml`), when the catalog is opened or something installed from a list is shown. The mark beside an installed package (`.catalog.json`) holds its version, hash, source link (none for the common catalog) and whether the version was checked; updates come only from that source.
  - **For PhoeCord on Android**: the page `phoecord.dev/android` loads Discord's own files through a worker of mine, from a tracker I do not run, and checks Discord's signature on each.
  - **For the experimental bypass** ([`BYPASS.md`](BYPASS.md)), only while it is on: Discord's own hosts to check them; when they all fail, `www.msftconnecttest.com`, `www.gstatic.com` and `discordstatus.com`; when a check fails or the network's DNS lies about Discord, a DNS-over-HTTPS resolver (Cloudflare, Google or AdGuard) for Discord's names.

  Each sees the user's IP address and nothing about the account.
