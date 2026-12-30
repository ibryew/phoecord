//! The worker's steps shared by Windows and Linux (task 3.4.4): what `entry` (Windows) and
//! `linux::entry` both run once they know the image's base. Each step takes the base and a
//! located plan, so it reads nothing OS-specific itself.

use crate::{ipc::Msg, log::Logger, pipe};
use std::time::Duration;

/// A launch on the proxy transport (task 2.4.28; Linux 3.4.4): the gateway inflate hook goes in read-only, and
/// the loader's own observer engine ([`crate::start::observer_engine_from`]) is handed each
/// dispatch the client decodes, so the UI parts fed by plugin state have data on a build where the
/// in-process transport cannot start. Nothing is changed, dropped, sent, written or notified: the
/// proxy keeps the wire. No `send` or `poll` detour, never marks the build failed, and never runs
/// when the in-process transport started (the caller only gets here for a launch that did not
/// choose it).
pub fn install_gateway_observer(log: &Logger, found: &crate::hooks::found::HookPlan, base: usize) {
    let inflate = found
        .inflate
        .as_ref()
        .map(|f| f.rva)
        .map_err(ToString::to_string);
    install_gateway_observer_at(log, inflate, base);
}

/// [`install_gateway_observer`] with the inflate hook's offset already taken from the plan: also
/// the launch that chose the in-process transport but could not start it, where nothing was
/// hooked and the plan went to the transport (P.57: the names model needs the gateway).
pub fn install_gateway_observer_at(log: &Logger, inflate: Result<u32, String>, base: usize) {
    {
        let off = |why: &str| log.log(&format!("gateway observer: off ({why})"));
        let inflate = match inflate {
            Ok(rva) => rva,
            Err(e) => return off(&e),
        };
        let paths = phoecord_transport::config::Paths::resolve();
        let out: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let engine = crate::start::observer_engine_from(&paths, &*out);
        let Ok(mut set) = crate::hook::global().lock() else {
            return off("hook set poisoned");
        };
        let sink = crate::observer::ObserverSink::with_config(
            engine.clone(),
            paths.config.clone(),
            out.clone(),
        );
        // SAFETY: `base + inflate` is the unique match of the `gateway_inflate` locator inside
        // this image.
        let installed = set.install_new(|set| unsafe {
            crate::hooks::gateway_recv::prepare_read_only(
                set,
                base + inflate as usize,
                Box::new(sink),
                out,
            )
        });
        match installed {
            Ok(()) => {
                learn_account(engine.clone());
                crate::names_fetch::start();
                crate::start::set_observer(engine);
                log.log(
                    "gateway observer: read-only gateway inflate hook installed; the loader's plugins see dispatches, the proxy keeps the wire",
                );
            }
            Err(e) => off(&e.to_string()),
        }
    }
}

/// Gives the observer what the proxy knows of the accounts: the launch's `READY`s can pass before
/// the read-only hook is in (the locators of a new build take a while), and without the ids no
/// voice state is known to be this account's and two accounts look like one. It never replaces an
/// id the observer's own `READY` set.
fn learn_account(engine: std::sync::Arc<phoecord_transport::Engine>) {
    let spawned = std::thread::Builder::new()
        .name("phoecord-account".into())
        .spawn(move || {
            let mut said = false;
            loop {
                let answer = pipe::current_pipe_name()
                    .and_then(|name| pipe::request(&name, &Msg::AccountGet { id: 1 }));
                let (found, several) = answer.map_or((false, false), |m| take_account(&engine, &m));
                if found && !said {
                    said = true;
                    Logger::from_env().log("gateway observer: account id from the proxy");
                }
                // Often until it is known and while several accounts take turns, else now and
                // then: another account may log in.
                let wait = match (found, several) {
                    (false, _) | (_, true) => 2,
                    _ => 10,
                };
                std::thread::sleep(Duration::from_secs(wait));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("gateway observer: no account thread ({e})"));
    }
}

/// Puts an `account.value` into the observer's account: whether it named one, and whether there
/// are several.
fn take_account(engine: &phoecord_transport::Engine, answer: &Msg) -> (bool, bool) {
    let Msg::AccountValue {
        user_id,
        accounts,
        shown,
        first,
        ..
    } = answer
    else {
        return (false, false);
    };
    let Ok(mut account) = engine.shared.account.lock() else {
        return (false, false);
    };
    account.told(&phoecord_transport::account::Told {
        accounts: accounts.clone(),
        shown: *shown,
        first: *first,
    });
    // Only fills a gap: the client's own `READY` (the observer) names the active account, and the
    // proxy's last one may be another account's (the switcher) or another connection's.
    if let Some(id) = *user_id {
        account.user_id.get_or_insert(id);
    }
    (user_id.is_some(), account.known_ids.len() > 1)
}

/// The overlay (2.3.21): registered when the functions it wraps with are found. Its language is
/// read once; a missing or unreadable config leaves the system's, else English.
pub fn overlay_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::overlay;
    use phoecord_transport::config::{Config, Paths};
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("overlay: off ({e})"));
            return;
        }
    };
    // Styled cards need the style functions and their layout; without them the cards are lines.
    let styling = scan
        .element_styling()
        .ok()
        .filter(|_| scan.element_layout().is_ok());
    // The cards are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("overlay: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    let builders = match styling {
        // SAFETY: as above, and the style's layout was located in this image.
        Some(styling) => unsafe {
            builders
                .with_styling(crate::hooks::element::Styling::at(
                    base + styling.rva as usize,
                    base + styling.target.interactivity_rva as usize,
                    base + styling.target.default_style_rva as usize,
                    base + styling.target.alloc_rva as usize,
                ))
                .with_layout()
        },
        None => builders,
    };
    // The toasts' icons; without them a toast is its text.
    let builders = match located_icons(base) {
        Ok(icons) => builders.with_icons(icons),
        Err(_) => builders,
    };
    // The element rules' hover boxes, `::before` and `::after` and font files are made with them.
    #[cfg(native_hooks)]
    crate::hooks::element_rules::layout::set_builders(builders);
    let paths = Paths::resolve();
    let config = Config::load(&paths.config).unwrap_or_default();
    // Start after builders are installed so `hand_over` can allocate font lists,
    // and only when FontLoader is on: the feed is the proxy subscription for it.
    // Enabling it later goes through `fonts_feed::start_if_enabled` (observer refresh).
    #[cfg(native_hooks)]
    if config.is_enabled(phoecord_transport::fonts::FONT_PLUGIN_ID) {
        crate::hooks::fonts_feed::start();
    }
    let lang = crate::ui::settings::language(&config);
    // PhoeCord's own updates, told as toasts (2.4.5, 2026-12-11).
    crate::ui::update_notice::watch(
        paths.data,
        paths.config,
        overlay::shared(),
        phoecord_i18n::Localizer::new(&lang),
        |line: &str| Logger::from_env().log(line),
    );
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own, and the client is only given to the
    // view-render wrap, on the root view's render.
    let mut client =
        unsafe { overlay::WrapClient::new(builders, crate::hooks::ProcessMemory, out) };
    match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => {
            client = unsafe {
                client.with_frames(crate::hooks::frames::Frames::at(
                    base + found.rva as usize,
                    base + found.target.notify_rva as usize,
                    found.target.callbacks,
                ))
            }
        }
        Err(e) => log.log(&format!(
            "overlay: no frame requests ({e}); toasts and a reloaded theme wait for a redraw"
        )),
    }
    overlay::add(
        hooks,
        overlay::shared(),
        phoecord_i18n::Localizer::new(&lang),
        client,
    );
}

/// The built-in plugins that put a button under Home in the server list (`MenuKind::ServerList`,
/// 2.4.24): the rail is wrapped only while one is on at start.
#[cfg(target_arch = "x86_64")]
const RAIL_PLUGINS: &[&str] = &[
    "custom_rpc",
    "read_all_notifications_button",
    "server_list_indicators",
];

/// Whether a plugin that wants buttons in the server list is on at start.
#[cfg(target_arch = "x86_64")]
pub fn rail_wanted() -> bool {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    RAIL_PLUGINS.iter().any(|id| config.is_enabled(id))
        || crate::hooks::server_row::configured(&config).is_some()
        || crate::hooks::folder_column::configured(&config).is_some()
}

/// The plugin buttons under Home in the server list (2.4.24): the two detours of
/// [`crate::hooks::server_list`], prepared in `set` (installed with the view wraps). Needs the
/// rail's functions, the element functions (with their layout, to style) and the click functions.
/// Returns whether it is prepared.
#[cfg(target_arch = "x86_64")]
pub fn rail_surface(
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) -> bool {
    use crate::hooks::server_list;
    let rail = match scan.structural.map(|s| &s.targets.rail) {
        Some(Ok(rail)) => *rail,
        Some(Err(e)) => {
            log.log(&format!("server list: off ({e})"));
            return false;
        }
        None => {
            log.log("server list: off (no structural locators)");
            return false;
        }
    };
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("server list: off ({e})"));
            return false;
        }
    };
    let (text, styling, clicks) = match (
        scan.element_text(),
        scan.element_styling()
            .and_then(|styling| Ok((styling, scan.element_layout()?))),
        scan.element_clicks(),
    ) {
        (Ok(text), Ok((styling, _)), Ok(clicks)) => (text, styling, clicks),
        (a, b, c) => {
            let why = a
                .err()
                .or(b.err())
                .or(c.err())
                .map_or_else(String::new, |e| e.to_string());
            log.log(&format!("server list: off ({why})"));
            return false;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let builders = match located_icons(base) {
        Ok(icons) => builders.with_icons(icons),
        Err(_) => builders, // Read All still has its double checkmark in text.
    };
    // SAFETY: as above.
    let frames = scan.frame_requests().ok().map(|found| unsafe {
        crate::hooks::frames::Frames::at(
            base + found.rva as usize,
            base + found.target.notify_rva as usize,
            found.target.callbacks,
        )
    });
    // ServerListIndicators' button shows its counts instead of its label.
    let counts = phoecord_plugins::server_list_indicators::shared_text();
    let texts: server_list::Texts = Box::new(move |plugin, entry| {
        (plugin == "server_list_indicators"
            && entry == phoecord_plugins::server_list_indicators::BUTTON)
            .then(|| counts.lock().map(|t| t.clone()).unwrap_or_default())
    });
    let tucked: server_list::Tucked = Box::new(|| {
        use phoecord_transport::config::{Config, Paths};
        let config = Config::load(&Paths::resolve().config).unwrap_or_default();
        plugin_flag(&config, "read_all_notifications_button", "tucked", true)
    });
    let menu = std::sync::Arc::new(LazyMenu);
    let buttons = server_list::RailButtons::with(Some(menu), texts, tucked);
    let state = server_list::ListState {
        field: rail.field,
        borrow: rail.borrow,
        remeasure: base + rail.remeasure,
    };
    let before = set.len();
    // SAFETY: each address is the structural locator's match for that function in this image.
    let prepared = unsafe {
        server_list::prepare(
            set,
            base + rail.item,
            base + rail.render,
            crate::hooks::ProcessMemory,
            builders,
            buttons.clone(),
            state,
            frames,
        )
    };
    // Never leave an entry detour without its render partner (or its trampoline) in a
    // set that the other UI hooks are about to install.
    if let Err(e) = prepared {
        let _ = set.roll_back(before);
        log.log(&format!("server list: off ({e})"));
        return false;
    }
    if !buttons.route() || !buttons.start() {
        let _ = set.roll_back(before);
        log.log("server list: off (could not route or refresh the buttons)");
        return false;
    }
    server_row_surface(set, scan, base, builders, log);
    folder_column_surface(set, scan, base, builders, log);
    true
}

/// The server list as a row (HorizontalServerList): its own detours, prepared in `set` after the
/// list's, on which it rests. Without any of them the list stays at the left.
#[cfg(target_arch = "x86_64")]
fn server_row_surface(
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    builders: crate::hooks::element::Builders,
    log: &Logger,
) {
    use crate::hooks::server_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(bottom) = server_row::configured(&config) else {
        return;
    };
    if crate::hooks::skip::skipped("server_row") {
        return log.log("server row: off (skipped)");
    }
    let targets = match scan.structural.map(|s| &s.targets) {
        Some(targets) => targets,
        None => return log.log("server row: off (no structural locators)"),
    };
    let mut row = match &targets.server_row {
        Ok(row) => row.clone(),
        Err(e) => return log.log(&format!("server row: off ({e})")),
    };
    if !targets
        .rail
        .as_ref()
        .is_ok_and(|_| builders.styling.is_some())
    {
        return log.log("server row: off (no style functions)");
    }
    if row.area_node {
        match crate::structural::layouts().and_then(|l| l.member_nodes.as_ref().ok()?.style) {
            Some(style_mut) => server_row::set_style_mut(base + style_mut),
            None => {
                return log
                    .log("server row: off (an open folder is a node, and no node style is found)");
            }
        }
    }
    row.folders.contains += base;
    row.area += base;
    row.transition += base;
    row.width.func += base;
    row.width.boxes += base;
    row.width.boxed += base;
    row.width.beside.iter_mut().for_each(|at| *at += base);
    let tooltips = match &targets.rail_tooltips {
        Ok(found) => found
            .iter()
            .map(|tip| phoecord_sigs::locate::server_row::Tooltip {
                entry: tip.entry + base,
                ..*tip
            })
            .collect(),
        Err(e) => {
            log.log(&format!(
                "server row: tooltips open over the next servers ({e})"
            ));
            Vec::new()
        }
    };
    let before = set.len();
    // SAFETY: each address is the structural locators' match for that function in this image.
    if let Err(e) = unsafe { server_row::prepare(set, &row, &tooltips, builders, bottom) } {
        let _ = set.roll_back(before);
        server_row::not_prepared();
        return log.log(&format!("server row: off ({e})"));
    }
    if row.area_node
        && let Err(e) = folder_parts(&row, base)
    {
        log.log(&format!(
            "server row: an open folder's servers stand in a column ({e})"
        ));
    }
    if row.area_node
        && let Err(e) = entry_parts(&row, base)
    {
        log.log(&format!(
            "server row: the entries keep the list's sizes, an open folder lies over the next ones ({e})"
        ));
    }
}

/// Has the calls that finish the list's entries go through PhoeCord, where they are nodes.
#[cfg(target_arch = "x86_64")]
fn entry_parts(list: &phoecord_sigs::targets::ServerRow, base: usize) -> Result<(), String> {
    let parts = list.entries.as_ref().map_err(Clone::clone)?;
    let parts = phoecord_sigs::locate::server_row::EntryParts {
        into_any: parts.into_any + base,
        line: parts.line + base,
        entry: parts.entry + base,
    };
    // SAFETY: each address is the structural locators' match in this image.
    unsafe { crate::hooks::folder_nodes::prepare_entries(&parts) }
}

/// Has the calls that put an open folder of nodes together go through PhoeCord
/// ([`crate::hooks::folder_nodes`]), for the row or for BetterFolders' column.
#[cfg(target_arch = "x86_64")]
fn folder_parts(list: &phoecord_sigs::targets::ServerRow, base: usize) -> Result<(), String> {
    let parts = list.parts.as_ref().map_err(Clone::clone)?;
    let parts = phoecord_sigs::locate::server_row::FolderParts {
        child_node: parts.child_node + base,
        backdrop: parts.backdrop + base,
        tile: parts.tile + base,
        servers: parts.servers + base,
        list: parts.list + base,
    };
    // SAFETY: each address is the structural locators' match in this image.
    unsafe { crate::hooks::folder_nodes::prepare(&parts) }
}

/// An open folder's own column beside the server list (BetterFolders), and its settings that open
/// and close folders: prepared in `set` after the list's detours, on which both rest. Without the
/// column's own a folder opens in the list; without the folder's click only those settings do
/// nothing.
#[cfg(target_arch = "x86_64")]
fn folder_column_surface(
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    builders: crate::hooks::element::Builders,
    log: &Logger,
) {
    use crate::hooks::folder_column::{self, PLUGIN, Rules};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(settings) = folder_column::configured(&config) else {
        return;
    };
    if crate::hooks::skip::skipped(PLUGIN) {
        return log.log(&format!("{PLUGIN}: off (skipped)"));
    }
    let Some(targets) = scan.structural.map(|s| &s.targets) else {
        return log.log(&format!("{PLUGIN}: off (no structural locators)"));
    };
    let mut list = match &targets.server_row {
        Ok(list) => list.clone(),
        Err(e) => return log.log(&format!("{PLUGIN}: off ({e})")),
    };
    list.folders.contains += base;
    list.area += base;
    list.transition += base;
    if list.area_node && !crate::hooks::server_row::has_style_mut() {
        match crate::structural::layouts().and_then(|l| l.member_nodes.as_ref().ok()?.style) {
            Some(style_mut) => crate::hooks::server_row::set_style_mut(base + style_mut),
            None => {
                return log.log(&format!(
                    "{PLUGIN}: off (an open folder is a node, and no node style is found)"
                ));
            }
        }
    }
    let in_row = crate::hooks::server_row::configured(&config).is_some();
    if in_row && settings.sidebar {
        log.log(&format!(
            "{PLUGIN}: no column, HorizontalServerList shows an open folder's servers beside it"
        ));
    }
    if in_row && settings.server_columns > 1 {
        log.log(&format!(
            "{PLUGIN}: the server list stays one row, HorizontalServerList has it"
        ));
    }
    let rules = match (&targets.folder_switch, &targets.open_server) {
        (Ok(switch), Ok(open)) => Some(Rules {
            switch: phoecord_sigs::locate::folder_switch::FolderSwitch {
                toggle: switch.toggle + base,
                ..*switch
            },
            open_server: open.field,
        }),
        (Err(e), _) | (_, Err(e)) => {
            if settings.has_rules() {
                log.log(&format!(
                    "{PLUGIN}: folders do not open and close by themselves ({e})"
                ));
            }
            None
        }
    };
    let wanted = settings.sidebar || settings.server_columns > 1;
    let mut column = wanted && !in_row && builders.styling.is_some();
    if column
        && list.area_node
        && let Err(e) = folder_parts(&list, base)
    {
        column = false;
        log.log(&format!(
            "{PLUGIN}: no column, folders open in the list ({e})"
        ));
    }
    let before = set.len();
    // SAFETY: each address is the structural locators' match for that function in this image.
    if let Err(e) = unsafe { folder_column::prepare(set, &list, rules, builders, settings, column) }
    {
        let _ = set.roll_back(before);
        log.log(&format!("{PLUGIN}: off ({e})"));
    }
}

/// The parts of plugins that are off on a Linux client ([`phoecord_transport::parts::REQUIRES`]):
/// the hooks only the Windows loader puts (the marks of the 2.0.x member list; ImageZoom's wheel and
/// lens in the viewer, which are Win32's: only its kept zoom works here), what the view layout of the
/// build does not know (`member`, `profile`) and the views in `failed`.
pub fn linux_parts_off(member: bool, profile: bool, failed: &[&str]) -> Vec<String> {
    use phoecord_transport::parts;
    let mut off = vec![parts::MEMBER_NODES, parts::IMAGE_VIEWER];
    if !member {
        off.push(parts::MEMBER_ROW);
    }
    if !profile {
        off.push(parts::PROFILE_USER);
    }
    off.extend(failed);
    off.into_iter()
        .map(str::to_owned)
        .chain(parts::runtime_off())
        .collect()
}

/// The view wraps checked on Linux (3.4.4), on the root view's render: the overlay (toasts,
/// PhoeCord's notices) for now, prepared in `set` (active once it is installed). Returns the
/// views prepared. Each view stands alone: one whose render is not located, or whose prologue the
/// detour refuses, stays off.
pub fn prepare_linux_views(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Vec<&'static str> {
    use crate::hooks::view_wrap::{self, ViewHooks};
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    prepare_linux_panel_stack(set, scan, base, log);
    let mut hooks = ViewHooks::new();
    // Before the overlay and the modals: the picture is the innermost layer.
    background_surface(&mut hooks, scan, base, log);
    overlay_surface(&mut hooks, scan, base, log);
    // The plugins' windows (ViewIcons' image window, the settings pages' plugin windows): on the
    // root view with the overlay; they come from the proxy over the socket (3.4.4).
    modal_surface(&mut hooks, scan, base, log);
    // Stage 4 (3.4.4): the profile's sections, the avatar and banner clicks, the role pills
    // button; each registers only when its plugins are on and its functions are found, and says
    // why when it is off. The view layout of this build first, as on Windows: the profile reads
    // the viewed user's id at its offset (else at 0.1.0.2208's, where 2.0.x holds none).
    let views = crate::hooks::view_layout::for_build(Some(scan.build));
    match views {
        Some(layout) if layout.profile_known() => {
            crate::hooks::view_layout::set_current(layout);
            log.log(&format!(
                "view layout: build {} (profile user at {:#x})",
                scan.build, layout.profile_user
            ));
            profile_surface(&mut hooks, scan, base, log);
        }
        other => {
            if let Some(layout) = other {
                crate::hooks::view_layout::set_current(layout);
            }
            log.log(
                "view wrap: profile off (the viewed user's offset is not known on this build); \
                 probing its state instead (`profile probe` lines)",
            );
            let out: crate::hooks::guard::LogFn =
                std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
            hooks.add(
                crate::found::View::Profile,
                crate::hooks::profile_probe::ProfileProbe::new(crate::hooks::ProcessMemory, out),
            );
        }
    }
    // Stage 5 (3.4.4): the plugins' surfaces in the chat, the lists and the window, as on
    // Windows; each registers only when its plugins are on and its functions are found.
    // Which message a row draws: the reference mod `MessageRow::render` as the structural locators
    // decoded it for this ISA (its window and app arguments are System V's here); the row wrap
    // goes on that render, as on Windows (`RowView`'s, found by type name, does not hold the
    // message id). Without it the rows draw no marks and MessageLogger writes into the text.
    let row = crate::hooks::message_row::configure(
        Some(scan.build),
        crate::structural::layouts().map(|l| l.message_row.clone()),
    );
    match &row {
        crate::hooks::message_row::RowTarget::Structural(layout) => {
            view_wrap::set_args(crate::found::View::MessageRow, layout.window, layout.app);
            log.log(&format!(
                "message rows: the reference mod MessageRow render at {:#x} (message id +{:#x}, window arg {}, app arg {})",
                layout.render, layout.id, layout.window, layout.app
            ));
        }
        crate::hooks::message_row::RowTarget::RowView => {}
        crate::hooks::message_row::RowTarget::Off(why) => log.log(&format!(
            "message rows: off (no row's message id on this build: {why}); MessageLogger writes into the text"
        )),
    }
    message_row_surface(&mut hooks, scan, base, log);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    prepare_linux_body_tint(log, set, base);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    prepare_linux_pending_delete(log, set, base);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    prepare_linux_stream_codecs(log, set, base);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    prepare_linux_sounds(log, set, base);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let member_header = prepare_linux_member_header(log, set, base);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        dm_name_surface(scan, base, log);
        image_zoom_surface(&mut hooks, Some(scan.build), Ok(()), log);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    prepare_linux_chat_and_menus(log, set, scan, base);
    message_click_surface(&mut hooks, scan, base, log);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if crate::hooks::message_command::shared().is_configured()
        && !crate::hooks::skip::skipped("message_selection")
        && let Some(listener) = crate::structural::current()
            .and_then(|s| s.targets.pane_commands.as_ref().ok()?.selection_down)
    {
        // SAFETY: the optional mouse-down listener was located for this mapped image.
        match unsafe { crate::hooks::message_click::selection::prepare(set, base + listener) } {
            Ok(()) => log.log("message row clicks: prepared word selection handling"),
            Err(e) => log.log(&format!(
                "message row clicks: keeping native word selection ({e})"
            )),
        }
    }
    if views.is_some_and(|l| l.member_known()) {
        member_row_surface(&mut hooks, scan, base, log);
        name_icons_surface(&mut hooks, scan, base, log);
    } else {
        log.log("view wrap: member rows off (no member row view on this build; 2.0.x: see `member nodes`)");
    }
    voice_row_surface(&mut hooks, scan, base, log);
    member_count_surface(&mut hooks, scan, base, log);
    dm_pin_surface(&mut hooks, scan, base, log);
    chat_bar_surface(&mut hooks, scan, base, log);
    character_counter_surface(&mut hooks, scan, base, log);
    draft_surface(&mut hooks, log);
    typing_surface(&mut hooks, scan, base, log);
    typing_row_surface(&mut hooks, scan, base, log);
    streamer_mode_surface(&mut hooks, scan, base, log);
    title_bar_surface(&mut hooks, scan, base, log);
    // The account panel's quick toggles and the toolbox build PhoeCord's switch rows with the
    // settings page's functions.
    #[cfg(target_os = "linux")]
    {
        account_surface(&mut hooks, scan, structural_settings_page(), base, log);
        toolbox_surface(&mut hooks, scan, structural_settings_page(), base, log);
    }
    call_timer_surface(&mut hooks, scan, base, log);
    #[cfg(target_arch = "x86_64")]
    account_profile_surface(&mut hooks, scan, base, log);
    #[cfg(target_arch = "x86_64")]
    shown_account_surface(&mut hooks, log);
    gif_provider_surface(&mut hooks, scan, base, log);
    spotify_player_surface(&mut hooks, scan, base, log);
    panel_buttons_surface(&mut hooks, scan, base, log);
    avatar_surface(&mut hooks, scan, base, log);
    radial_status_surface(&mut hooks, Some(&mut *set), scan, base, log);
    role_button_surface(&mut hooks, scan, base, log);
    role_dots_surface(&mut hooks, scan, base, log);
    media_buttons_surface(&mut hooks, scan, base, log);
    quest_card_surface(&mut hooks, scan, base, log);
    // SAFETY: `scan` and `base` describe this running ELF image.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let hover_bar = unsafe { crate::hooks::toolbar::prepare(log, set, scan, base) };
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    let (hover_bar, member_header) = (false, false);
    let skip = std::env::var(crate::hooks::skip::VAR).unwrap_or_default();
    if !skip.is_empty() {
        log.log(&format!("{}: leaving out {skip}", crate::hooks::skip::VAR));
    }
    hooks.skip(|view| crate::hooks::skip::names(&skip, view.signature()));
    // For the plugin list, as on Windows: which plugins are on with a part off here (#1154).
    let tell_parts = |failed: &[&str]| {
        use phoecord_transport::{config::Paths, parts};
        let off = linux_parts_off(
            views.is_some_and(|l| l.member_known()),
            views.is_some_and(|l| l.profile_known()),
            failed,
        );
        let status = parts::Status::new(scan.build.to_string(), off);
        parts::write(&Paths::resolve().data, &status);
        parts::set_current(status);
    };
    if hooks.is_empty() && !hover_bar && !member_header {
        log.log("view wrap: off (no surface on this build)");
        tell_parts(&[]);
        return Vec::new();
    }
    let locate = |view| match (&row, view) {
        (
            crate::hooks::message_row::RowTarget::Structural(layout),
            crate::found::View::MessageRow,
        ) if layout.render < scan.image_len as usize => Ok(base + layout.render),
        _ => scan
            .view_render(view)
            .map(|found| base + found.rva as usize)
            .map_err(|e| e.to_string()),
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: each address is the unique match of that view's render locator in this image.
    let results = unsafe { view_wrap::prepare(set, hooks, locate, &hook_log) };
    let mut on = Vec::new();
    let mut failed = Vec::new();
    if hover_bar {
        on.push("hover_bar");
    }
    if member_header {
        on.push("member_header");
    }
    for (view, result) in results {
        match result {
            Ok(()) => on.push(view.signature()),
            Err(e) => {
                log.log(&format!("view wrap: {} off ({e})", view.signature()));
                failed.push(view.signature());
            }
        }
    }
    tell_parts(&failed);
    on
}

/// macOS: the message row hooks on the reference mod `MessageRow::render` (2.0.x). The layout counts the
/// arguments without the return slot, which arm64 passes in `x8`, and the wrap counts it, so its
/// window and app are one further. The render's RVA when the hooks went in.
#[cfg(target_os = "macos")]
fn mac_message_rows(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) -> Option<usize> {
    use crate::hooks::message_row::{self, RowTarget};
    let row = message_row::configure(
        Some(scan.build),
        crate::structural::layouts().map(|l| l.message_row.clone()),
    );
    let layout = match row {
        RowTarget::Structural(layout) if layout.render < scan.image_len as usize => layout,
        other => {
            log.log(&format!("message rows: off ({other:?})"));
            return None;
        }
    };
    crate::hooks::view_wrap::set_args(
        crate::found::View::MessageRow,
        layout.window + 1,
        layout.app + 1,
    );
    log.log(&format!(
        "message rows: the reference mod MessageRow render at {:#x} (message id +{:#x})",
        layout.render, layout.id
    ));
    message_row_surface(hooks, scan, base, log);
    // After it, so that the click takes the row as that surface left it.
    message_click_surface(hooks, scan, base, log);
    Some(layout.render)
}

/// macOS: [`typing_surface`], held back until it has run on a Mac, where the typing view's render is
/// found (Stable 2.0.102170; Canary 2.0.102275 has none that `phoecord sigs` finds).
#[cfg(target_os = "macos")]
fn mac_typing_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    if let Some(why) = crate::hooks::skip::not_run_on_mac("typing_tweaks") {
        return log.log(&format!("typing line: off ({why})"));
    }
    if let Err(e) = scan.view_render(crate::found::View::Typing) {
        return log.log(&format!("typing line: off ({e})"));
    }
    if !crate::hooks::view_layout::set_typing_shift() {
        return log.log("typing line: off (the typing view's fields are not known on this build)");
    }
    typing_surface(hooks, scan, base, log);
}

/// macOS: the panel stack hooks go into the set [`prepare_macos_views`] fills, which its caller
/// installs. Only when the call time is switched on (the one thing drawn there on macOS).
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn prepare_mac_panel_stack(
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use phoecord_transport::config::{Config, Paths};
    use std::sync::atomic::Ordering;
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if crate::ui::call_timer::wanted(&config).is_none() {
        return;
    }
    if crate::hooks::skip::skipped("call_timer_stack") {
        PANEL_STACK.store(2, Ordering::Release);
        return;
    }
    if let Some(why) = crate::hooks::skip::not_run_on_mac("call_timer_stack") {
        log.log(&format!("panel stack: off ({why})"));
        PANEL_STACK.store(2, Ordering::Release);
        return;
    }
    let placed = scan
        .user_panel()
        .map_err(|e| e.to_string())
        .and_then(|found| {
            // SAFETY: both addresses are the unique matches of their locators in this image.
            unsafe {
                crate::hooks::user_stack::prepare(
                    set,
                    base + found.rva as usize,
                    found.target.wrap_rva.map(|wrap| base + wrap as usize),
                )
            }
            .map_err(|e| e.to_string())
        });
    match placed {
        Ok(()) => {
            log.log("panel stack: prepared");
            PANEL_STACK.store(3, Ordering::Release);
        }
        Err(e) => {
            log.log(&format!("panel stack: no hook ({e})"));
            PANEL_STACK.store(2, Ordering::Release);
        }
    }
}

/// The view wraps on macOS (P.89), prepared in `set`: the surfaces whose client functions are all
/// reached the arm64 way so far. The overlay (PhoeCord's toasts) for now; the others need the
/// element styling, frame requests or call shapes not read on arm64 yet, and are added as they
/// are. Returns the views prepared.
#[cfg(target_os = "macos")]
pub fn prepare_macos_views(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Vec<&'static str> {
    use crate::hooks::view_wrap::{self, ViewHooks};
    let mut hooks = ViewHooks::new();
    // Before the overlay: the picture is the innermost layer.
    background_surface(&mut hooks, scan, base, log);
    overlay_surface(&mut hooks, scan, base, log);
    // The plugins' windows, which come from the proxy over the socket: drawn on the root view.
    modal_surface(&mut hooks, scan, base, log);
    let row = mac_message_rows(&mut hooks, scan, base, log);
    member_count_surface(&mut hooks, scan, base, log);
    chat_bar_surface(&mut hooks, scan, base, log);
    // After the chat bar, which takes the count into its own row.
    mac_character_counter_surface(&mut hooks, scan, base, log);
    // The roles section's builder on arm64 reads eight register arguments and six stack words
    // (the window the last, the app before it), so it goes through the wide stubs.
    view_wrap::set_args(crate::found::View::ProfileRoles, 14, 13);
    // The profile's user id sits at the same place in the view on every ISA (a Rust struct's
    // layout does not depend on it); 2.0.101321's is read live on Windows.
    let version = scan.build.split('+').next().unwrap_or(scan.build);
    let layout = crate::hooks::view_layout::for_build(Some(version))
        .filter(|layout| layout.profile_known())
        // 2.0.101321's viewed user id is read live on Windows; the others the probe finds.
        .or_else(|| {
            (version == "2.0.101321").then_some(crate::hooks::view_layout::ViewLayout {
                profile_user: 0x718,
                member_user: 0,
                member_element: 0,
                typing_shift: Some(0),
            })
        });
    match layout {
        Some(layout) => {
            crate::hooks::view_layout::set_current(layout);
            log.log(&format!(
                "view layout: build {} (profile user at {:#x})",
                scan.build, layout.profile_user
            ));
            // The places of the window and the app above are 2.0.101321's. The builder found on
            // 2.0.102170 and later takes 12 arguments after the return slot, not 14, so those
            // places are past its own there.
            if version == "2.0.101321" {
                role_dots_surface(&mut hooks, scan, base, log);
            } else {
                log.log(
                    "role dots: off (the roles builder's arguments are not read on this build)",
                );
            }
        }
        _ => log.log("role dots: off (the viewed user's offset is not known on this build)"),
    }
    #[cfg(target_arch = "aarch64")]
    prepare_mac_panel_stack(set, scan, base, log);
    title_bar_surface(&mut hooks, scan, base, log);
    // The quick toggles are the settings page's switch rows: their state and clicks go through
    // the page's host, which asks the proxy for the plugins and writes `config.toml` for it.
    account_surface(&mut hooks, scan, structural_settings_page(), base, log);
    call_timer_surface(&mut hooks, scan, base, log);
    radial_status_surface(&mut hooks, Some(&mut *set), scan, base, log);
    quest_card_surface(&mut hooks, scan, base, log);
    media_buttons_surface(&mut hooks, scan, base, log);
    mac_typing_surface(&mut hooks, scan, base, log);
    // PinDMs' pin or categories' headers, with the order `macos::entry` prepares (#1657). Only
    // where the row's render is found: registered without it, a collapsed category would send
    // its DMs to the end of the list with no header to open it by.
    if lists_on().pin_dms && crate::hooks::skip::not_run_on_mac("pin_dms").is_none() {
        match scan.view_render(crate::found::View::DmRow) {
            Ok(_) => dm_pin_surface(&mut hooks, scan, base, log),
            Err(e) => log.log(&format!("pin_dms: headers and pins on DM rows off ({e})")),
        }
    }
    let skip = std::env::var(crate::hooks::skip::VAR).unwrap_or_default();
    hooks.skip(|view| crate::hooks::skip::names(&skip, view.signature()));
    if hooks.is_empty() {
        log.log("view wrap: off (no surface on this build)");
        return Vec::new();
    }
    let locate = |view| match (row, view) {
        (Some(render), crate::found::View::MessageRow) => Ok(base + render),
        _ => scan
            .view_render(view)
            .map(|found| base + found.rva as usize)
            .map_err(|e| e.to_string()),
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: each address is the unique match of that view's render locator in this image; the
    // wrap enters it the arm64 way (`view_wrap`'s `sret_entry` stub).
    let results = unsafe { view_wrap::prepare(set, hooks, locate, &hook_log) };
    let mut on = Vec::new();
    for (view, result) in results {
        match result {
            Ok(()) => on.push(view.signature()),
            Err(e) => log.log(&format!("view wrap: {} off ({e})", view.signature())),
        }
    }
    on
}

/// The structural theme hook (2.4.20): see [`crate::hooks::mana_theme`].
pub fn install_mana_theme(
    log: &Logger,
    base: usize,
    found: &phoecord_sigs::locate::mana_theme::ManaTheme,
    overlay: &phoecord_sigs::Found<phoecord_sigs::targets::OverlayRender>,
    theme: &crate::theme::Theme,
) -> bool {
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log(&format!(
            "{}: off (hook set poisoned)",
            crate::hooks::mana_theme::ID
        ));
        return false;
    };
    let before = set.len();
    let Some(line) = prepare_mana_theme(log, &mut set, base, found, overlay, theme) else {
        return false;
    };
    match set.install_since(before) {
        Ok(()) => {
            log.log(&line);
            true
        }
        Err(e) => {
            log.log(&format!(
                "{}: structural hook not installed ({e})",
                crate::hooks::mana_theme::ID
            ));
            false
        }
    }
}

/// Prepares the structural theme hook in `set` (active once the set is installed); `Some` with
/// the line to log once it is, `None` (logged) when it cannot be prepared.
pub fn prepare_mana_theme(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    base: usize,
    found: &phoecord_sigs::locate::mana_theme::ManaTheme,
    overlay: &phoecord_sigs::Found<phoecord_sigs::targets::OverlayRender>,
    theme: &crate::theme::Theme,
) -> Option<String> {
    use crate::hooks::mana_theme::{ID, Shape, Targets, prepare};
    let abs = |rva: usize| base + rva;
    let overlay = match overlay {
        Ok(o) => Some((abs(o.render), o.args)),
        Err(e) => {
            log.log(&format!(
                "{ID}: no overlay render ({e}); a theme shows only once the client installs its \
                 own (a theme switch), and the live reload waits for one"
            ));
            None
        }
    };
    let targets = Targets {
        set_global: abs(found.set_global),
        global: abs(found.global),
        sync_theme: abs(found.sync_theme),
        sync_pool: abs(found.sync_pool),
        drop_in_place: abs(found.drop_in_place),
        get_mut: abs(found.get_mut),
        overlay,
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let before = set.len();
    // SAFETY: every address is what the structural locators found in this image, the shape read
    // from the same build; `prepare` checks the shape and tests `get_mut` first.
    match unsafe { prepare(set, targets, Shape::of(found), theme, hook_log) } {
        Ok(unknown) => {
            log_unknown_tokens(log, &unknown);
            Some(format!(
                "{ID}: \"{}\" on set_global {:#x} (size {:#x}, colours {:#x}), applied {}",
                theme.name,
                found.set_global,
                found.size,
                found.colors_size,
                if overlay.is_some() {
                    "at the next overlay render"
                } else {
                    "when the client installs its theme"
                }
            ))
        }
        Err(e) => {
            let _ = set.roll_back(before);
            log.log(&format!("{ID}: structural hook not prepared ({e})"));
            None
        }
    }
}

/// One line naming the theme's colours this build has no slot for (skipped, never guessed).
pub fn log_unknown_tokens(log: &Logger, unknown: &[String]) {
    if !unknown.is_empty() {
        log.log(&format!(
            "{}: {} colour(s) this build has no token for, skipped: {}",
            crate::hooks::mana_theme::ID,
            unknown.len(),
            unknown.join(", ")
        ));
    }
}

/// The live reload of `theme.toml` (2.3.1): a thread of our own polls the file and hands every
/// change to the theme hook, which applies it at the next overlay render (the structural hook,
/// 2.4.20) or the accessor's next call (its fallback). It also watches `config.toml` for
/// ClientTheme's switch and colour (2.4.15), which go with the file's theme. The themes picker
/// polls the same state right after it writes the file ([`crate::theme::RELOAD`]), so the theme
/// just picked is the one its click's frame draws, not the one picked before it. `path` is the file
/// `theme` came from: `theme.toml`, or the theme the schedule had at the start
/// ([`crate::ui::theme_schedule`]), which each poll asks again.
pub fn watch_theme(
    path: std::path::PathBuf,
    config: std::path::PathBuf,
    theme: crate::theme::Theme,
) {
    use crate::hooks::mana_theme::ID;
    use crate::theme::{POLL_INTERVAL, ThemeWatcher};
    use crate::ui::theme_schedule::Schedule;
    use phoecord_transport::config::{Config, Paths};
    use std::sync::{Arc, Mutex, PoisonError};
    let mut watcher = ThemeWatcher::new(&path);
    // The file as `install_theme` just loaded it: only later changes count.
    let _ = watcher.poll();
    let config_seen = file_stamp(&config);
    let read = Config::load(&config).unwrap_or_default();
    let mut state = ThemeState {
        watcher,
        theme,
        quick: crate::theme::quick::Watcher::new(crate::theme::quick::path(&config)),
        looks: crate::theme::looks::Looks::read(&read),
        config,
        config_seen,
        themes: Paths::resolve().data.join("themes"),
        schedule: Schedule::read(&read),
        look: Default::default(),
    };
    let log = Logger::from_env();
    if state.quick.poll(state.looks.quick_css) {
        // The user's own CSS over the theme that is in already.
        show_theme(&state, &log);
    } else {
        crate::ui::theme_hint::note_theme(paints(&state.theme));
        crate::ui::spotify_player::note_theme(&state.theme);
        crate::ui::lists::note_theme(&state.theme);
        // The theme's `[elements]` rules: their hooks go in now, or once the locators ran.
        #[cfg(native_hooks)]
        crate::hooks::element_rules::apply(&state.theme, &log);
    }
    if let Some(pack) = &state.looks.icon_pack {
        show_icons(Some(pack), &log);
    }
    let state = Arc::new(Mutex::new(state));
    let picker = state.clone();
    crate::theme::RELOAD.set(Box::new(move || {
        let mut state = picker.lock().unwrap_or_else(PoisonError::into_inner);
        poll_theme(&mut state, &Logger::from_env());
        drop(state);
        // The settings page draws no overlay render, so the pick goes in now.
        #[cfg(target_os = "macos")]
        crate::hooks::mana_theme::apply_now();
    }));
    let spawned = std::thread::Builder::new()
        .name("phoecord-theme".into())
        .spawn(move || {
            let log = Logger::from_env();
            loop {
                std::thread::sleep(POLL_INTERVAL);
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                poll_theme(&mut state, &log);
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("{ID}: no live reload ({e})"));
    }
    let _ = std::thread::Builder::new()
        .name("phoecord-theme-links".into())
        .spawn(update_linked_themes);
}

/// The themes the user lets update by themselves ([`crate::theme::link`]): each once a day, the
/// first a few minutes after the start. Without such a theme nothing is ever fetched.
fn update_linked_themes() {
    use crate::theme::{fetch, link, user_theme_path};
    use phoecord_transport::config::{Config, Paths};
    use std::time::Duration;
    let paths = Paths::resolve();
    let dir = paths.data.join("themes");
    std::thread::sleep(Duration::from_secs(3 * 60));
    loop {
        for id in link::due(&dir) {
            let log = Logger::from_env();
            // A config that does not read may name a proxy: tomorrow then.
            let config = match paths.config.is_file() {
                true => Config::load(&paths.config),
                false => Ok(Config::default()),
            };
            let Ok(config) = config else {
                log.log(&format!(
                    "theme {id}: not updated (config.toml does not read)"
                ));
                break;
            };
            let get = fetch::via(config.upstream.as_deref());
            match link::update(&dir, &id, &user_theme_path(&paths.config), true, &get) {
                Ok(done) => log.log(&format!("theme {id}: looked for an update: {done:?}")),
                Err(e) => log.log(&format!("theme {id}: no update ({e:?})")),
            }
        }
        std::thread::sleep(Duration::from_secs(60 * 60));
    }
}

/// When a file last changed; `None` when it cannot be read.
fn file_stamp(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// What the live reload keeps between polls: the theme file's watcher, the theme in force
/// (with ClientTheme's tint) and when `config.toml` last changed.
struct ThemeState {
    watcher: crate::theme::ThemeWatcher,
    theme: crate::theme::Theme,
    config: std::path::PathBuf,
    config_seen: Option<std::time::SystemTime>,
    /// The themes folder.
    themes: std::path::PathBuf,
    /// The theme by the time of day, as `config.toml` has it.
    schedule: crate::ui::theme_schedule::Schedule,
    /// How the animated background has the theme look.
    look: crate::backdrop::Look,
    /// The user's own CSS over the theme.
    quick: crate::theme::quick::Watcher,
    /// `[looks]` of `config.toml`.
    looks: crate::theme::looks::Looks,
}

/// Looks at the theme file and `config.toml` once and applies what changed: by the live
/// reload's thread, and by the themes picker on the client's UI thread.
fn poll_theme(state: &mut ThemeState, log: &Logger) {
    use crate::hooks::mana_theme::ID;
    use crate::theme::{Change, Theme};
    use crate::ui::theme_schedule::{Now, Schedule, shown_path};
    let seen = file_stamp(&state.config);
    let config_changed = seen != state.config_seen;
    if config_changed {
        state.config_seen = seen;
        // A file that does not read keeps the schedule there was.
        if let Ok(config) = phoecord_transport::config::Config::load(&state.config) {
            state.schedule = Schedule::read(&config);
            let looks = crate::theme::looks::Looks::read(&config);
            if looks.icon_pack != state.looks.icon_pack {
                show_icons(looks.icon_pack.as_deref(), log);
            }
            state.looks = looks;
        }
        crate::backdrop::read_settings(&state.config);
    }
    let path = shown_path(&state.config, &state.themes, &state.schedule, Now::read());
    if path != state.watcher.path() {
        log.log(&format!("theme schedule: now {}", path.display()));
        state.watcher.follow(path.clone());
    }
    let mut changed = state.quick.poll(state.looks.quick_css);
    match state.watcher.poll() {
        None => {}
        Some(Change::Loaded(Ok((loaded, problems)))) => {
            for p in problems {
                log.log(&format!(
                    "{ID}: {}: {}: {}",
                    path.display(),
                    p.key,
                    p.reason
                ));
            }
            state.theme = Theme {
                tint: state.theme.tint,
                ..loaded
            };
            changed = true;
            log.log(&format!(
                "{ID}: \"{}\" loaded ({} palette colours, {} [remap] entries)",
                state.theme.name,
                state.theme.colors.len(),
                state.theme.remap.len()
            ));
        }
        Some(Change::Loaded(Err(e))) => {
            log.log(&format!(
                "{ID}: {}: {e} (the current theme stays)",
                path.display()
            ));
        }
        Some(Change::Removed) => {
            state.theme = Theme {
                tint: state.theme.tint,
                ..Theme::default()
            };
            changed = true;
            log.log(&format!(
                "{ID}: {} removed: the client's own colours",
                path.display()
            ));
        }
    }
    // ClientTheme's switch and colour live in `config.toml` (2.4.15).
    if config_changed {
        let tint = client_tint(&state.config, log);
        if tint != state.theme.tint {
            state.theme.tint = tint;
            changed = true;
        }
    }
    let look = crate::backdrop::follow(state.theme.background.as_ref());
    if look != state.look {
        state.look = look;
        changed = true;
    }
    if changed {
        show_theme(state, log);
    }
}

/// Puts the icon pack `id` in use, or none; one that does not read leaves the client's icons.
pub fn show_icons(id: Option<&str>, log: &Logger) {
    use crate::theme::icon_packs;
    let dir = icon_packs::folder(&phoecord_transport::config::Paths::resolve().data);
    let pack = id.and_then(|id| match icon_packs::load(&dir, id) {
        Ok(pack) => {
            log.log(&format!(
                "icon pack: {id}, {} icons, {} refused",
                pack.icons.len(),
                pack.refused.len()
            ));
            for (name, why) in pack.refused.iter().take(20) {
                log.log(&format!("icon pack: {name} left out: {why}"));
            }
            Some(pack)
        }
        Err(why) => {
            log.log(&format!("icon pack: {id} is not used ({why:?})"));
            None
        }
    });
    crate::hooks::icon_pack::show(pack.as_ref(), log);
}

/// Puts the theme in force, with the user's own CSS over it, into the client.
fn show_theme(state: &ThemeState, log: &Logger) {
    let (theme, problems) = state.quick.over(&state.theme);
    for p in &problems {
        log.log(&format!("quick.css: line {}: {}", p.line, p.why));
    }
    if crate::theme::quick::note(problems) {
        // The Themes page lists them, should it be open.
        #[cfg(native_hooks)]
        crate::hooks::element_rules::refresh::want_frame();
    }
    crate::ui::theme_hint::note_theme(paints(&theme));
    crate::ui::spotify_player::note_theme(&theme);
    crate::ui::lists::note_theme(&theme);
    // Over the user's CSS too: the panels' veil while something moves behind the client.
    let theme = &crate::backdrop::dress(&theme, state.look);
    #[cfg(native_hooks)]
    crate::hooks::element_rules::apply(theme, log);
    match crate::hooks::mana_theme::set_theme(theme) {
        Some(unknown) => log_unknown_tokens(log, &unknown),
        // Before the structural hook, the palette accessor's detour (Windows only).
        #[cfg(windows)]
        None => {
            crate::hooks::theme::set_theme(theme);
        }
        #[cfg(not(windows))]
        None => {}
    }
    #[cfg(windows)]
    crate::hooks::colour_remap::set_remap(&theme.remap);
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    apply_background(theme, state.look.covers, log);
}

/// The client's field of several lines, for the Quick CSS editor; without it the page shows the
/// text and the file is edited in an editor. `call` as [`crate::hooks::input::Area::of_build`]
/// takes it.
pub fn text_area(log: &Logger, call: &dyn Fn(u32) -> usize) -> Option<crate::hooks::input::Area> {
    // SAFETY: the callers' own address of a located function, as they call the text field's.
    match unsafe { crate::hooks::input::Area::of_build(call) } {
        Ok(area) => Some(area),
        Err(e) => {
            log.log(&format!("settings page: no text area ({e})"));
            None
        }
    }
}

/// Whether `theme` sets any colour of the client's palette (the file's `[colors]`, or
/// ClientTheme's tint): what Discord's own colour theme paints over.
fn paints(theme: &crate::theme::Theme) -> bool {
    !theme.colors.is_empty() || theme.tint.is_some()
}

/// ClientTheme's colour (2.4.15) when the plugin is on: its `color` setting, or Vencord's default
/// when that is not six hex digits (logged).
pub fn client_tint(config: &std::path::Path, log: &Logger) -> Option<crate::theme::tint::Tint> {
    use crate::theme::tint::{DEFAULT_COLOR, Tint};
    use phoecord_plugins::client_theme::PLUGIN_ID;
    use phoecord_transport::config::Config;
    let cfg = Config::load(config).ok()?;
    if !cfg.is_enabled(PLUGIN_ID) {
        return None;
    }
    let text = cfg
        .plugins
        .get(PLUGIN_ID)
        .and_then(|t| t.get("color"))
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_COLOR);
    let tint = Tint::parse(text);
    match tint {
        Some(_) => log.log(&format!("{PLUGIN_ID}: colour {text}")),
        None => log.log(&format!(
            "{PLUGIN_ID}: colour {text:?} is not six hex digits; {DEFAULT_COLOR} instead"
        )),
    }
    tint.or_else(|| Tint::parse(DEFAULT_COLOR))
}

/// The theme on Linux (3.4.4): the structural `ManaTheme` hook only (the palette accessor's AOB
/// and the colour remap are Windows' for now), prepared in `set`. Returns
/// what [`start_linux_theme`] needs once the set is installed.
pub fn prepare_linux_theme(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    base: usize,
) -> Option<LinuxTheme> {
    use crate::hooks::mana_theme::ID;
    use phoecord_transport::config::Paths;
    let paths = Paths::resolve();
    if let Err(e) = crate::ui::themes::seed(&paths.data.join("themes")) {
        log.log(&format!("{ID}: shipped themes not written ({e})"));
    }
    let path = crate::theme::user_theme_path(&paths.config);
    // Shipped themes the user never edited get PhoeCord's newer text.
    crate::ui::themes::refresh_logged(&paths.data.join("themes"), &path, &mut |m| {
        log.log(&format!("{ID}: {m}"))
    });
    // The theme of the hour, when the schedule is on.
    let path = crate::ui::theme_schedule::path_at_start(
        &paths.config,
        &paths.data.join("themes"),
        &mut |m| log.log(m),
    );
    let (mut theme, problems) = crate::theme::Theme::at_start(&path);
    for p in problems {
        log.log(&format!(
            "{ID}: {}: {}: {}",
            path.display(),
            p.key,
            p.reason
        ));
    }
    theme.tint = client_tint(&paths.config, log);
    if !path.is_file() {
        log.log(&format!(
            "{ID}: no {} yet; the client keeps its own colours until a theme is picked",
            path.display()
        ));
    }
    let Some(targets) = crate::structural::current().map(|s| &s.targets) else {
        log.log(&format!("{ID}: off (no structural locators on this build)"));
        return None;
    };
    let found = match &targets.mana_theme {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("{ID}: off (structural locator missed: {e})"));
            return None;
        }
    };
    let line = prepare_mana_theme(log, set, base, found, &targets.overlay_render, &theme)?;
    Some(LinuxTheme {
        line,
        path,
        config: paths.config,
        theme,
    })
}

/// A prepared Linux theme hook, to start once its set is installed.
pub struct LinuxTheme {
    line: String,
    path: std::path::PathBuf,
    config: std::path::PathBuf,
    theme: crate::theme::Theme,
}

/// Logs the installed theme hook and starts its live reload.
pub fn start_linux_theme(log: &Logger, t: LinuxTheme) {
    log.log(&t.line);
    #[cfg(target_os = "linux")]
    apply_background(&t.theme, false, log);
    watch_theme(t.path, t.config, t.theme);
}

// The profile surfaces and the plugin menus' sinks, shared by Windows and Linux (3.4.4, stage 4).

/// The in-process transport of this launch once it runs; always `None` on Linux, where the proxy
/// carries the network (3.4.4).
pub fn in_process() -> Option<std::sync::Arc<crate::transport::InProcessTransport>> {
    #[cfg(windows)]
    {
        crate::start::running()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The profile surface (2.3.14): registered only when one of its plugins is on at start and the
/// functions it builds with are found. Its switches and language are read once.
pub fn profile_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::ui::profile;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let sections = profile::PLUGINS.iter().any(|id| config.is_enabled(id));
    let backgrounds = profile_backgrounds_on(&config);
    if !sections && !backgrounds {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("profile surface: off ({e})"));
            return;
        }
    };
    // The profile's lines are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("profile surface: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    let lang = crate::ui::settings::language(&config);
    // On the proxy transport MutualGroupDMs' list is fetched in the proxy's process (P.2).
    if config.is_enabled(phoecord_plugins::mutual_group_dms::PLUGIN_ID) && in_process().is_none() {
        watch_groups(log);
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own, and `register` puts the surface on
    // `ProfileView`'s render only.
    let client = unsafe {
        crate::hooks::profile::PhoenixProfile::new(
            crate::hooks::ProcessMemory,
            builders,
            crate::hooks::profile::seen(),
            profile::Models::shared(),
            config,
            &lang,
            out,
        )
    };
    let kit = profile_kit(scan, base, log, builders);
    // The profile backgrounds draw with the kit's builders, the picture with GPUI's `img` where it
    // is located, so it covers the card.
    let backdrop = kit.as_ref().map(|kit| match kit.builders.images {
        Some(images) if images.img.is_none() => match located_img_picture(base) {
            Ok(img) => kit.builders.with_images(images.with_img(img)),
            Err(_) => kit.builders,
        },
        _ => kit.builders,
    });
    let client = match kit {
        Some(kit) => client.with_kit(kit),
        None => client,
    };
    // On the proxy transport the client's profile answers never pass through the loader; the
    // backgrounds alone do not need them.
    let client = match in_process() {
        Some(_) => client,
        None if !sections => client,
        None => client.with_fetch(Box::new(fetch_profile)),
    };
    let into_any = base + found.target.into_any_rva as usize;
    // Linux (3.4.4): the client calls `into_any` through GOT slots, found by their value.
    #[cfg(not(target_os = "linux"))]
    let slots: Vec<usize> = Vec::new();
    #[cfg(target_os = "linux")]
    let slots = match crate::linux::running::Running::read() {
        Ok(running) => running.slots_of(into_any),
        Err(e) => {
            log.log(&format!(
                "profile surface: no slots of the client's calls ({e})"
            ));
            Vec::new()
        }
    };
    // Inside the profile's frames, so a popout holds the sections; else after the view.
    // SAFETY: `scan.text` is the image's code at its address, `into_any` the client's
    // `into_any_element` and `slots` pointers to it, and `client` was made with the client's own
    // functions.
    unsafe {
        crate::hooks::profile::install_card(
            hooks,
            scan.text,
            base + scan.text_rva as usize,
            into_any,
            &slots,
            client,
        );
    }
    if backgrounds {
        start_profile_backgrounds(hooks, log, backdrop);
    }
}

/// Whether USRBG's profile backgrounds are on: the plugin and its `profileBackgrounds` (on by
/// default).
fn profile_backgrounds_on(config: &phoecord_transport::config::Config) -> bool {
    config.is_enabled("usrbg")
        && config
            .plugins
            .get("usrbg")
            .and_then(|t| t.get("profileBackgrounds"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
}

/// Draws profile backgrounds into the profile cards (their frames, else their bodies) with
/// `builders` (the profile kit's), once the profile surface redirected a call of the card, and
/// asks for their list.
fn start_profile_backgrounds(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    log: &Logger,
    builders: Option<crate::hooks::element::Builders>,
) {
    use crate::hooks::profile_background::{Backdrop, PhoenixBackdrop};
    use phoecord_plugins::picture_overrides::{Picture, shared_pictures};
    let Some(builders) = builders else {
        log.log("profile backgrounds: off (no style functions)");
        return;
    };
    if builders.images.is_none() {
        log.log("profile backgrounds: off (no image builders)");
        return;
    }
    if !crate::hooks::profile::body_redirected() {
        log.log("profile backgrounds: off (neither the card's frame nor its body call is found)");
        return;
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let pictures = shared_pictures();
    // SAFETY: the builders are the client's own, and the draw runs only from the redirected calls
    // of `ProfileView`'s render that make the card's frame or append its footer, with that live
    // `Div`.
    let client =
        unsafe { PhoenixBackdrop::new(builders, crate::hooks::ProcessMemory, out.clone()) };
    let backdrop = Backdrop::new(client, crate::hooks::ProcessMemory, pictures.clone(), out);
    if !crate::hooks::profile::set_backdrop(Box::new(move |call, div, place| {
        backdrop.draw(call, div, place)
    })) {
        return;
    }
    // The card's own backgrounds over the picture, cleared only under the name it is wrapped in.
    if crate::hooks::profile::root_redirected() || !crate::hooks::profile::body_only_mode() {
        crate::hooks::element_rules::set_own(
            crate::hooks::element_rules::Owner::ProfileBackgrounds,
            Some(crate::hooks::profile_background::rules()),
            log,
        );
        log.log("profile backgrounds: scoped rules in (under #phoecord-profile-card)");
        let out: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
        // SAFETY: the hook goes on the banner's render closures only, and runs before them.
        unsafe {
            crate::hooks::profile_background::add_banner_colour(
                hooks,
                crate::hooks::ProcessMemory,
                out,
            );
        }
    }
    if in_process().is_some() {
        pictures.mark_hooked(Picture::Profile);
        log.log(if crate::hooks::profile::root_redirected() {
            "profile backgrounds: on, drawn into the card's frame"
        } else {
            "profile backgrounds: on, drawn into the card's body"
        });
    } else {
        crate::hooks::picture_feed::start_profiles(&|l: &str| log.log(l));
    }
}

/// Asks the proxy for `user`'s profile answer and keeps it for the profile surface.
pub fn fetch_profile(user: u64) {
    // A pipe request blocks: never on the UI thread.
    let spawned = std::thread::Builder::new()
        .name("phoecord-profile-get".into())
        .spawn(move || {
            let Ok(name) = crate::pipe::current_pipe_name() else {
                return;
            };
            if let Ok(crate::ipc::Msg::ProfileData {
                url: Some(url),
                body: Some(body),
                ..
            }) = crate::pipe::request(&name, &crate::ipc::Msg::ProfileGet { id: 1, user })
            {
                crate::hooks::profile::observe_response("GET", &url, 200, body.as_bytes());
                // Counts only: whose profile it is stays out of the log.
                let accounts = serde_json::from_str(&body).map_or(0, |v| {
                    let facts =
                        crate::ui::profile::Facts::from_profile(&phoecord_core::Val::from_json(v));
                    facts.connections.len()
                });
                Logger::from_env().log(&format!(
                    "profile surface: an answer from the proxy ({accounts} linked accounts)"
                ));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!(
            "profile surface: no thread to ask the proxy ({e})"
        ));
    }
}

/// The profile's UI kit (2.4.9): with the style functions and their layout; buttons when the
/// click functions are found, motion when the frame functions are.
pub fn profile_kit(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
    builders: crate::hooks::element::Builders,
) -> Option<crate::hooks::profile::Kit> {
    let found = scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)));
    let styling = match found {
        Ok((styling, _)) => styling,
        Err(e) => {
            log.log(&format!("profile surface: text only ({e})"));
            return None;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let mut builders = unsafe {
        builders
            .with_styling(crate::hooks::element::Styling::at(
                base + styling.rva as usize,
                base + styling.target.interactivity_rva as usize,
                base + styling.target.default_style_rva as usize,
                base + styling.target.alloc_rva as usize,
            ))
            .with_layout()
    };
    if let Ok(clicks) = scan.element_clicks() {
        // SAFETY: as above.
        builders = builders.with_clicks(unsafe {
            crate::hooks::click::Clicks::at(
                base + clicks.target.interactivity_rva as usize,
                base + clicks.target.alloc_rva as usize,
            )
        });
    }
    // SAFETY: as above.
    let frames = scan.frame_requests().ok().map(|found| unsafe {
        crate::hooks::frames::Frames::at(
            base + found.rva as usize,
            base + found.target.notify_rva as usize,
            found.target.callbacks,
        )
    });
    // ShowConnections' icons are the client's image element.
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("profile surface: no pictures ({e})")),
    }
    // PlatformIndicators' pills draw the client's own icons; without them, their glyphs.
    match located_icons(base) {
        Ok(icons) => builders = builders.with_icons(icons),
        Err(e) => log.log(&format!("profile surface: no icons, glyphs only ({e})")),
    }
    let shared = crate::hooks::profile::KitShared::new(frames.is_some());
    if builders.clicks.is_some() && !shared.route() {
        log.log("profile surface: clicks not routed");
    }
    // 2.4.16: the roles button and the picture buttons run PermissionsViewer's and ViewIcons'
    // user menu entries: in process when this launch runs the plugins, else through the proxy,
    // whose windows come back through the modal relay (#508 on Stable 2.0.101321).
    if builders.clicks.is_some() {
        shared.set_menu(lazy_plugin_menu());
        log.log("profile surface: buttons run the plugins' menu entries");
    }
    Some(crate::hooks::profile::Kit {
        builders,
        frames,
        shared,
    })
}

/// What runs a plugin's menu entry for a click on PhoeCord's profile buttons, the avatars
/// (2.4.16) and the role pills button (P.1): picked on each click, in process when this launch
/// runs the plugins, else through the proxy's loader IPC, whose windows come back through
/// [`relay_windows`].
pub fn lazy_plugin_menu() -> crate::hooks::profile::ProfileMenu {
    Box::new(|plugin, entry, click| {
        // The pipe may wait for the proxy, and the plugin may take its time: never on the UI
        // thread.
        let spawned = std::thread::Builder::new()
            .name("phoecord-profile-menu".into())
            .spawn(move || match LazyMenu::sink() {
                Some(sink) => sink.click(plugin, entry, click),
                None => Logger::from_env().log(&format!(
                    "profile surface: {plugin} {entry}: no plugins to run it"
                )),
            });
        if let Err(e) = spawned {
            Logger::from_env().log(&format!("profile surface: no menu thread ({e})"));
        }
    })
}

/// ViewIcons' click on a profile picture (2.4.16) and on a profile's banner (P.1): registered
/// only when `view_icons` is on at start and the element, style and click functions are found;
/// it hooks `Avatar`'s render closure (`avatar_render`) and the banner's (`banner_render*`).
pub fn avatar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::avatar;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("view_icons") {
        return;
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, styling, clicks))
    })();
    let (found, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("avatar clicks: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = avatar::AvatarClicks::new();
    shared.set_menu(lazy_plugin_menu());
    if !shared.route() {
        return log.log("avatar clicks: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("avatar clicks: on (profile-sized avatars)");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `Avatar`'s render
    // closure only.
    unsafe {
        avatar::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            shared.clone(),
            out.clone(),
        );
    }
    // P.1: the profile's banner takes the same click, through the same keys.
    log.log("banner clicks: on (profile and popout banners)");
    // SAFETY: as above; `add` puts the hook on the banner's render closures only.
    unsafe {
        crate::hooks::banner::add(hooks, crate::hooks::ProcessMemory, builders, shared, out);
    }
}

/// RadialStatus's ring around avatars (P.85): registered only when `radial_status` is on at
/// start and the element and style functions are found; it hooks every closure that renders
/// `Avatar` (`radial_status::VIEWS`: the `RefCell` one ViewIcons hooks and the two plain-cell
/// ones the lists draw through on Windows Stable 2.0.101321). Without the avatar's status byte
/// the ring is drawn and the client's dot stays. `set` is the hook set the caller holds and
/// installs (Linux, macOS); without one the detours go into the global set at once. On macOS all
/// of it waits for its first run on a Mac (`skip::not_run_on_mac`).
pub fn radial_status_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    set: Option<&mut crate::hook::HookSet>,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{avatar, radial_status};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled(phoecord_plugins::radial_status::PLUGIN_ID) {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("radial_status") {
        return log.log(&format!("radial status: off ({why})"));
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, styling))
    })();
    let (found, styling) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("radial status: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let status_at = avatar::layout().status_at;
    let closures = radial_status::VIEWS
        .iter()
        .map(|(view, _)| view.signature())
        .collect::<Vec<_>>()
        .join(", ");
    log.log(&match status_at {
        Some(at) => format!("radial status: on (status byte +{at:#x}; on {closures})"),
        None => {
            format!("radial status: on (no status byte: the client's dot stays; on {closures})")
        }
    });
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    radial_status_dots(base, log, out.clone());
    if !radial_status_bubble_box(set, base, log, out.clone()) {
        log.log(
            "radial status: the status bubble's tail is hidden on status_bubble_render and \
             status_bubble_render_2",
        );
        // SAFETY: the builders are the client's own, and `add_bubble` puts the hook on the
        // bubble's render closures only (sigs' `status_bubble_closures`); it writes only the
        // element of the render it runs after.
        unsafe {
            radial_status::add_bubble(hooks, crate::hooks::ProcessMemory, builders, out.clone());
        }
    }
    // SAFETY: the builders are the client's own, `add` puts the hook on `Avatar`'s render
    // closures only, and its writes go to the status byte of the avatar being rendered.
    unsafe {
        radial_status::add(hooks, crate::hooks::ProcessMemory, builders, status_at, out);
    }
}

/// RadialStatus's hiding of the status bubble's tail where the bubble is no component (Canary
/// 2.0.102250 and later): a detour over the builder of its box (sigs' `status_bubble_box`). On
/// every build that has the component's render that one is hooked instead, and nothing is done
/// here. The caller has the style's layout confirmed (`element_layout`). Returns whether the
/// detour is in place.
fn radial_status_bubble_box(
    set: Option<&mut crate::hook::HookSet>,
    base: usize,
    log: &Logger,
    out: crate::hooks::guard::LogFn,
) -> bool {
    let Some(found) = crate::structural::current() else {
        return false;
    };
    if let Some(Ok(_)) = found.rva("status_bubble_render") {
        return false;
    }
    let Some(Ok(target)) = found.rva("status_bubble_box") else {
        return false;
    };
    // arm64 reads the node's `style_mut` off the box itself, x86-64 off the message header.
    #[cfg(target_arch = "aarch64")]
    let style_mut = found
        .rva("node_style_mut")
        .and_then(Result::ok)
        .map(|rva| rva as usize);
    #[cfg(not(target_arch = "aarch64"))]
    let style_mut = crate::structural::layouts()
        .and_then(|layouts| layouts.member_nodes.as_ref().ok())
        .and_then(|nodes| nodes.style);
    let Some(style_mut) = style_mut else {
        log.log("radial status: the status bubble's box is found, but not the node style");
        return false;
    };
    // SAFETY: both are the matches of their structural locators in this image: the box's builder
    // was seen to take two arguments and to return the node in the return register, and
    // `style_mut` is the client's own function that the setters of a node's style go through.
    let prepare = |set: &mut crate::hook::HookSet| unsafe {
        crate::hooks::radial_status::bubble_box::prepare(
            set,
            base + target as usize,
            base + style_mut,
            out,
        )
    };
    let added = match set {
        Some(set) => prepare(set),
        None => match crate::hook::global().lock() {
            Ok(mut set) => set.install_new(prepare),
            Err(_) => {
                log.log("radial status: the status bubble's box not hooked (hook set poisoned)");
                return false;
            }
        },
    };
    match added {
        Ok(()) => {
            log.log(&format!(
                "radial status: the status bubble's tail is hidden on status_bubble_box (rva \
                 {target:#x})"
            ));
            true
        }
        Err(e) => {
            log.log(&format!(
                "radial status: the status bubble's box not hooked ({e})"
            ));
            false
        }
    }
}

/// RadialStatus's hiding of the status dots drawn beside an avatar (P.85): a detour over the
/// dot's metrics (sigs' `status_dot_metrics`), added to the global hook set, which the view wrap
/// installs with its own.
fn radial_status_dots(base: usize, log: &Logger, out: crate::hooks::guard::LogFn) {
    let metrics = match crate::structural::current().and_then(|s| s.rva("status_dot_metrics")) {
        Some(Ok(rva)) => rva as usize,
        Some(Err(e)) => return log.log(&format!("radial status: dots beside avatars stay ({e})")),
        None => {
            return log.log(
                "radial status: dots beside avatars stay (no structural locators on this build)",
            );
        }
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let added = match crate::hook::global().lock() {
            // SAFETY: the metrics are the unique match of their structural locator in this image,
            // a Win64 function writing five `f32`s to its first argument.
            Ok(mut set) => set.install_new(|set| unsafe {
                crate::hooks::radial_status::dot::prepare(set, base + metrics, out)
            }),
            Err(_) => {
                return log.log("radial status: dots beside avatars stay (hook set poisoned)");
            }
        };
        match added {
            Ok(()) => log.log(&format!(
                "radial status: dots beside avatars hidden (metrics at rva {metrics:#x})"
            )),
            Err(e) => log.log(&format!("radial status: dots beside avatars stay ({e})")),
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (base, out);
        log.log(&format!(
            "radial status: dots beside avatars stay (the metrics at rva {metrics:#x} are hooked on \
             Windows only)"
        ));
    }
}

/// PermissionsViewer's button beside the client's own role pills (P.1): registered only when
/// `permissions_viewer` is on at start and the element, text, style and click functions are
/// found; it hooks the profile's roles section builder (`profile_roles_render`). Its click runs
/// "View Permissions" in process when this launch runs the plugins, else through the proxy
/// (#508 on builds without in-process, such as 0.1.0.2498).
pub fn role_button_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::role_button;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("permissions_viewer") {
        return;
    }
    let menu = lazy_plugin_menu();
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("role pills button: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = role_button::RoleClicks::new();
    shared.set_menu(menu);
    if !shared.route() {
        return log.log("role pills button: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("role pills button: on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on the roles section's
    // builder only.
    unsafe {
        role_button::add(hooks, crate::hooks::ProcessMemory, builders, shared, out);
    }
}

/// VoiceDownload's and PictureInPicture's buttons on the chat's own voice and video players
/// (P.16, P.83; Discord 2.0.x): registered only when one of the two plugins is on at start and the
/// element, text, style and click functions are found; each hooks its player's view render
/// ([`crate::found::View::VoiceMessage`], [`crate::found::View::VideoPlayer`]), which only 2.0.x
/// builds have (the video player's is its component's render from 2.0.101652 on). A click opens a voice message's link in the browser, or plays a video in
/// PictureInPicture's window.
pub fn media_buttons_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::media_buttons::{self, Kind, MediaClicks};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let kinds = [Kind::Voice, Kind::Video]
        .into_iter()
        .filter(|k| config.is_enabled(k.plugin()))
        // PictureInPicture's window is not there on macOS (`video_window`).
        .filter(|k| cfg!(not(target_os = "macos")) || *k == Kind::Voice)
        .collect::<Vec<_>>();
    if kinds.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("voice_download") {
        return log.log(&format!("media buttons: off ({why})"));
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("media buttons: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let looping = config
        .plugins
        .get(phoecord_plugins::picture_in_picture::PLUGIN_ID)
        .and_then(|t| t.get(phoecord_plugins::picture_in_picture::SETTING_LOOP))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let action: media_buttons::Action = std::sync::Arc::new(move |kind, url: &str| {
        let url = url.to_owned();
        let done = match kind {
            // The shell may take a moment: not on the client's UI thread.
            Kind::Voice => {
                std::thread::spawn(move || crate::shell::open_url(&url));
                true
            }
            Kind::Video => crate::video_window::open(&phoecord_plugins::outside::Video {
                url,
                size: None,
                looping,
                title: "Picture in Picture".into(),
            }),
        };
        if !done {
            Logger::from_env().log(&format!("media buttons: {} click not run", kind.plugin()));
        }
    });
    let clicks = MediaClicks::new(action);
    if !clicks.route() {
        return log.log("media buttons: off, clicks not routed");
    }
    match scan.profile_press() {
        // SAFETY: each address is the unique match of that function's locator in this image, and
        // each offset was read from the client's own code.
        Ok(press) => unsafe {
            clicks.take_presses(media_buttons::Press {
                hovered: std::mem::transmute::<usize, crate::hooks::account_profile::Hovered>(
                    base + press.hitbox_is_hovered as usize,
                ),
                interactivity: std::mem::transmute::<usize, crate::hooks::element::Accessor>(
                    base + styling.target.interactivity_rva as usize,
                ),
                alloc: std::mem::transmute::<
                    usize,
                    unsafe extern "C-unwind" fn(usize, usize) -> usize,
                >(base + styling.target.alloc_rva as usize),
                listeners: press.mouse_down_listeners as usize,
                propagate_event: press.propagate_event as usize,
            });
        },
        Err(e) => log.log(&format!(
            "media buttons: the video's button takes clicks, not presses ({e})"
        )),
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log(&format!(
        "media buttons: on for {}",
        kinds
            .iter()
            .map(|k| k.plugin())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    // SAFETY: the builders are the client's own, and `add` puts each hook on its player's view
    // render only.
    unsafe {
        media_buttons::add(
            hooks,
            &kinds,
            crate::hooks::ProcessMemory,
            builders,
            clicks,
            out,
        );
    }
}

/// HideNitroClutter's quest card (`hooks::hide_nitro_clutter`): registered only when the plugin
/// and its `questCard` setting are on at start and the element functions are found; both quest
/// card views then return an empty `div`. The rows above the DM list are hidden before `main`
/// instead (Linux: `linux::early`).
pub fn quest_card_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::hide_nitro_clutter::{self, ID, Item};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let wanted = hide_nitro_clutter::wanted(&config);
    // macOS hides them before `main` too (`macos/entry.rs::early`).
    if cfg!(not(any(target_os = "linux", target_os = "macos")))
        && wanted.iter().any(|i| *i != Item::QuestCard)
    {
        phoecord_transport::parts::mark_off(phoecord_transport::parts::NITRO_ROWS);
        log.log(&format!(
            "{ID} rows: off (hidden before the client's main, Linux only for now)"
        ));
    }
    if !wanted.contains(&Item::QuestCard) {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("quest_card") {
        return log.log(&format!("{ID} questCard: off ({why})"));
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("{ID} questCard: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
    };
    log.log(&format!("{ID} questCard: on (the quest card's views)"));
    // SAFETY: the builders are the client's own.
    unsafe { hide_nitro_clutter::add(hooks, builders) };
}

/// BetterRoleDot's dots under the client's own role pills (P.58): registered only when
/// `better_role_dot` is on at start and the element, text, style and click functions are found;
/// it hooks the profile's roles section builder (`profile_roles_render`) like
/// [`role_button_surface`], whose button it stacks with. A click copies the role's colour.
pub fn role_dots_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::role_dots;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled(phoecord_plugins::better_role_dot::ID) {
        return;
    }
    let options = role_dots::options(config.plugins.get(phoecord_plugins::better_role_dot::ID));
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("role dots: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = role_dots::DotClicks::new(options, Box::new(crate::ui::clipboard::copy_later));
    if !shared.route() {
        return log.log("role dots: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("role dots: on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on the roles section's
    // builder only.
    unsafe {
        role_dots::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            shared,
            phoecord_plugins::names::shared_names(),
            out,
        );
    }
}

/// How often MutualGroupDMs' list is read from the proxy's store.
pub const GROUPS_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// Re-reads MutualGroupDMs' group list (P.2): on the proxy transport the proxy's copy of the
/// plugin fetches it (`GET /users/@me/channels`, since Phoenix's `READY` names no DM) and writes
/// the store; this process's observer has no network, so the profile's model is filled from
/// there. Says once when the first list arrives (a count only).
pub fn watch_groups(log: &Logger) {
    use phoecord_plugins::mutual_group_dms::{KV_GROUPS, PLUGIN_ID, shared_groups};
    use phoecord_transport::config::Paths;
    let dir = Paths::resolve().data.join("plugins");
    let spawned = std::thread::Builder::new()
        .name("phoecord-groups".into())
        .spawn(move || {
            let log = Logger::from_env();
            let mut said = false;
            loop {
                let mut store = phoecord_transport::host::KvStore::new(dir.clone());
                let saved = store.get(PLUGIN_ID, KV_GROUPS);
                let count = saved.as_ref().map(|v| v.as_list().len());
                if shared_groups().load_saved(saved) && !said {
                    said = true;
                    log.log(&format!(
                        "mutual_group_dms: {} group DM(s) read from the proxy's store",
                        count.unwrap_or(0)
                    ));
                }
                std::thread::sleep(GROUPS_EVERY);
            }
        });
    if let Err(e) = spawned {
        log.log(&format!(
            "mutual_group_dms: no thread to read the group list ({e})"
        ));
    }
}

/// How long the proxy gets to run a click on FakeDeafen's switch before its state is read.
const SWITCH_SETTLES: std::time::Duration = std::time::Duration::from_millis(60);

/// The menu's entries and clicks through the proxy (loader IPC, one connection per request).
pub struct IpcMenu(pub String);

impl crate::hooks::menu_sink::MenuSink for IpcMenu {
    fn items(&self) -> Vec<crate::hooks::menu_sink::Item> {
        self.try_items().unwrap_or_default()
    }

    fn try_items(&self) -> Option<Vec<crate::hooks::menu_sink::Item>> {
        match crate::pipe::request(&self.0, &crate::ipc::Msg::MenuGet { id: 1 }) {
            Ok(crate::ipc::Msg::MenuItems { items, .. }) => Some({
                // No entry of the plugin (it is off), or none with a call: no row is marked.
                let own = items.iter().find_map(|i| i.voice);
                let own = own.map(|v| phoecord_plugins::fake_deafen::OwnVoice {
                    user: v.user,
                    mute: v.mute,
                    deaf: v.deaf,
                });
                phoecord_plugins::fake_deafen::set_own_voice(own);
                // The plugin records there: whether it can, and whether it does now.
                use phoecord_plugins::voice_messages as voice;
                let voice_button = |i: &&crate::ipc::MenuItem| {
                    i.plugin == voice::PLUGIN_ID && i.entry == voice::BUTTON
                };
                voice::set_at_proxy(items.iter().find(voice_button).and_then(|i| i.on));
                crate::hooks::voice_mark::redraw_if_changed();
                items
                    .into_iter()
                    .inspect(|i| {
                        // The switches run in the proxy: keep what the bar reads in step.
                        if let Some(on) = i.on {
                            let flag = match i.plugin.as_str() {
                                "silent_message_toggle" => {
                                    phoecord_plugins::silent_message_toggle::shared_armed()
                                }
                                "spoiler_mode" => phoecord_plugins::spoiler_mode::shared_armed(),
                                "fake_deafen" => phoecord_plugins::fake_deafen::shared_on(),
                                "silent_typing" => phoecord_plugins::silent_typing::shared_on(),
                                "translate" => phoecord_plugins::translate::shared_auto(),
                                _ => return,
                            };
                            flag.store(on, std::sync::atomic::Ordering::Relaxed);
                        }
                    })
                    .map(|i| crate::hooks::menu_sink::Item {
                        plugin: i.plugin,
                        entry: i.entry,
                        label: i.label,
                        menu: i.menu,
                        icon: i.icon,
                        when: i.when,
                    })
                    .collect()
            }),
            _ => None,
        }
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        let msg = crate::ipc::menu_action(plugin, entry, &ipc_click(click));
        if let Err(e) = crate::pipe::send_all(&self.0, &[msg]) {
            return Logger::from_env()
                .log(&format!("message menu: click not sent to the proxy ({e})"));
        }
        // Your voice row and its menu show the switch: read it once the proxy has the click, not
        // at the next poll. (Clicks run off the UI thread.)
        if plugin == phoecord_plugins::fake_deafen::PLUGIN_ID {
            std::thread::sleep(SWITCH_SETTLES);
            self.try_items();
        }
    }
}

/// A click in the IPC's form.
pub fn ipc_click(click: phoecord_transport::menu::MenuClick) -> crate::ipc::Click {
    use phoecord_transport::menu::MenuClick as C;
    let menu = click.kind().name().to_string();
    match click {
        C::Message {
            channel_id,
            message_id,
        } => crate::ipc::Click {
            menu,
            channel_id: Some(channel_id),
            message_id: Some(message_id),
            ..crate::ipc::Click::default()
        },
        C::User {
            user_id,
            guild_id,
            channel_id,
        } => crate::ipc::Click {
            menu,
            user_id: Some(user_id),
            guild_id,
            channel_id,
            ..crate::ipc::Click::default()
        },
        C::Channel {
            channel_id,
            guild_id,
        } => crate::ipc::Click {
            menu,
            channel_id: Some(channel_id),
            guild_id,
            ..crate::ipc::Click::default()
        },
        C::Server { guild_id } => crate::ipc::Click {
            menu,
            guild_id: Some(guild_id),
            ..crate::ipc::Click::default()
        },
        // The proxy cannot see which channel is open.
        C::ChatBar => crate::ipc::Click {
            menu,
            channel_id: crate::hooks::typing::shown_channel(),
            ..crate::ipc::Click::default()
        },
        C::ServerList | C::SettingsPage => crate::ipc::Click {
            menu,
            ..crate::ipc::Click::default()
        },
        C::Shortcut { channel_id } | C::TitleBar { channel_id } => crate::ipc::Click {
            menu,
            channel_id,
            ..crate::ipc::Click::default()
        },
    }
}

/// The menu's entries and clicks through the engine of an in-process launch once it runs, else
/// through the proxy: asked anew on each call, as the chat bar is set up before the transport.
pub struct LazyMenu;

impl LazyMenu {
    pub fn sink() -> Option<Box<dyn crate::hooks::menu_sink::MenuSink>> {
        match in_process() {
            Some(t) => Some(Box::new(InProcessMenu(t))),
            None => crate::pipe::current_pipe_name()
                .ok()
                .map(|name| Box::new(IpcMenu(name)) as Box<dyn crate::hooks::menu_sink::MenuSink>),
        }
    }
}

impl crate::hooks::menu_sink::MenuSink for LazyMenu {
    fn items(&self) -> Vec<crate::hooks::menu_sink::Item> {
        LazyMenu::sink().map(|s| s.items()).unwrap_or_default()
    }

    fn try_items(&self) -> Option<Vec<crate::hooks::menu_sink::Item>> {
        LazyMenu::sink()?.try_items()
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        if preview_draft(plugin, entry) {
            return;
        }
        match LazyMenu::sink() {
            Some(s) => s.click(plugin, entry, click),
            None => Logger::from_env().log("chat bar: a click with no engine and no proxy"),
        }
    }
}

/// The menu's entries and clicks through the engine of an in-process launch.
pub struct InProcessMenu(pub std::sync::Arc<crate::transport::InProcessTransport>);

impl crate::hooks::menu_sink::MenuSink for InProcessMenu {
    fn items(&self) -> Vec<crate::hooks::menu_sink::Item> {
        // `/phoecord fakedeafen` flips it too.
        crate::hooks::voice_mark::redraw_if_changed();
        self.0
            .menu_items()
            .into_iter()
            .map(|i| crate::hooks::menu_sink::Item {
                plugin: i.plugin,
                entry: i.entry,
                label: i.label,
                menu: i.menu,
                icon: i.icon,
                when: i.when,
            })
            .collect()
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        if let Err(e) = self.0.menu_action(plugin, entry, click) {
            Logger::from_env().log(&format!("message menu: {e}"));
        }
        crate::hooks::voice_mark::redraw_if_changed();
    }
}

/// The client's image functions (2.4.12), for the surfaces that draw pictures. An error where the
/// client's own image element is not located, and on macOS until a live test
/// ([`crate::hooks::skip`], `pictures`): the surface then says so and draws a link, a glyph or
/// nothing. GPUI's `img` is no stand-in there, as it takes the app, which only the background has
/// ([`background_images`]).
///
/// The constructor and `into_any_element` return through the slot, which arm64 passes in `x8`:
/// each is called through a thunk there. The source's maker returns a pointer and is called as it
/// is.
pub fn located_images(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Result<crate::hooks::image::Images, String> {
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("pictures") {
        return Err(why);
    }
    let found = scan.element_image().map_err(|e| e.to_string())?;
    let abs = |rva: u32| base + rva as usize;
    let slot = |rva: u32| crate::hooks::element::returns_through_slot(abs(rva));
    // SAFETY: each address is the unique match of that function's locator in this image, or a
    // thunk calling it the arm64 way, and the constructor's style default was checked to be the
    // located `element_layout`.
    Ok(unsafe {
        crate::hooks::image::Images::at(
            abs(found.target.source_rva),
            slot(found.rva),
            slot(found.target.into_any_rva),
        )
    })
}

/// The theme's background picture's builders: GPUI's `img(&str)` alone where the client's own
/// image element is not used (macOS); it loads a URL through the client's HTTP client.
fn background_images(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Result<crate::hooks::image::Images, String> {
    located_images(scan, base).or_else(|e| {
        located_img_picture(base)
            .map(crate::hooks::image::Images::from_img)
            .map_err(|why| format!("{e}; {why}"))
    })
}

/// GPUI's `img(&str)` and `Img::into_any_element` as the structural locators found them.
fn located_img_picture(base: usize) -> Result<crate::hooks::image::ImgPicture, String> {
    use crate::hooks::element::{Two, returns_through_slot};
    use crate::hooks::image::ImgPicture;
    let found = crate::structural::current()
        .ok_or("no structural locators")?
        .targets
        .tweaks
        .img
        .as_ref()
        .map_err(Clone::clone)?;
    // SAFETY: each address is the structural locator's match for that function in this image;
    // both return through a slot, called through the x86-shaped thunk.
    Ok(unsafe {
        ImgPicture {
            new: std::mem::transmute::<
                usize,
                unsafe extern "C-unwind" fn(usize, usize, usize, usize),
            >(returns_through_slot(base + found.new)),
            into_any: std::mem::transmute::<usize, Two>(returns_through_slot(
                base + found.into_any,
            )),
            size: found.size,
            style_box: found.style_box,
        }
    })
}

/// What stands behind PhoeCord's switches: one for the process, shared by the settings page and
/// the account panel, because there is one click handler. The first call sets it.
pub fn settings_host_of_process()
-> Result<std::sync::Arc<crate::hooks::settings_host::Host>, String> {
    use crate::hooks::settings_host::{Host, Plugins};
    use phoecord_transport::config::Paths;
    static HOST: std::sync::OnceLock<std::sync::Arc<Host>> = std::sync::OnceLock::new();
    if let Some(host) = HOST.get() {
        return Ok(host.clone());
    }
    let plugins = match in_process() {
        Some(t) => Plugins::Engine(t.engine().clone()),
        None => Plugins::Proxy(
            pipe::current_pipe_name().map_err(|e| format!("cannot name the pipe: {e}"))?,
        ),
    };
    let log: crate::hooks::guard::LogFn = std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let host = HOST.get_or_init(|| Host::new(plugins, Paths::resolve(), log));
    // The switches are built on a thread: started here, they are there at the first draw.
    host.items();
    let clicks = host.clone();
    crate::hooks::switch::set_handler(move |key, on, app| {
        clicks.click(key, on);
        // The title bar and the account panel are not drawn again by themselves: the toolbox
        // (2.3.23) and the quick toggles (2.3.17) show a flip, made there or anywhere else, only
        // once asked. Nothing happens for a surface that is not drawn.
        crate::hooks::toolbox::redraw(app);
        crate::hooks::account::redraw(app);
        crate::hooks::settings_page::redraw(app);
        // "Manage plugin UI elements" is a window of switch rows, and the composer is kept as
        // drawn until something in it changes.
        // SAFETY: a switch's click runs on the UI thread with the client's own app, outside a
        // draw.
        unsafe { crate::hooks::chat_bar::redraw(app) };
    });
    // The buttons of PhoeCord's pages (2.3.24): a click on a block says only its key. The
    // settings view is not rendered again by itself (0.9.3, the every-other-click report): the
    // click marks it dirty.
    let buttons = host.clone();
    crate::hooks::click::set_handler(move |key| {
        // Which click arrived, for the live checks (names of buttons and plugins, no values).
        if let Some(press) = buttons.presses().get(key) {
            Logger::from_env().log(&format!("settings page: click {press:?}"));
        }
        buttons.section_press(key, true);
        if let Some((_, app)) = crate::hooks::click::last_context() {
            crate::hooks::settings_page::redraw(app);
        }
    });
    Ok(host.clone())
}

/// PhoeCord's settings section on Linux (3.4.4), prepared into `set` with the other UI hooks:
/// the section render and the pane's title as detours, the sidebar's list call afterwards
/// ([`start_linux_settings`]). As on Windows (`entry::install_settings_page`), without the
/// sidebar no page can be opened, so any of its parts missing leaves the section off.
#[cfg(target_os = "linux")]
pub fn prepare_linux_settings(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Option<LinuxSettings> {
    use crate::hooks::found::SidebarList;
    use crate::hooks::{element, settings_page, settings_sidebar, settings_title, switch};
    let abs = |rva: u32| base + rva as usize;
    let off = |why: &str| -> Option<LinuxSettings> {
        log.log(&format!("settings page: off ({why})"));
        None
    };
    let found = match structural_settings_page() {
        Ok(found) => found,
        Err(e) => return off(&e),
    };
    let (builders, string, sidebar, clicks) = match scan.element_builders().and_then(|b| {
        Ok((
            b,
            scan.element_text()?,
            scan.settings_sidebar()?,
            scan.element_clicks()?,
        ))
    }) {
        Ok(all) => all,
        Err(e) => return off(&e.to_string()),
    };
    if sidebar.target.list != SidebarList::Register {
        return off(&format!(
            "the sidebar's list is caught as {:?}, not a register call",
            sidebar.target.list
        ));
    }
    let build = Some(scan.build);
    let (Some(switch_layout), Some(page_byte), Some(captures)) = (
        switch::layout_for_build(build),
        settings_page::page_byte_for_build(build),
        settings_sidebar::captures_for_build(build),
    ) else {
        return off("no layouts for this build");
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_text(abs(string.rva))
            .with_clicks(crate::hooks::click::Clicks::at(
                abs(clicks.target.interactivity_rva),
                abs(clicks.target.alloc_rva),
            )),
            switch::Switches::at(
                abs(found.switch_row_rva),
                abs(found.switch_label_rva),
                abs(found.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    let builders = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        // SAFETY: each address is the unique match of that function's locator in this image,
        // and the style's layout was located in it.
        Ok((styling, _)) => unsafe {
            builders
                .with_styling(element::Styling::at(
                    abs(styling.rva),
                    abs(styling.target.interactivity_rva),
                    abs(styling.target.default_style_rva),
                    abs(styling.target.alloc_rva),
                ))
                .with_layout()
        },
        Err(e) => {
            log.log(&format!("settings page: unstyled ({e})"));
            builders
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let host = match settings_host_of_process() {
        Ok(host) => host,
        Err(e) => return off(&e),
    };
    let inputs = crate::hooks::input::bar_len_for_build(build)
        .ok_or_else(|| "the search bar's size is not known on this build".to_owned())
        .and_then(|len| {
            scan.element_input()
                .map(|input| (input, len))
                .map_err(|e| e.to_string())
        });
    let builders = match inputs {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok((input, bar_len)) => builders.with_inputs(unsafe {
            crate::hooks::input::Inputs::at(
                abs(input.rva),
                abs(input.target.bar_rva),
                abs(input.target.into_any_rva),
                abs(input.target.read_rva),
                abs(input.target.value_rva),
                abs(input.target.dealloc_rva),
                bar_len,
            )
            .with_area(text_area(log, &abs))
        }),
        Err(e) => {
            log.log(&format!("settings page: no text fields ({e})"));
            builders
        }
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            crate::hooks::frames::Frames::at(
                abs(found.rva),
                abs(found.target.notify_rva),
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("settings page: no frame requests ({e})"));
            None
        }
    };
    let transitions =
        std::sync::Mutex::new(crate::ui::transitions::Transitions::new(frames.is_some()));
    let dismiss = match scan.dismiss_stack() {
        // SAFETY: each address is the unique match of its signature in this image.
        Ok((build, register)) => unsafe {
            crate::hooks::dismiss::Dismiss::at(
                &crate::hooks::ProcessMemory,
                abs(build),
                abs(register),
                settings_page::on_dismiss,
            )
        },
        Err(e) => {
            log.log(&format!("settings page: no dismiss stack ({e})"));
            None
        }
    };
    let page = settings_page::Page {
        fields: std::sync::Mutex::default(),
        builders,
        switches,
        host: host.clone(),
        frames,
        escape: crate::hooks::modal::escape_down,
        dismiss,
        viewport: crate::hooks::modal::client_height,
        transitions,
    };
    // SAFETY: each address is the unique match of its signature in this image, and the vtable is
    // the one the row builder loads.
    let rows = unsafe {
        let function = |rva: u32| std::mem::transmute::<usize, element::Two>(abs(rva));
        settings_sidebar::Sidebar::new(
            &crate::hooks::ProcessMemory,
            settings_sidebar::Functions {
                row: std::mem::transmute::<usize, settings_sidebar::RowFn>(abs(sidebar
                    .target
                    .row_rva)),
                push: function(sidebar.target.push_rva),
                push_grows: sidebar.target.push_grows,
                clone_context: sidebar.target.clone_context_rva.map(function),
                clone_weak: function(sidebar.target.clone_weak_rva),
            },
            abs(sidebar.target.row_vtable_rva),
            captures,
        )
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => return off(&format!("sidebar: {e:?}")),
    };
    let at = base + scan.text_rva as usize;
    let Some(load) = settings_sidebar::dyn_call_load(scan.text, at, abs(sidebar.rva)) else {
        return off(&format!(
            "no load of the sidebar list call's register before rva {:#x}",
            sidebar.rva
        ));
    };
    let before = set.len();
    // SAFETY: the render and the title functions are unique matches of their locators in this
    // image; the entries take their System V arguments.
    let prepared = unsafe {
        settings_page::prepare(
            set,
            abs(found.render_rva),
            page_byte,
            page,
            hook_log.clone(),
        )
    }
    .and_then(|()| settings_sidebar::prepare_list_call(rows, host.clone(), hook_log.clone()));
    if let Err(e) = prepared {
        let _ = set.roll_back(before);
        return off(&e.to_string());
    }
    // The pane's title is a nicety: a miss logs its own line and nothing else.
    match scan.settings_title() {
        Ok(t) => {
            let at = set.len();
            // SAFETY: as above.
            if let Err(e) = unsafe {
                settings_title::prepare(set, abs(t.rva), abs(t.target.title_rva), host, hook_log)
            } {
                let _ = set.roll_back(at);
                log.log(&format!("settings title: off ({e})"));
            }
        }
        Err(e) => log.log(&format!("settings title: off ({e})")),
    }
    Some(LinuxSettings {
        list_call: sidebar.rva,
        load,
        base,
    })
}

/// The settings section on macOS (P.89): as [`prepare_linux_settings`], with every client function
/// that returns through `x8` called through a thunk (`crate::macos::call::sret_thunk`). An extra
/// that is not found (text fields, frame requests, the dismiss stack) stays off with a log line;
/// the page works without it.
#[cfg(target_os = "macos")]
pub fn prepare_macos_settings(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    image_end: usize,
) -> Option<MacSettings> {
    use crate::hooks::found::SidebarList;
    use crate::hooks::{element, settings_page, settings_sidebar, switch};
    let abs = |rva: u32| base + rva as usize;
    let off = |why: &str| -> Option<MacSettings> {
        log.log(&format!("settings page: off ({why})"));
        None
    };
    let found = match structural_settings_page() {
        Ok(found) => found,
        Err(e) => return off(&e),
    };
    let (builders, string, sidebar, clicks) = match scan.element_builders().and_then(|b| {
        Ok((
            b,
            scan.element_text()?,
            scan.settings_sidebar()?,
            scan.element_clicks()?,
        ))
    }) {
        Ok(all) => all,
        Err(e) => return off(&e.to_string()),
    };
    if sidebar.target.list != SidebarList::Register {
        return off(&format!(
            "the sidebar's list is caught as {:?}, not a blr",
            sidebar.target.list
        ));
    }
    let build = Some(scan.build);
    let (Some(switch_layout), Some(page_byte), Some(captures)) = (
        switch::layout_for_build(build),
        settings_page::page_byte_for_build(build),
        settings_sidebar::captures_for_build(build),
    ) else {
        return off("no layouts for this build");
    };
    // `Builders::at` and `Switches::at` call their functions through thunks on arm64; the
    // sidebar's row functions are given theirs here.
    let thunk = |rva: u32| element::returns_through_slot(abs(rva));
    let (row, clone_context, clone_weak) = (
        thunk(sidebar.target.row_rva),
        sidebar.target.clone_context_rva.map(thunk),
        thunk(sidebar.target.clone_weak_rva),
    );
    // SAFETY: each address is the unique match of that function's locator in this image.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_text(abs(string.rva))
            .with_clicks(crate::hooks::click::Clicks::at(
                abs(clicks.target.interactivity_rva),
                abs(clicks.target.alloc_rva),
            )),
            switch::Switches::at(
                abs(found.switch_row_rva),
                abs(found.switch_label_rva),
                abs(found.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    // The page's styling (card backgrounds, spacing, the filled layout) is applied the same way as
    // on Linux; on arm64 `StyleRefinement::default` returns through the slot, which `Styling::at`
    // calls it through a thunk for. The `style` and `interactivity` getters and
    // `__rust_alloc` return a single value, so they are called as they are.
    let builders = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        // SAFETY: each address is the unique match of that function's locator in this image (or,
        // for the default style, a thunk calling it), and the style's layout was located in it.
        Ok((styling, _)) => unsafe {
            builders
                .with_styling(element::Styling::at(
                    abs(styling.rva),
                    abs(styling.target.interactivity_rva),
                    abs(styling.target.default_style_rva),
                    abs(styling.target.alloc_rva),
                ))
                .with_layout()
        },
        Err(e) => {
            log.log(&format!("settings page: unstyled ({e})"));
            builders
        }
    };
    let builders = match text_inputs(scan, base) {
        Ok(inputs) => {
            log.log("settings page: text fields on, not run on a Mac before");
            builders.with_inputs(inputs.with_area(text_area(log, &thunk)))
        }
        Err(e) => {
            log.log(&format!("settings page: no text fields ({e})"));
            builders
        }
    };
    // Frame requests: `frame_schedule(window, word)` and `App::notify(app, index, version)` return
    // nothing large, so they are called as they are; the boxed closure's `call_once` takes `(data,
    // window, app)` the same way on arm64.
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            crate::hooks::frames::Frames::at(
                abs(found.rva),
                abs(found.target.notify_rva),
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("settings page: no frame requests ({e})"));
            None
        }
    };
    let transitions =
        std::sync::Mutex::new(crate::ui::transitions::Transitions::new(frames.is_some()));
    // The dismiss stack: the entry's builder fills its config through `x8`, so it is called
    // through a thunk while its code (where the closure's vtable is read) stays its own;
    // `register(config, window, app)` takes it as it is.
    let dismiss = match scan.dismiss_stack() {
        // SAFETY: each address is the unique match of its locator in this image, and the thunk
        // calls the builder the arm64 way.
        Ok((build, register)) => unsafe {
            crate::hooks::dismiss::Dismiss::called_through(
                &crate::hooks::ProcessMemory,
                abs(build),
                thunk(build),
                abs(register),
                settings_page::on_dismiss,
            )
        }
        .or_else(|| {
            log.log("settings page: no dismiss stack (the builder's closure vtable is not read)");
            None
        }),
        Err(e) => {
            log.log(&format!("settings page: no dismiss stack ({e})"));
            None
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let host = match settings_host_of_process() {
        Ok(host) => host,
        Err(e) => return off(&e),
    };
    let page = settings_page::Page {
        fields: std::sync::Mutex::default(),
        builders,
        switches,
        host: host.clone(),
        frames,
        escape: crate::hooks::modal::escape_down,
        dismiss,
        viewport: crate::hooks::modal::client_height,
        transitions,
    };
    // SAFETY: each address is the unique match of its locator in this image (or a thunk calling
    // it), and the vtable is the one the row builder loads.
    let rows = unsafe {
        let function = |at: usize| std::mem::transmute::<usize, element::Two>(at);
        settings_sidebar::Sidebar::new(
            &crate::hooks::ProcessMemory,
            settings_sidebar::Functions {
                row: std::mem::transmute::<usize, settings_sidebar::RowFn>(row),
                push: function(abs(sidebar.target.push_rva)),
                push_grows: sidebar.target.push_grows,
                clone_context: clone_context.map(function),
                clone_weak: function(clone_weak),
            },
            abs(sidebar.target.row_vtable_rva),
            captures,
        )
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => return off(&format!("sidebar: {e:?}")),
    };
    let before = set.len();
    // SAFETY: the render is the unique match of its locator in this image; its entry takes the
    // arm64 call through a stub that moves `x8` first.
    let prepared = unsafe {
        settings_page::prepare(
            set,
            abs(found.render_rva),
            page_byte,
            page,
            hook_log.clone(),
        )
    }
    .and_then(|()| settings_sidebar::prepare_list_call(rows, host.clone(), hook_log.clone()));
    if let Err(e) = prepared {
        let _ = set.roll_back(before);
        return off(&e.to_string());
    }
    // The pane's title is a nicety: a miss logs its own line and nothing else.
    match scan.settings_title() {
        Ok(t) => {
            let at = set.len();
            // SAFETY: the header and the title function are unique matches of their locators in
            // this image; their entries take the arm64 calls through stubs that move `x8` first.
            if let Err(e) = unsafe {
                crate::hooks::settings_title::prepare(
                    set,
                    abs(t.rva),
                    abs(t.target.title_rva),
                    host,
                    hook_log,
                )
            } {
                let _ = set.roll_back(at);
                log.log(&format!("settings title: off ({e})"));
            }
        }
        Err(e) => log.log(&format!("settings title: off ({e})")),
    }
    Some(MacSettings {
        list_call: sidebar.rva,
        base,
        image_end,
    })
}

/// A prepared macOS settings section, to finish once its set is installed.
#[cfg(target_os = "macos")]
pub struct MacSettings {
    list_call: u32,
    base: usize,
    image_end: usize,
}

/// Points the sidebar's list call at PhoeCord's section, once the page render it opens is hooked.
#[cfg(target_os = "macos")]
pub fn start_macos_settings(log: &Logger, s: MacSettings) {
    // The Sessions, Experiments, Implicit Friends and QuestMaster pages ask their plugin in the
    // proxy for their window and take it back; unconnected, they would load forever.
    connect_plugin_pages(std::sync::Arc::new(|l: &str| Logger::from_env().log(l)));
    relay_windows();
    let site = s.base + s.list_call as usize;
    // SAFETY: `site` is the sidebar render's `blr` to the list's method in this client
    // (`SidebarList::Register` checked), and the section's state is prepared.
    match unsafe { crate::hooks::settings_sidebar::redirect_blr(site, s.image_end) } {
        Ok(()) => log.log(&format!(
            "settings sidebar: list caught at the render's blr (rva {:#x})",
            s.list_call
        )),
        Err(e) => log.log(&format!(
            "settings sidebar: not installed ({e}); PhoeCord's pages cannot be opened"
        )),
    }
}

/// The settings section's render and switch row functions from the structural locators (Linux
/// and macOS, where the Windows AOBs do not apply).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn structural_settings_page() -> Result<crate::locators::settings_page::SettingsPage, String> {
    let fns = match crate::structural::current().map(|s| s.targets.settings_page.clone()) {
        Some(Ok(fns)) => fns,
        Some(Err(e)) => return Err(format!("structural locator missed: {e}")),
        None => return Err("no structural locators on this build".to_owned()),
    };
    crate::locators::settings_page::SettingsPage::from_rvas(fns)
        .ok_or_else(|| "an rva does not fit".to_owned())
}

/// A prepared Linux settings section, to finish once its set is installed.
#[cfg(target_os = "linux")]
pub struct LinuxSettings {
    list_call: u32,
    /// The instruction that loads the call's register, its bytes and the register.
    load: (usize, Vec<u8>, u8),
    base: usize,
}

/// Points the sidebar's list call at PhoeCord's section, once the page render it opens is hooked.
#[cfg(target_os = "linux")]
pub fn start_linux_settings(log: &Logger, s: LinuxSettings) {
    let (load, bytes, reg) = s.load;
    // SAFETY: `load` loads the register of the sidebar render's list call of this client
    // (`SidebarList::Register` checked, `dyn_call_load` found it), and the section's state is
    // prepared.
    match unsafe { crate::hooks::settings_sidebar::redirect_dyn_call(load, &bytes, reg) } {
        Ok(()) => log.log(&format!(
            "settings sidebar: list caught at the render's call (rva {:#x}, load rva {:#x} redirected)",
            s.list_call,
            load - s.base
        )),
        Err(e) => log.log(&format!(
            "settings sidebar: not installed ({e}); PhoeCord's pages cannot be opened"
        )),
    }
}

/// The user or channel menu of a grow-mode build on Linux, as `entry::grow_target` on Windows: the
/// grow its builder calls (`<menu>_menu_push`), the pass it hands its finished Vec to
/// (`<menu>_menu_rows`) and its anchor. `found` reads a structural name as an absolute address.
#[cfg(target_os = "linux")]
fn grow_target(
    kind: phoecord_core::MenuKind,
    ids: crate::hooks::context_menu::IdSource,
    anchor_id: Option<&'static str>,
    found: &dyn Fn(&str) -> Option<Result<usize, String>>,
) -> Result<crate::hooks::context_menu::MenuTarget, String> {
    use crate::hooks::context_menu::{Anchor, Grow, MenuTarget};
    use phoecord_core::MenuKind;
    let name = kind.name();
    let get = |what: &str| match found(&format!("{name}_menu_{what}")) {
        Some(Ok(at)) => Ok(at),
        Some(Err(e)) => Err(format!("no {what}: {e}")),
        None => Err(format!("no {what}: not located")),
    };
    let anchor = match kind {
        MenuKind::User => Anchor::Ids(crate::ui::context_menu::USER_GROW_ANCHORS),
        MenuKind::Channel => Anchor::Vtable(get("anchor")?),
        _ => return Err("no grow-mode anchor for this menu".into()),
    };
    Ok(MenuTarget {
        kind,
        push: get("push")?,
        after_anchor: 0,
        anchor_id,
        ids,
        hide: None,
        grows: Some(Grow {
            pass: Some(get("rows")?),
            anchor,
        }),
    })
}

/// The 2.0.x server menu's record-to-item pass and the client's allocator, for a build whose server
/// builder has no push helper (`hooks::context_menu::Records`); `found` reads a structural name
/// as an absolute address.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
pub fn server_records(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    found: &dyn Fn(&str) -> Option<Result<usize, String>>,
) -> Result<crate::hooks::context_menu::Records, String> {
    use crate::hooks::context_menu::{Records, record_pass_size};
    let entry = match found("server_menu_records") {
        Some(Ok(entry)) => entry,
        Some(Err(e)) => return Err(format!("no record pass: {e}")),
        None => return Err("no record pass: not located".into()),
    };
    let size = record_pass_size(&crate::hooks::ProcessMemory, entry)
        .ok_or("the record pass multiplies by no record size")?;
    if crate::ui::context_menu::RecordShape::server(size).is_none() {
        return Err(format!(
            "its records are {size:#x} bytes, a size no build was read with"
        ));
    }
    let allocator = scan.allocator().map_err(|e| format!("no allocator: {e}"))?;
    Ok(Records {
        entry,
        size,
        alloc: base + allocator.rva as usize,
        dealloc: base + allocator.target.dealloc_rva as usize,
    })
}

/// The menu of a group chat in the DM list (#1584) gets the user menu's entries that need no
/// user (PinDMs'), on a build whose menu builders inline their push. Call after
/// `context_menu::prepare`, before `set` is installed.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
pub fn hook_group_menu(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    found: &dyn Fn(&str) -> Option<Result<usize, String>>,
) {
    let at = |name: &str| found(name).unwrap_or_else(|| Err("not located".into()));
    let hooked = at("group_menu_builder").and_then(|builder| {
        let anchor = at("group_menu_anchor")?;
        // SAFETY: the unique match of the group chat menu's builder in this image, checked to be
        // hookable, with the signature the detour has.
        unsafe { crate::hooks::context_menu::hook_group_builder(set, builder, anchor) }
            .map_err(|e| e.to_string())
    });
    match hooked {
        Ok(()) => log.log("context menu: group chat menu builder hooked; PinDMs' entries go there"),
        Err(e) => log.log(&format!(
            "context menu: a group chat's menu gets no entries ({e})"
        )),
    }
}

/// The context menus on Linux (3.4.4) and macOS arm64 (P.89): plugin entries in the client's
/// message, user, channel and server menus, prepared into `set` with the other UI hooks (on Linux
/// the message menu's build call is redirected at once, as on Windows; on macOS its build
/// function is detoured with the rest). Its entries and clicks go to the proxy. A deleted
/// message's menu keeps its actions (no unwind lookup on Linux or macOS yet). Returns the menus'
/// names when any is prepared.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn prepare_unix_menus(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Option<String> {
    use crate::hooks::context_menu::{self, IdSource, MenuSink, MenuTarget};
    use crate::ui::context_menu as layout;
    use phoecord_core::MenuKind;
    let Some(menus) = layout::for_build(Some(scan.build)) else {
        log.log(&format!(
            "context menu: off (no menu layout for build {})",
            scan.build
        ));
        return None;
    };
    // A build whose builders inline `Vec<MenuItem>::push` (2.0.101652, task 2.4.34): the push
    // names are the client's grow, and PhoeCord's records go into the finished Vecs. Grow mode has
    // System V entries (Linux) and no arm64 ones yet.
    let grows = crate::structural::layouts()
        .is_some_and(|l| l.menu_push_grows.as_ref().ok() == Some(&true));
    if grows {
        if cfg!(target_os = "macos") {
            log.log(
                "context menu: off (the menu builders inline their push; no arm64 entries yet)",
            );
            return None;
        }
        log.log("context menu: the menu builders inline their push; PhoeCord's entries go into the built menus");
    }
    let found = |name: &str| {
        crate::structural::current()
            .and_then(|s| s.rva(name))
            .map(|r| r.map(|rva| base + rva as usize))
    };
    let mut targets = Vec::new();
    match scan.message_menu() {
        Ok(f) if grows => targets.push(MenuTarget {
            kind: MenuKind::Message,
            push: base + f.rva as usize,
            after_anchor: 0,
            anchor_id: Some(layout::MESSAGE_ANCHOR_ID),
            ids: IdSource::BuildCall(base + f.target.build_call_rva as usize, menus.context),
            hide: None,
            grows: Some(context_menu::Grow {
                pass: None,
                anchor: context_menu::Anchor::Ids(&[layout::MESSAGE_ANCHOR_ID]),
            }),
        }),
        Ok(f) => targets.push(MenuTarget {
            kind: MenuKind::Message,
            push: base + f.rva as usize,
            after_anchor: f
                .target
                .after_anchor_rva
                .map_or(0, |rva| base + rva as usize),
            anchor_id: Some(layout::MESSAGE_ANCHOR_ID),
            ids: IdSource::BuildCall(base + f.target.build_call_rva as usize, menus.context),
            hide: None,
            grows: None,
        }),
        Err(e) => log.log(&format!("context menu: message menu off ({e})")),
    }
    for (kind, at) in [
        (MenuKind::User, menus.user),
        (MenuKind::Channel, Some(menus.channel)),
        (MenuKind::Server, Some(menus.server)),
    ] {
        let ids = match (kind, at) {
            (MenuKind::User, closure) => match scan.user_menu_builder() {
                Ok(rva) => IdSource::BuilderArgs(base + rva as usize),
                Err(e) => match closure {
                    Some(c) => IdSource::Closure(c),
                    None => {
                        log.log(&format!("context menu: user menu off ({e})"));
                        continue;
                    }
                },
            },
            // Discord 2.0.x's server menu: PhoeCord's entries in one submenu, clicks through the
            // menu's id dispatcher (2.4.33), as on Windows.
            (MenuKind::Server, closure) => {
                match (found("server_menu_dispatch"), found("server_menu_submenu")) {
                    (Some(Ok(entry)), Some(Ok(submenu))) => IdSource::Dispatcher {
                        entry,
                        submenu,
                        // Filled in below on a build with no push helper.
                        records: None,
                    },
                    (Some(Ok(_)), miss) => {
                        let why = match miss {
                            Some(Err(e)) => e,
                            _ => "not located".to_owned(),
                        };
                        log.log(&format!(
                            "context menu: server menu off (no submenu builder: {why})"
                        ));
                        continue;
                    }
                    _ => match closure {
                        Some(c) => IdSource::Closure(c),
                        None => continue,
                    },
                }
            }
            (_, Some(c)) => IdSource::Closure(c),
            (_, None) => continue,
        };
        let anchor_id = match ids {
            IdSource::Dispatcher { .. } => Some(layout::SERVER_ANCHOR_ID),
            IdSource::BuilderArgs(_) => Some(layout::USER_SECTION_ANCHOR_ID),
            _ => None,
        };
        // Grow mode (Linux): the user and channel menus get their records at their rows pass.
        #[cfg(target_os = "linux")]
        if grows && kind != MenuKind::Server {
            match grow_target(kind, ids, anchor_id, &found) {
                Ok(t) => targets.push(t),
                Err(e) => log.log(&format!("context menu: {} menu off ({e})", kind.name())),
            }
            continue;
        }
        match scan.context_menu(kind) {
            Ok(f) => targets.push(MenuTarget {
                kind,
                push: base + f.rva as usize,
                after_anchor: base + f.target.after_anchor_rva as usize,
                anchor_id,
                ids,
                hide: None,
                grows: None,
            }),
            // The server menu with no push helper (Linux 2.0.101652): its PhoeCord record goes into
            // its finished records, as on Windows.
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Err(e) if matches!(ids, IdSource::Dispatcher { .. }) => {
                let IdSource::Dispatcher { entry, submenu, .. } = ids else {
                    continue;
                };
                match server_records(scan, base, &found) {
                    Ok(records) => {
                        log.log(&format!(
                            "context menu: server menu without a push helper ({e}); its PhoeCord record goes into its {:#x}-byte records",
                            records.size
                        ));
                        targets.push(MenuTarget {
                            kind,
                            push: 0,
                            after_anchor: 0,
                            anchor_id,
                            ids: IdSource::Dispatcher {
                                entry,
                                submenu,
                                records: Some(records),
                            },
                            hide: None,
                            grows: None,
                        });
                    }
                    Err(why) => {
                        log.log(&format!("context menu: server menu off ({e}; and {why})"));
                    }
                }
            }
            Err(e) => log.log(&format!("context menu: {} menu off ({e})", kind.name())),
        }
    }
    if targets.is_empty() {
        return None;
    }
    let names = targets
        .iter()
        .map(|t| t.kind.name())
        .collect::<Vec<_>>()
        .join(", ");
    // Which user menus are a voice row's: FakeDeafen's entry is only in your own (P.98).
    match crate::structural::layouts().map(|l| &l.voice_menu) {
        Some(Ok(at)) => context_menu::know_voice_menus(*at),
        miss => log.log(&format!(
            "context menu: no Fake deafen entry in your own voice row's menu ({})",
            miss.and_then(|m| m.as_ref().err())
                .map_or("no structural layouts", String::as_str)
        )),
    }
    if let Some(Ok(at)) = crate::structural::layouts().map(|l| &l.voice_menu_channel) {
        context_menu::know_voice_channels(*at);
    }
    let sink: std::sync::Arc<dyn MenuSink> = match pipe::current_pipe_name() {
        Ok(name) => std::sync::Arc::new(IpcMenu(name)),
        Err(e) => {
            log.log(&format!("context menu: off (cannot name the socket: {e})"));
            return None;
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let icons = crate::structural::current()
        .map(|s| &s.targets.layouts)
        .filter(|l| l.menu_item_size.as_ref().ok() == Some(&menus.item_size))
        .and_then(|l| l.menu_icon.clone().ok())
        .map(|icon| {
            log.log(&format!(
                "context menu: entry icons on ({} client icons)",
                icon.names.len()
            ));
            context_menu::MenuIcons {
                fields: crate::ui::context_menu::IconFields::of(&icon),
                id: Box::new(move |name| icon.id(name)),
            }
        });
    let before = set.len();
    // SAFETY: every target is the unique match of its locator inside this image; the entries
    // take System V arguments on Linux and AAPCS64 arguments on macOS.
    match unsafe { context_menu::prepare(set, targets, menus.item_size, icons, sink, hook_log) } {
        Ok(()) => {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            if grows {
                hook_group_menu(log, set, &found);
            }
            Some(names)
        }
        Err(e) => {
            let _ = set.roll_back(before);
            log.log(&format!("context menu: not installed ({e})"));
            None
        }
    }
}

/// The 2.4.23 plugins' client patches on Linux (3.4.4, `hooks::tweaks`): each switch the user
/// turned on, from the structural locators, checked whole and written with the other threads
/// held. `base` is the load bias, `image` the client's mapped range. Whether any is in place.
#[cfg(target_os = "linux")]
pub fn install_linux_tweaks(log: &Logger, base: usize, image: std::ops::Range<usize>) -> bool {
    use crate::hooks::tweaks;
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return false;
    }
    let wanted = match Config::load(&paths.config) {
        Ok(cfg) => tweaks::wanted(&cfg),
        Err(e) => {
            log.log(&format!(
                "tweaks: off ({} not readable: {e:#})",
                paths.config.display()
            ));
            return false;
        }
    };
    if wanted.is_empty() {
        return false;
    }
    let Some(found) = crate::structural::current().map(|s| &s.targets.tweaks) else {
        for s in wanted {
            log.log(&format!(
                "{}: {} off (no structural locators on this build)",
                s.plugin(),
                s.label()
            ));
        }
        return false;
    };
    let mut on = false;
    for s in wanted {
        let applied = s.patches(found).and_then(|patches| {
            // SAFETY: `image` and `base` are the running client's, and `patches` what the
            // structural locators found on this build; every site is checked before any write.
            unsafe { tweaks::apply_all(image.clone(), base, &patches) }
                .map(|()| patches)
                .map_err(|e| e.to_string())
        });
        match applied {
            Ok(patches) => {
                on = true;
                if s == tweaks::Switch::ComposerGift {
                    crate::hooks::chat_bar::GIFT_HIDDEN
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let sites: Vec<String> = patches.iter().map(|p| format!("{:#x}", p.site)).collect();
                log.log(&format!(
                    "{}: {} on (rva {})",
                    s.plugin(),
                    s.label(),
                    sites.join(", ")
                ));
            }
            Err(e) => log.log(&format!("{}: {} off ({e})", s.plugin(), s.label())),
        }
    }
    on
}

/// The client's text field, or why it is a label on this launch. On macOS it is one until a live
/// test ([`crate::hooks::skip`], `text_fields`).
///
/// The field's constructor (`cx.new`, `(app, window)` with the entity out), the element over it,
/// its `into_any_element` and `FieldState::value` return through the slot, which arm64 passes in
/// `x8`: each is called through a thunk there. `Entity::read` returns a pointer and
/// `__rust_dealloc` nothing, so they are called as they are.
fn text_inputs(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Result<crate::hooks::input::Inputs, String> {
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("text_fields") {
        return Err(why);
    }
    let bar_len = crate::hooks::input::bar_len_for_build(Some(scan.build))
        .ok_or("the text field's size is not known on this build")?;
    let input = scan.element_input().map_err(|e| e.to_string())?;
    let abs = |rva: u32| base + rva as usize;
    let slot = |rva: u32| crate::hooks::element::returns_through_slot(abs(rva));
    // SAFETY: each address is the unique match of that function's locator in this image, or a
    // thunk calling it the arm64 way.
    Ok(unsafe {
        crate::hooks::input::Inputs::at(
            slot(input.rva),
            slot(input.target.bar_rva),
            slot(input.target.into_any_rva),
            abs(input.target.read_rva),
            slot(input.target.value_rva),
            abs(input.target.dealloc_rva),
            bar_len,
        )
    })
}

/// The modals plugins open (2.3.12): registered in an in-process launch, when the style and click
/// functions it draws with are found (the text field and the frame functions are optional: without
/// them a field is only a label, and Escape is seen at the next render of the root view).
pub fn modal_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{click, element, frames, modal};
    let abs = |rva: u32| base + rva as usize;
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("modal: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_text(abs(text.rva))
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    match text_inputs(scan, base) {
        Ok(inputs) => builders = builders.with_inputs(inputs),
        Err(e) => log.log(&format!("modal: no text fields ({e})")),
    }
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("modal: pictures as links ({e})")),
    }
    match located_icons(base) {
        Ok(icons) => builders = builders.with_icons(icons),
        Err(e) => log.log(&format!("modal: icons as text ({e})")),
    }
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // On the proxy transport the plugins run in the proxy: what the user does with their
    // windows goes back over the pipe, and their windows come in over it.
    let deliver: modal::Deliver = std::sync::Arc::new(|said| {
        let said = crate::lost_hooks::own(crate::ui::safe_mode::own(said));
        if said.is_empty() {
            return;
        }
        match in_process() {
            Some(transport) => transport.modal_said(said),
            None => relay_said(said),
        }
    });
    // The Sessions, Experiments, Implicit Friends and QuestMaster settings pages open their plugin's
    // window and answer it.
    connect_plugin_pages(hook_log.clone());
    relay_windows();
    let memory = || crate::hooks::ProcessMemory;
    let modals = crate::ui::modal::shared();
    // SAFETY: the builders are the client's own, and the client is only given to the view-render
    // wrap, on the root view's render.
    let routed = match scan.frame_requests() {
        Ok(found) => {
            // SAFETY: as above.
            let frames = unsafe {
                frames::Frames::at(
                    abs(found.rva),
                    abs(found.target.notify_rva),
                    found.target.callbacks,
                )
            };
            // A plugin opens its modal on its own thread: a click watches the next frames for
            // it (2.4.10).
            frames::set_poller(frames, modal::redraw_if_wanted);
            // A window with no click to watch from (a row's or a profile picture's), or one the
            // proxy sends after the watch ended, is drawn too: a flag read once a frame.
            frames::add_task(|app, _window| {
                modal::redraw_if_wanted(app);
            });
            let redraw = modal::FrameRedraw::new(frames, memory());
            let client =
                unsafe { modal::WrapClient::new(builders, memory(), redraw, modal::escape_down) };
            register_modals(
                hooks,
                modals,
                std::sync::Arc::new(client),
                deliver,
                hook_log,
            )
        }
        Err(e) => {
            log.log(&format!(
                "modal: no frame requests ({e}): Escape waits for a render"
            ));
            let client = unsafe {
                modal::WrapClient::new(builders, memory(), modal::NoFrames, modal::escape_down)
            };
            register_modals(
                hooks,
                modals,
                std::sync::Arc::new(client),
                deliver,
                hook_log,
            )
        }
    };
    if !routed {
        log.log("modal: clicks not routed");
    }
    log.log("modal: the root view is hooked for plugin modals, once the detour is in");
}

/// Puts the modal hook on the root view and routes its clicks; whether the route took.
pub fn register_modals<C: crate::hooks::modal::ModalClient>(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    modals: std::sync::Arc<std::sync::Mutex<crate::ui::modal::Modals>>,
    client: std::sync::Arc<C>,
    deliver: crate::hooks::modal::Deliver,
    log: crate::hooks::guard::LogFn,
) -> bool {
    let surface = crate::hooks::modal::Surface::new(modals, client, deliver);
    crate::hooks::modal::add(hooks, surface.clone(), log);
    crate::hooks::modal::route(surface)
}

/// Gives the plugins' settings pages their way to ask a plugin for its window and to answer it.
pub fn connect_plugin_pages(log: crate::hooks::guard::LogFn) {
    crate::ui::plugin_pages::set_log(log);
    crate::ui::plugin_pages::connect(
        std::sync::Arc::new(|plugin, entry| {
            use crate::hooks::menu_sink::MenuSink as _;
            let click = phoecord_transport::menu::MenuClick::SettingsPage;
            // The plugin may take its time (a request to Discord, IPC): never on the UI thread.
            let _ = std::thread::Builder::new()
                .name("phoecord-settings-page".into())
                .spawn(move || LazyMenu.click(plugin, entry, click));
        }),
        std::sync::Arc::new(|said| match in_process() {
            Some(transport) => transport.modal_said(said),
            None => relay_said(said),
        }),
    );
}

/// Sends the proxy what the user did with its plugins' windows, off the UI thread.
pub fn relay_said(said: Vec<crate::ui::modal::Outgoing>) {
    let spawned = std::thread::Builder::new()
        .name("phoecord-modal-relay".into())
        .spawn(move || {
            let msgs: Vec<Msg> = said
                .iter()
                .filter_map(|one| crate::ipc::modal_event(one.plugin(), &one.event()))
                .collect();
            let sent = pipe::current_pipe_name().and_then(|name| pipe::send_all(&name, &msgs));
            if let Err(e) = sent {
                Logger::from_env().log(&format!("modal: the proxy was not told ({e})"));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("modal: no thread to tell the proxy ({e})"));
    }
}

/// Takes the windows the proxy's plugins open and close (`modal.poll`) and gives them to the
/// modal surface, and the links they go to. Ends when this process turns out to run the plugins itself. A proxy that came
/// late or was started anew is told first who this client is ([`crate::report`]).
pub fn relay_windows() {
    use phoecord_transport::modal::ModalSink;
    // Asked for by the settings pages and by the windows' surface: one poller.
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let Ok(name) = pipe::current_pipe_name() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("phoecord-modal-poll".into())
        .spawn(move || {
            let sink = crate::ui::modal::SharedSink;
            let mut id = 0;
            let mut told = crate::report::Told::default();
            while in_process().is_none() {
                id += 1;
                match told.request(&name, crate::report::kept(), &Msg::ModalPoll { id }) {
                    Ok(Msg::ModalOp {
                        op: Some(crate::ipc::ModalOp::Open { plugin, modal }),
                        ..
                    }) => {
                        let modal: phoecord_core::Modal = modal.into();
                        // What a card says must not get lost where none can be drawn.
                        let text = modal.card.then(|| crate::card_call::text_of(&modal));
                        if let Err(e) = sink.open(&plugin, modal) {
                            Logger::from_env().log(&format!("modal: {plugin}: {e}"));
                            if let Some((title, text)) = text {
                                phoecord_transport::host::desktop_notify(&title, &text);
                            }
                        }
                    }
                    Ok(Msg::ModalOp {
                        op: Some(crate::ipc::ModalOp::Close { plugin, modal }),
                        ..
                    }) => sink.close(&plugin, &modal),
                    Ok(Msg::ModalOp {
                        op:
                            Some(crate::ipc::ModalOp::Link {
                                plugin,
                                url,
                                account,
                                several,
                            }),
                        ..
                    }) => {
                        if let Err(e) = open_link(&plugin, &url, account, several) {
                            Logger::from_env().log(&format!("client link: {plugin}: {e}"));
                        }
                    }
                    Ok(Msg::ModalOp {
                        op: Some(crate::ipc::ModalOp::Toast { kind, text, title }),
                        ..
                    }) => {
                        use crate::ipc::WireToast;
                        use phoecord_plugins::outside::{Toast, ToastKind};
                        let kind = match kind {
                            WireToast::Wait => ToastKind::Wait,
                            WireToast::Success => ToastKind::Success,
                            WireToast::Critical => ToastKind::Critical,
                        };
                        let toast = Toast { kind, text, title };
                        // Drawn here or, where the overlay is off, a desktop notification.
                        if !crate::hooks::overlay::toaster(None, &toast) {
                            phoecord_transport::host::desktop_notify(&toast.title, &toast.text);
                        }
                    }
                    Ok(_) => {}
                    // No proxy (yet): ask again later.
                    Err(_) => std::thread::sleep(Duration::from_secs(2)),
                }
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("modal: no thread for the proxy's windows ({e})"));
    }
}

/// Goes to the place a plugin in the proxy asked for.
fn open_link(plugin: &str, url: &str, account: u64, several: bool) -> Result<(), String> {
    use phoecord_transport::client_link::{Asked, ClientLinkSink};
    let link = phoecord_core::client_link::ClientPlace::parse(url)
        .ok_or("not a link to a Discord channel, message or profile")?;
    let asked = Asked {
        link,
        account,
        several,
    };
    crate::client_link::Here.go(plugin, asked)
}

/// Whether a plugin that draws in the message rows is on at start.
fn message_rows_wanted(config: &phoecord_transport::config::Config) -> bool {
    let marks = header_marks_on(config);
    // Linux draws WhoReacted in the client's own reaction buttons.
    let reactions = !cfg!(target_os = "linux") && config.is_enabled("who_reacted");
    [
        "message_logger",
        "translate",
        "show_timeout_duration",
        "irc_colors",
        "edit_users",
        "staff_tags",
        "anti_rickroll",
        "fake_nitro",
        "user_messages_pronouns",
        "reply_timestamp",
        "shiki_codeblocks",
    ]
    .iter()
    .any(|id| config.is_enabled(id))
        || marks.0
        || marks.1
        || role_colors_on(config)
        || reactions
}

/// MessageLogger's message rows (2.3.4) and Translate's accessory under them (2.4.9):
/// registered only when one of the two plugins is on at start and the functions they build with
/// are found.
pub fn message_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::message_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !message_rows_wanted(&config) {
        return;
    }
    // On its own hook: the red text needs none of the row's builders.
    body_tint_hook(base, log, &config);
    // The header's name on 2.0.x, whose headers are UI nodes: its own hooks too.
    header_nodes_hook(base, log, &config);
    pending_delete_hook(base, log, &config);
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("message rows: off ({e})"));
            return;
        }
    };
    // The row's lines are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("message rows: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    // Strike-through and history on hover, apart: without them every line is shown unstyled. Only
    // with the style's layout: they write at its offsets.
    let styling = scan
        .element_styling()
        .and_then(|styling| scan.element_layout().map(|_| styling));
    let builders = match styling {
        Ok(found) => {
            // SAFETY: each address is the unique match of that function's locator in this image.
            let styling = unsafe {
                crate::hooks::element::Styling::at(
                    base + found.rva as usize,
                    base + found.target.interactivity_rva as usize,
                    base + found.target.default_style_rva as usize,
                    base + found.target.alloc_rva as usize,
                )
            };
            builders.with_styling(styling)
        }
        Err(e) => {
            log.log(&format!("message rows: unstyled ({e})"));
            builders
        }
    };
    let lang = crate::ui::settings::language(&config);
    // The 2.4.9 row, drawn with the UI kit: it needs the style functions and their layout, else
    // the older marks and lines below are drawn.
    if builders.styling.is_some() {
        row_ui_surface(hooks, scan, base, log, builders, &config, &lang);
        return;
    }
    // SAFETY: the builders are the client's own, and `add` puts the hook on `RowView`'s render
    // only.
    unsafe {
        message_row::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            phoecord_i18n::Localizer::new(&lang),
            message_row::logged,
        );
        // After the marks, so they stay inside the row the translation goes under.
        message_row::add_translations(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            phoecord_i18n::Localizer::new(&lang),
            message_row::translated,
        );
    }
}

/// MessageClickActions' click and Backspace on a message row (2.4.18): registered only when
/// `message_click_actions` is on at start and the element, style and click functions are found;
/// it hooks `RowView`'s render. A click that can do something goes to the plugin on a thread of
/// its own.
pub fn message_click_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::message_click;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("message_click_actions") {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("message_clicks") {
        return log.log(&format!("message row clicks: off ({why})"));
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, styling, clicks))
    })();
    let (found, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("message row clicks: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    // The client's own reply and edit commands, for the double click; without them the plugin
    // still deletes, and `Host::message_command` says why it cannot reply or edit.
    match crate::structural::current().map(|s| &s.targets.pane_commands) {
        Some(Ok(found)) => {
            crate::hooks::message_command::shared().configure(
                base + found.reply,
                base + found.edit,
                found.pane_type,
                found.ref_counts,
            );
            log.log("message row clicks: reply and edit commands found");
            if found.ref_counts.is_none() {
                log.log("message row clicks: the app's reference counts are not located on this build: a chat pane is told by its type only");
            }
        }
        Some(Err(e)) => log.log(&format!("message row clicks: no reply or edit ({e})")),
        None => log.log("message row clicks: no reply or edit (no structural locators)"),
    }
    let shared = message_click::RowClicks::new(|press| {
        // A double click without Backspace can only reply or edit (no REST): decided and carried
        // out here, in the click's listener, which has the window and app the client's own
        // commands need. Anything else may call REST: never on the UI thread.
        if !press.backspace
            && let Some((window, app)) = crate::hooks::click::last_context()
            && crate::hooks::message_command::shared().is_configured()
        {
            // This listener's own app says which pane handles are its own, before one is used.
            let commands = crate::hooks::message_command::shared();
            if !commands.learn(&crate::hooks::ProcessMemory, app) && commands.counts_located() {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    Logger::from_env().log(
                        "message row clicks: the app's reference counts cannot be read where this build keeps them: a chat pane is told by its type only",
                    );
                });
            }
            match in_process() {
                Some(transport) => {
                    if let Err(e) = transport.message_click(&press) {
                        Logger::from_env().log(&format!("message row clicks: {e}"));
                    }
                }
                // Through the proxy the plugin runs there: it answers with the commands, which
                // are queued here for this listener to run.
                None => match message_click_waiting(press) {
                    Ok(commands) => queue_message_commands(&commands),
                    Err(e) => say_row_click_failed(&e),
                },
            }
            // SAFETY: inside a click listener the client called, on its UI thread, with this
            // window and app; the commands' addresses are the structural locator's.
            unsafe { commands.run_pending(window, app, &|line| Logger::from_env().log(line)) };
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("phoecord-row-click".into())
            .spawn(move || {
                let sent = match in_process() {
                    Some(transport) => transport.message_click(&press),
                    // A delete (or a reply or edit with no listener to run it): the proxy's
                    // plugin deletes through REST; a command it asks for has nowhere to run.
                    None => message_click_to_proxy(&press).map(|commands| {
                        if !commands.is_empty() {
                            say_row_click_failed(
                                "a reply or edit came back outside the click's listener; not run",
                            );
                        }
                    }),
                };
                if let Err(e) = sent {
                    Logger::from_env().log(&format!("message row clicks: {e}"));
                }
            });
        if let Err(e) = spawned {
            Logger::from_env().log(&format!("message row clicks: no thread ({e})"));
        }
    });
    if !shared.route() {
        return log.log("message row clicks: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("message row clicks: on (double click, Backspace)");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `RowView`'s render
    // only.
    unsafe {
        message_click::add(hooks, crate::hooks::ProcessMemory, builders, shared, out);
    }
}

/// PlatformIndicators on the member list (2.4.9): registered only when `platform_indicators` is
/// on at start and the element functions (with their layout, to pin and colour) are found.
pub fn member_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::member_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("platform_indicators")
        || !plugin_flag(&config, "platform_indicators", "list", true)
    {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("member rows: off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("member rows: off ({e})")),
    };
    // Pinned pills need the style functions and their layout; without them nothing is drawn.
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("member rows: off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    log.log("member rows: platform indicators on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `MemberRowView`'s
    // render only.
    unsafe {
        member_row::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            member_row::presence,
        );
    }
}

pub fn name_icons_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::name_icons;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    // Where the row builder is found, the client draws its own crown and none is pinned.
    let crown = config.is_enabled("force_owner_crown") && !owner_crown_hook(scan, base, log);
    let on = crate::ui::name::On {
        show_me_your_name: config.is_enabled("show_me_your_name"),
        force_owner_crown: crown,
        // ShowHiddenThings' timeout mark (P.3).
        show_hidden_things: config.is_enabled("show_hidden_things"),
    };
    // BetterActivities' activity icons (P.70), with `memberList` on.
    let table = config.plugins.get("better_activities");
    let flag = |key: &str| {
        table
            .and_then(|t| t.get(key))
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    };
    let activities = (config.is_enabled("better_activities") && flag("memberList")).then(|| {
        let size = table
            .and_then(|t| t.get("iconSize"))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
        name_icons::ActivityRow {
            model: phoecord_plugins::better_activities::shared_activities(),
            options: phoecord_plugins::better_activities::IconOptions {
                special_first: flag("specialFirst"),
                render_gifs: flag("renderGifs"),
            },
            size: name_icons::icon_size(size),
        }
    });
    if !on.force_owner_crown && !on.show_hidden_things && activities.is_none() {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("names: member list off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("names: member list off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("names: member list off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    if activities.is_some() {
        // BetterActivities' pictures are the client's image element.
        match located_images(scan, base) {
            Ok(images) => builders = builders.with_images(images),
            Err(e) => log.log(&format!("names: activity pictures off, glyphs only ({e})")),
        }
    }
    log.log(&format!(
        "names: member list marks on (crown: {}, timeouts: {}, activities: {})",
        on.force_owner_crown,
        on.show_hidden_things,
        activities.is_some()
    ));
    // SAFETY: the builders are the client's own, and `add` puts the hook on `MemberRowView`'s
    // render only.
    unsafe {
        name_icons::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            phoecord_plugins::names::shared_names(),
            phoecord_plugins::show_hidden_things::shared_hidden(),
            on,
            activities,
        );
    }
}

/// UserVoiceShow's speaker icon in the member list (2.4.27) and the DM list (P.82), registered when `user_voice_show` is on at start and the element functions (with their layout, to pin) are found.
pub fn voice_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::voice_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("user_voice_show")
        || !plugin_flag(&config, "user_voice_show", "showInMemberList", true)
    {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("voice icon: member list off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("voice icon: member list off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("voice icon: member list off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    log.log("voice icon: speaker in the member list on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `MemberRowView`'s
    // render only.
    unsafe {
        voice_row::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            Box::new({
                let voice = phoecord_plugins::user_voice_show::shared_voice();
                move |user| voice.icon_of(user)
            }),
        );
    }
    log.log("voice icon: speaker in the DM list on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `DmRowView`'s render
    // only.
    unsafe {
        crate::hooks::voice_dm::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            Box::new({
                let voice = phoecord_plugins::user_voice_show::shared_voice();
                move |channel| voice.dm_icon(channel)
            }),
        );
    }
}

/// How long a server's counts asked of the proxy are kept before they are asked again, and how
/// soon a server the proxy knows nothing of is asked about again.
const MEMBER_COUNTS_STALE: Duration = Duration::from_secs(60);
const MEMBER_COUNTS_RETRY: Duration = Duration::from_secs(10);

/// MemberCount's counts on the server list's tooltip (P.81), registered when `member_count` is on
/// at start and the tooltip's render and the element functions (with their layout, to compose)
/// are found. On a proxy launch the plugin that has the exact counts runs in the proxy: they are
/// asked of it over the pipe, off the UI thread, and the tooltip draws what it last got.
pub fn member_count_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use phoecord_plugins::member_count::{Counts, shared_counts};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("member_count") {
        return;
    }
    let guild = match crate::structural::current().map(|s| &s.targets.server_tooltip) {
        Some(Ok(found)) => found.guild,
        Some(Err(e)) => return log.log(&format!("member count: tooltip off ({e})")),
        None => return log.log("member count: tooltip off (no structural locators)"),
    };
    if let Err(e) = scan.view_render(crate::found::View::ServerTooltip) {
        return log.log(&format!("member count: tooltip off ({e})"));
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("member count: tooltip off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("member count: tooltip off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("member count: tooltip off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let fetch = |guild: u64| {
        let name = pipe::current_pipe_name().ok()?;
        match pipe::request(&name, &Msg::MembersGet { id: 1, guild }).ok()? {
            Msg::MembersValue {
                members, online, ..
            } => {
                Some((members.is_some() || online.is_some()).then_some(Counts { members, online }))
            }
            _ => None,
        }
    };
    // The tooltip is drawn when the pointer rests on the server, before the first answer.
    let remote = match crate::hooks::ask::spawn_telling(
        "phoecord-member-counts",
        MEMBER_COUNTS_STALE,
        MEMBER_COUNTS_RETRY,
        fetch,
        |_, last: Option<Counts>, answer| {
            if last != answer {
                crate::hooks::element_rules::refresh::want_frame();
            }
        },
    ) {
        Ok(asked) => Some(asked),
        Err(e) => {
            log.log(&format!("member count: no thread to ask the proxy ({e})"));
            None
        }
    };
    let local = shared_counts();
    let counts: crate::hooks::server_tooltip::CountsOf = Box::new(move |guild| {
        let here = local.of(guild).unwrap_or_default();
        // What the proxy knows wins: it has the exact counts, this process only the gateway's.
        let there = remote
            .as_ref()
            .and_then(|asked| asked.get(guild, std::time::Instant::now()))
            .unwrap_or_default();
        let merged = Counts {
            members: there.members.or(here.members),
            online: there.online.or(here.online),
        };
        (merged != Counts::default()).then_some(merged)
    });
    let lang = crate::ui::settings::language(&config);
    log.log("member count: counts in the server tooltip on");
    // SAFETY: the builders are the client's own, `guild` is the offset the locator found, and
    // `add` puts the hook on the tooltip's render only.
    unsafe {
        crate::hooks::server_tooltip::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            guild,
            counts,
            crate::hooks::server_tooltip::separator(&lang),
        );
    }
}

/// PinDMs' pin on a DM row (2.3.19), or its category sections: a header above each category's
/// first DM and the DMs of a collapsed one left out. Registered only when `pin_dms` is on at
/// start and the element functions (with their layout, to pin) are found; the headers' clicks
/// need the click functions, without which they are drawn without them.
pub fn dm_pin_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    let on = lists_on();
    if !on.pin_dms {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("pin_dms: pin on DM rows off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("pin_dms: pin on DM rows off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("pin_dms: pin on DM rows off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let headers = pin_headers_on();
    let mut builders = builders;
    if headers {
        match scan.frame_requests() {
            // SAFETY: each address is the unique match of that function's locator in this image.
            Ok(found) => crate::hooks::lists::set_frames(unsafe {
                crate::hooks::frames::Frames::at(
                    base + found.rva as usize,
                    base + found.target.notify_rva as usize,
                    found.target.callbacks,
                )
            }),
            Err(e) => log.log(&format!(
                "pin_dms: header clicks without frame requests ({e})"
            )),
        }
        match scan.element_clicks() {
            Ok(clicks) => {
                // SAFETY: each address is the unique match of that function's locator in this
                // image.
                builders = builders.with_clicks(unsafe {
                    crate::hooks::click::Clicks::at(
                        base + clicks.target.interactivity_rva as usize,
                        base + clicks.target.alloc_rva as usize,
                    )
                });
                let routed = crate::hooks::lists::route_headers(
                    phoecord_plugins::pin_dms::shared_pins(),
                    |entry, channel| {
                        let click = phoecord_transport::menu::MenuClick::User {
                            user_id: 0,
                            guild_id: None,
                            channel_id: Some(channel),
                        };
                        let _ = std::thread::Builder::new()
                            .name("phoecord-pin-header".into())
                            .spawn(move || {
                                use crate::hooks::context_menu::MenuSink;
                                LazyMenu.click(phoecord_plugins::pin_dms::PLUGIN_ID, entry, click);
                            });
                    },
                );
                if !routed {
                    log.log("pin_dms: category headers without clicks (not routed)");
                }
            }
            Err(e) => log.log(&format!("pin_dms: category headers without clicks ({e})")),
        }
        log.log("pin_dms: category headers on DM rows on");
    } else {
        log.log("pin_dms: pin on DM rows on");
    }
    // SAFETY: the builders are the client's own, and `add` puts the hook on `DmRowView`'s render
    // only.
    unsafe {
        crate::hooks::lists::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            phoecord_plugins::pin_dms::shared_pins(),
            on,
            headers,
        );
    }
}

/// The chat bar (2.4.11, 2.3.15): Translate's button when `translate` is on at start, and the
/// buttons plugins declare in `MenuKind::ChatBar`; registered when the element functions (with
/// their layout, to pin and colour) and the click functions are found.
pub fn chat_bar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::chat_bar;
    use phoecord_plugins::voice_messages;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("chat bar: off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("chat bar: off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("chat bar: off, no style ({e})")),
    };
    let clicks = match scan.element_clicks() {
        Ok(clicks) => clicks,
        Err(e) => return log.log(&format!("chat bar: off, no clicks ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    // The silent toggle's bell is the client's own icon; without it the button keeps its text.
    let builders = match located_icons(base) {
        Ok(icons) => builders.with_icons(icons),
        Err(e) => {
            log.log(&format!("chat bar: no icons ({e})"));
            builders
        }
    };
    // A right press on a plugin button (Translate's flips auto-translate): a mouse-down listener
    // on the button's `Div`, the same the media buttons use.
    match scan.press_offsets() {
        // SAFETY: the function is the located `Hitbox::is_hovered` of this image, on the client's
        // UI thread; the offsets were read from its layout.
        Ok(press) => chat_bar::set_secondary(crate::hooks::secondary::Secondary {
            base: chat_bar::CHAT_BAR_RIGHT_KEYS,
            press: crate::hooks::secondary::Press {
                listeners: press.mouse_down_listeners as usize,
                hovered: unsafe {
                    std::mem::transmute::<usize, crate::hooks::account_profile::Hovered>(
                        base + press.hitbox_is_hovered as usize,
                    )
                },
                propagate_event: press.propagate_event as usize,
            },
        }),
        Err(e) => log.log(&format!("chat bar: no right presses ({e})")),
    }
    // The states the loader can read: the built-in plugins' own, in this process.
    let silent = phoecord_plugins::silent_message_toggle::shared_armed();
    let spoiler = phoecord_plugins::spoiler_mode::shared_armed();
    let deafen = phoecord_plugins::fake_deafen::shared_on();
    let translate_auto = phoecord_plugins::translate::shared_auto();
    // `showButton` hides FakeDeafen's button (`false`, as in the userplugin) and shows
    // Translate's and VoiceMessages' (`true`, off by default); the settings page switches them at
    // once.
    crate::ui::show_button::apply(&config);
    let typing = phoecord_plugins::silent_typing::shared_on();
    let typing_setting = |key: &str| {
        config
            .plugins
            .get("silent_typing")
            .and_then(|t| t.get(key))
            .and_then(toml::Value::as_bool)
    };
    // The button starts as the config's `isEnabled` (Vencord's default: on).
    if let Some(v) = typing_setting("isEnabled") {
        typing.store(v, std::sync::atomic::Ordering::Relaxed);
    }
    // SilentTyping's button is shown only with `showIcon = true`, as in Vencord (default off).
    let typing_hidden = typing_setting("showIcon") != Some(true);
    let states: chat_bar::States = Box::new(move |plugin, entry| {
        let on =
            |flag: &std::sync::atomic::AtomicBool| flag.load(std::sync::atomic::Ordering::Relaxed);
        match (plugin, entry) {
            ("silent_message_toggle", phoecord_plugins::silent_message_toggle::BUTTON) => {
                Some(on(&silent))
            }
            ("spoiler_mode", phoecord_plugins::spoiler_mode::BUTTON) => Some(on(&spoiler)),
            ("fake_deafen", phoecord_plugins::fake_deafen::BUTTON) => Some(on(&deafen)),
            ("silent_typing", phoecord_plugins::silent_typing::BUTTON) => Some(on(&typing)),
            ("translate", phoecord_plugins::translate::BUTTON) => Some(on(&translate_auto)),
            // Lit while it records. Never "off": a click opens a window and flips nothing.
            (voice_messages::PLUGIN_ID, voice_messages::BUTTON) => {
                voice_messages::recording().then_some(true)
            }
            _ => None,
        }
    });
    // QuickReply's button shows the message picked ("↩ name") and is hidden while none is.
    let reply = phoecord_plugins::quick_reply::shared_reply();
    let texts: chat_bar::Texts = Box::new(move |plugin, entry| {
        if (matches!(plugin, "fake_deafen" | "translate") && crate::ui::show_button::off(plugin))
            || (typing_hidden && plugin == "silent_typing")
            // No button where nothing can record: only on Windows is there a microphone.
            || (plugin == voice_messages::PLUGIN_ID
                && (!voice_messages::can_record() || crate::ui::show_button::off(plugin)))
        {
            return Some(None);
        }
        (plugin == "quick_reply" && entry == phoecord_plugins::quick_reply::CANCEL)
            .then(|| reply.label())
    });
    let bar = chat_bar::ChatBar::with_texts(Some(std::sync::Arc::new(LazyMenu)), states, texts);
    // What "Manage plugin UI elements" switched off.
    let marks = crate::ui::plugin_marks::Marks::load(&crate::ui::plugin_marks::path(
        &Paths::resolve().data,
    ))
    .unwrap_or_default();
    crate::ui::chat_buttons::hide(marks.hidden_buttons);
    if !bar.route() {
        return log.log("chat bar: off, clicks not routed");
    }
    if !bar.start() {
        log.log("chat bar: no thread for the plugin buttons");
    }
    let lang = crate::ui::settings::language(&config);
    let strings = phoecord_i18n::Localizer::new(&lang);
    let tips = [
        strings.t("phoenix-chatbar-silent-enable"),
        strings.t("phoenix-chatbar-silent-disable"),
    ];
    log.log("chat bar: on (plugin buttons)");
    // AddAttachments' button in the box a message is edited in, from the same list of entries.
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let image = crate::hooks::header_name::Image {
        base,
        len: client_image_len(),
    };
    // SAFETY: the builders are the client's own, and `add` puts its hooks on the message row's
    // and the edit field's renders only.
    let edit_box = unsafe {
        crate::hooks::edit_box::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            image,
            std::sync::Arc::new(LazyMenu),
            out,
        )
    };
    if !edit_box {
        log.log("edit box: off, clicks not routed");
    }
    // SAFETY: the builders are the client's own, and `add` puts the hook on `ComposerView`'s
    // render only.
    unsafe {
        chat_bar::add(hooks, crate::hooks::ProcessMemory, builders, bar, tips);
    }
}

/// CharacterCounter on the composer (P.29): registered only when `[plugins.character_counter]`
/// is enabled at start (off by default), `PHOECORD_DRAFT_READER` is not `off`, and the functions
/// it draws with are found. The draft is read from memory only (`input_handler::DraftReader`):
/// nothing of the client is called to read it. The frame functions are optional: without them
/// the count moves only when the composer is drawn anyway.
pub fn character_counter_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{character_counter, element, frames::Frames, input::Inputs};
    use phoecord_transport::config::{Config, Paths};
    const ID: &str = phoecord_plugins::character_counter::PLUGIN_ID;
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled(ID) {
        log.log("character counter: not registered (the plugin is off in the config at start)");
        return;
    }
    // The kill switch: the draft reader, and with it the counter, off for this run.
    let Some(mode) = crate::hooks::input_handler::Mode::from_env() else {
        log.log("character counter: off (PHOECORD_DRAFT_READER=off)");
        return;
    };
    let Some(reader) = crate::hooks::input_handler::DraftReader::from_env() else {
        log.log("character counter: off (no image to read the draft with)");
        return;
    };
    let effects = plugin_flag(&config, ID, "colorEffects", true);
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?, scan.element_styling()?)))
        .and_then(|all| {
            scan.element_layout()?;
            Ok(all)
        });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("character counter: off ({e})")),
    };
    // Only the `PHOECORD_DEBUG_COMPOSER` probes use the client's text field functions.
    // They are called as they are, without arm64's return slot, so not on macOS.
    let input = scan
        .element_input()
        .ok()
        .filter(|_| !cfg!(target_os = "macos"));
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let (builders, inputs) = unsafe {
        (
            element::Builders::at(
                base + builders.rva as usize,
                base + builders.target.push_child_rva as usize,
                base + builders.target.into_any_rva as usize,
            )
            .with_text(base + text.rva as usize)
            .with_styling(element::Styling::at(
                base + styling.rva as usize,
                base + styling.target.interactivity_rva as usize,
                base + styling.target.default_style_rva as usize,
                base + styling.target.alloc_rva as usize,
            ))
            .with_layout(),
            input.map(|input| {
                Inputs::at(
                    base + input.rva as usize,
                    base + input.target.bar_rva as usize,
                    base + input.target.into_any_rva as usize,
                    base + input.target.read_rva as usize,
                    base + input.target.value_rva as usize,
                    base + input.target.dealloc_rva as usize,
                    // Only the bar's size, which reading a field does not use.
                    0,
                )
            }),
        )
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("character counter: no motion ({e})"));
            None
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let own = phoecord_plugins::character_counter::shared_tiers();
    let settings = character_counter::Settings {
        effects,
        tier: Box::new(move || {
            let account = crate::hooks::shown_account::among(&own.accounts())?;
            phoecord_plugins::character_counter::real_tier(&own, account)
        }),
        enabled: Box::new(|| {
            crate::start::engine()
                .map(|e| e.cfg().is_enabled(ID))
                .unwrap_or(true)
        }),
    };
    // SAFETY: the functions are the client's own, and the hook goes on `ComposerView`'s render
    // only.
    let hook = unsafe {
        character_counter::CharacterCounterHook::new(
            crate::hooks::ProcessMemory,
            builders,
            frames,
            inputs,
            Some(reader),
            settings,
            out.clone(),
        )
    };
    // The count is drawn in the client's button row, left of the buttons, where that row is hooked.
    // SAFETY: the builders and frames are the client's own; the hook goes on that row's render.
    let row = unsafe {
        character_counter::CounterRow::new(crate::hooks::ProcessMemory, builders, out.clone())
    };
    hooks.add(crate::found::View::ComposerButtons, row);
    // In the chat bar's row the count goes first, so the two do not lie over each other.
    crate::hooks::chat_bar::set_lead(character_counter::lead(builders));
    // The draft is read from memory after frames (reads only).
    log.log(&format!(
        "character counter: on, the draft is read from memory only ({mode:?})"
    ));
    character_counter::spawn_fetch(hook.fetcher(), crate::hooks::ProcessMemory, out);
    hooks.add(crate::found::View::Composer, hook);
}

/// CharacterCounter on macOS (#1657): the same count in the client's button row, its draft and
/// limit from [`crate::hooks::pane_draft`]. Out until a live test (`skip::not_run_on_mac`).
/// `macos::entry` prepares the limit's detour once this has registered.
#[cfg(target_os = "macos")]
fn mac_character_counter_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::found::View;
    use crate::hooks::{ProcessMemory, character_counter, element, pane_draft, send_limit, skip};
    use phoecord_transport::config::{Config, Paths};
    const ID: &str = phoecord_plugins::character_counter::PLUGIN_ID;
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled(ID) {
        return;
    }
    let off = |why: &str| log.log(&format!("character counter: off ({why})"));
    if let Some(why) = skip::not_run_on_mac(ID) {
        return off(&why);
    }
    // The kill switch of the draft's reads, as elsewhere.
    if crate::hooks::input_handler::Mode::from_env().is_none() {
        return off("PHOECORD_DRAFT_READER=off");
    }
    if skip::skipped("patches") || skip::skipped("send_limit") {
        return off("PHOECORD_SKIP leaves the limit's hook out");
    }
    let found = (|| {
        let targets = &scan
            .structural
            .ok_or("no structural locators on this build")?
            .targets;
        targets.layouts.send_limit.as_ref()?;
        let place = *targets.composer_draft.as_ref()?;
        let text = |e: &dyn std::fmt::Display| e.to_string();
        scan.view_render(View::ComposerButtons)
            .map_err(|e| text(&e))?;
        scan.element_layout().map_err(|e| text(&e))?;
        Ok::<_, String>((
            place,
            scan.element_builders().map_err(|e| text(&e))?,
            scan.element_text().map_err(|e| text(&e))?,
            scan.element_styling().map_err(|e| text(&e))?,
        ))
    })();
    let (place, builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => return off(&e),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            base + builders.rva as usize,
            base + builders.target.push_child_rva as usize,
            base + builders.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let drafts = pane_draft::PaneDrafts::new(
        ProcessMemory,
        pane_draft::Source {
            place,
            effects: plugin_flag(&config, ID, "colorEffects", true),
            limit: send_limit::seen,
            show: character_counter::show,
        },
        out.clone(),
    );
    crate::hooks::view_wrap::set_args(
        View::ComposerButtons,
        pane_draft::ROW_WINDOW,
        pane_draft::ROW_CX,
    );
    hooks.add(View::ComposerButtons, pane_draft::BeforeRow(drafts.clone()));
    // SAFETY: the builders are the client's own; the hook goes on that row's render.
    let row = unsafe { character_counter::CounterRow::new(ProcessMemory, builders, out) };
    hooks.add(View::ComposerButtons, row);
    crate::hooks::chat_bar::set_lead(character_counter::lead(builders));
    hooks.add(View::Composer, pane_draft::ComposerSeen(ProcessMemory));
    // On the frames the overlay watches.
    crate::hooks::frames::add_task(move |app, _| drafts.after_frame(app));
    pane_draft::REGISTERED.store(true, std::sync::atomic::Ordering::Release);
    log.log(&format!(
        "character counter: on, the draft is read from the pane ({place:x?}), not run on a Mac before"
    ));
}

/// The plugins whose chat bar button takes the message box's text: PreviewMessage (P.41) and
/// GrammarCheck.
const DRAFT_PLUGINS: [(&str, &str); 2] = [
    (
        phoecord_plugins::preview_message::PLUGIN_ID,
        phoecord_plugins::preview_message::BUTTON,
    ),
    (
        phoecord_plugins::grammar_check::PLUGIN_ID,
        phoecord_plugins::grammar_check::BUTTON,
    ),
];

/// The draft for [`DRAFT_PLUGINS`]: registered only when one of them is on at start and
/// `PHOECORD_DRAFT_READER` is not `off`. Memory reads only (`hooks::draft`). Without it their
/// buttons open their windows, as before.
pub fn draft_surface(hooks: &mut crate::hooks::view_wrap::ViewHooks, log: &Logger) {
    use crate::hooks::{draft, input_handler::DraftReader};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !DRAFT_PLUGINS.iter().any(|(id, _)| config.is_enabled(id)) {
        return;
    }
    let Some(reader) = DraftReader::from_env() else {
        return log.log(
            "message draft: not read here (no image to read it with, or PHOECORD_DRAFT_READER=off); the buttons that use it open their windows",
        );
    };
    let enabled = std::sync::Arc::new(|| {
        crate::start::engine()
            .map(|e| DRAFT_PLUGINS.iter().any(|(id, _)| e.cfg().is_enabled(id)))
            .unwrap_or(true)
    });
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let hook = draft::watch(crate::hooks::ProcessMemory, reader, enabled, out);
    hooks.add(crate::found::View::Composer, hook);
    log.log("message draft: on, read from memory only");
}

/// PreviewMessage's Ctrl+Shift+Enter in a message box: as a click on its button with something in
/// the box. `false` when there was nothing to hand over. On the client's UI thread.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn preview_by_key() -> bool {
    use phoecord_plugins::preview_message as preview;
    preview_draft(preview::PLUGIN_ID, preview::BUTTON)
}

/// A click on the button of one of [`DRAFT_PLUGINS`] with something in the message box: the plugin
/// is handed the draft, wherever it runs, instead of being asked to open its window. `false`: no
/// draft, or it could not be handed over, so the click goes on as any other.
fn preview_draft(plugin: &str, entry: &str) -> bool {
    use phoecord_plugins::{grammar_check, preview_message};
    let Some(&(plugin, _)) = DRAFT_PLUGINS
        .iter()
        .find(|(p, e)| (*p, *e) == (plugin, entry))
    else {
        return false;
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let began = std::time::Instant::now();
    let Some(text) = crate::hooks::draft::now(&crate::hooks::ProcessMemory, &out) else {
        Logger::from_env().log(&format!(
            "{plugin}: no draft ({}, looked for {} ms), its window opens",
            crate::hooks::draft::describe(),
            began.elapsed().as_millis()
        ));
        return false;
    };
    let channel = crate::hooks::typing::shown_channel();
    let field = channel.map_or_else(String::new, |c| c.to_string());
    let hand = move |modal| {
        let event = phoecord_core::UiEvent::ModalField {
            modal,
            field: &field,
            value: &text,
        };
        let handed = tell_plugin(plugin, event);
        // Its size only: the text is the user's.
        match &handed {
            Ok(()) => Logger::from_env().log(&format!(
                "{plugin}: draft handed over, {} bytes",
                text.len()
            )),
            Err(e) => Logger::from_env().log(&format!("{plugin}: draft not handed over ({e})")),
        }
        handed.is_ok()
    };
    if plugin == grammar_check::PLUGIN_ID {
        // It asks the network: not on the client's UI thread, where an in-process launch would
        // run it.
        std::thread::spawn(move || hand(grammar_check::DRAFT));
        return true;
    }
    hand(preview_message::DRAFT)
}

/// A window's `event` for `plugin`, in this process or in the proxy.
fn tell_plugin(plugin: &str, event: phoecord_core::UiEvent<'_>) -> Result<(), String> {
    match in_process() {
        Some(t) => t.modal_event(plugin, event),
        None => crate::ipc::modal_event(plugin, &event)
            .ok_or_else(|| "no message for it".to_string())
            .and_then(|msg| {
                crate::pipe::current_pipe_name()
                    .and_then(|name| crate::pipe::send_all(&name, &[msg]))
                    .map_err(|e| format!("the proxy was not told ({e})"))
            }),
    }
}

/// Sends `action` of `plugin`'s window `modal` to it, on a thread of its own: the pipe may wait for
/// the proxy.
pub fn modal_action(plugin: &'static str, modal: &'static str, action: String) {
    std::thread::spawn(move || {
        let action = action.as_str();
        let event = phoecord_core::UiEvent::ModalAction { modal, action };
        if let Err(e) = tell_plugin(plugin, event) {
            Logger::from_env().log(&format!("{plugin}: {e}"));
        }
    });
}

/// TypingTweaks' typing line (2.3.15), and NoTypingAnimation's still one (P.40): registered only
/// when `typing_tweaks` or `no_typing_animation` is on at start and the element functions (with their layout, to hide the client's line) and the text function are
/// found. The avatars need the image functions too.
pub fn typing_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::typing;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let tweaks = config.is_enabled("typing_tweaks");
    let still = config.is_enabled(phoecord_plugins::no_typing_animation::PLUGIN_ID);
    // Before any return: TypingIndicator's rows (P.80) read whether the dots stand still.
    typing::set_switches(tweaks, still);
    if !tweaks && !still {
        log.log(
            "typing line: off, neither TypingTweaks nor NoTypingAnimation is switched on in config.toml (Plugins page, then restart Discord)",
        );
        return;
    }
    let Some(shift) = crate::hooks::view_layout::current().typing_shift else {
        return log.log("typing line: off (the typing view's fields are not known on this build)");
    };
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("typing line: off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("typing line: off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("typing line: off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let images = match located_images(scan, base) {
        Ok(images) => {
            builders = builders.with_images(images);
            true
        }
        Err(e) => {
            log.log(&format!("typing line: no avatars ({e})"));
            false
        }
    };
    log.log(&format!(
        "typing line: {} on (typing view shift {:#x}, avatars {}, dots {})",
        if tweaks {
            "TypingTweaks"
        } else {
            "NoTypingAnimation"
        },
        shift,
        if images && tweaks { "on" } else { "off" },
        if still { "still" } else { "moving" }
    ));
    // The plugins run in the proxy on macOS, and so does what they know: the line is asked of it.
    #[cfg(target_os = "macos")]
    let line = match crate::hooks::typing_feed::line(
        !tweaks,
        |ask| pipe::request(&pipe::current_pipe_name().ok()?, ask).ok(),
        crate::hooks::element_rules::refresh::want_frame,
    ) {
        Ok(line) => line,
        Err(e) => {
            return log.log(&format!(
                "typing line: off, no thread to ask the proxy ({e})"
            ));
        }
    };
    #[cfg(not(target_os = "macos"))]
    let line = typing::plugin_line;
    // SAFETY: the builders are the client's own, and `add` puts the hook on `TypingIndicator`'s
    // render only.
    unsafe {
        typing::add(hooks, crate::hooks::ProcessMemory, builders, images, line);
    }
}

/// TypingIndicator's dots and avatars on the channel rows (P.80): registered only when
/// `typing_indicator` is on at start and the element functions (with their layout, to pin) and
/// the frame functions (to redraw rows as typing starts and stops) are found. The avatars need
/// the image functions too. The open channel comes from `shortcut_surface`'s tracker.
pub fn typing_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{frames, typing, typing_row};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("typing_indicator") {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("typing rows: off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("typing rows: off, no style ({e})")),
    };
    let requests = match scan.frame_requests() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("typing rows: off, no frames ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let images = match located_images(scan, base) {
        Ok(images) => {
            builders = builders.with_images(images);
            true
        }
        Err(e) => {
            log.log(&format!("typing rows: no avatars ({e})"));
            false
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let frames = unsafe {
        frames::Frames::at(
            base + requests.rva as usize,
            base + requests.target.notify_rva as usize,
            requests.target.callbacks,
        )
    };
    frames::set_ticker(frames, typing_row::TICK, typing_row::tick);
    let rows = phoecord_plugins::typing_indicator::shared_rows();
    // Switched off mid-run: the plugin no longer hears messages, so nothing is shown.
    let enabled = || {
        crate::start::engine()
            .map(|e| e.cfg().is_enabled("typing_indicator"))
            .unwrap_or(true)
    };
    log.log("typing rows: TypingIndicator on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `ChannelRowView`'s
    // render only.
    unsafe {
        typing_row::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            images,
            Box::new(move |channel| {
                if !enabled() {
                    return None;
                }
                rows.indicator(channel, typing::shown_channel())
            }),
        );
    }
}

/// StreamerModeOnStream's switch (P.73): the client's own `set_streamer_mode`, called at the
/// next frame after a plugin asks (`hooks::streamer_mode`). Put in whether or not the plugin is
/// on at start (one atomic load per root render), so switching it on later needs no restart.
pub fn streamer_mode_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    let setter = match scan.structural.map(|s| &s.targets.tweaks.streamer_mode) {
        Some(Ok(rva)) => *rva,
        Some(Err(e)) => return log.log(&format!("streamer mode: off ({e})")),
        None => return log.log("streamer mode: off (no structural locators on this build)"),
    };
    let requests = match scan.frame_requests() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("streamer mode: off, no frames ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    unsafe {
        crate::hooks::frames::Frames::at(
            base + requests.rva as usize,
            base + requests.target.notify_rva as usize,
            requests.target.callbacks,
        );
        crate::hooks::streamer_mode::install(hooks, base + setter);
    }
    log.log("streamer mode: the client's switch is in");
}

/// InstantScreenshare (P.94): the client's own Go Live and the hotkey (`hooks::go_live`). Put in
/// whether or not the plugin is on, so switching it on needs no restart. The watch chain it runs
/// on is the overlay's ([`overlay_surface`]).
#[cfg(all(windows, target_arch = "x86_64"))]
pub fn go_live_surface(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) {
    let config = phoecord_transport::config::Paths::resolve().config;
    let found = match scan.structural.map(|s| &s.targets.tweaks.go_live) {
        Some(Ok(found)) => *found,
        Some(Err(e)) => {
            crate::hooks::go_live::unsupported(&config);
            return log.log(&format!("instant_screenshare: off ({e})"));
        }
        None => {
            return log.log("instant_screenshare: off (no structural locators on this build)");
        }
    };
    let allocator = match scan.allocator() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("instant_screenshare: off, no allocator ({e})")),
    };
    // Its own miss leaves the stream alone: only the two settings do nothing then.
    let self_mute = match scan.structural.map(|s| &s.targets.tweaks.self_mute) {
        Some(Ok(mute)) if mute.connection == found.connection => Some(mute.map(|rva| base + rva)),
        Some(Err(e)) => {
            log.log(&format!(
                "instant_screenshare: no auto mute or deafen ({e})"
            ));
            None
        }
        _ => {
            log.log("instant_screenshare: no auto mute or deafen (two connection getters)");
            None
        }
    };
    // So is a miss here: only a camera as the source is refused then.
    let cameras = match scan.structural.map(|s| &s.targets.tweaks.go_live_cameras) {
        Some(Ok(cameras)) => Some(cameras.map(|rva| base + rva)),
        Some(Err(e)) => {
            log.log(&format!(
                "instant_screenshare: no camera as the source ({e})"
            ));
            None
        }
        None => None,
    };
    let parts = crate::hooks::go_live::Parts {
        go_live: found.map(|rva| base + rva),
        cameras,
        self_mute,
        alloc: base + allocator.rva as usize,
        dealloc: base + allocator.target.dealloc_rva as usize,
    };
    // SAFETY: each address is what that function's locator found in this image.
    let on = unsafe {
        crate::hooks::go_live::install(parts, config, |line| Logger::from_env().log(line))
    };
    log.log(if on {
        "instant_screenshare: the client's Go Live is found"
    } else {
        "instant_screenshare: no thread for the hotkey"
    });
}

/// The theme's background picture (3.1.4): registered when the element, style and image builders
/// are all found. What it draws is set by [`apply_background`].
pub fn background_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{background, element};
    let abs = |rva: u32| base + rva as usize;
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let mut images = background_images(scan, base)?;
        // The picture is built with GPUI's `img` where that is located too: its `object_fit` can
        // be set to cover (the client's image element, which built it alone on Windows Stable
        // 2.0.101989, always fits whole), #1151.
        if images.img.is_none() {
            match located_img_picture(base) {
                Ok(img) => images = images.with_img(img),
                Err(e) => log.log(&format!(
                    "background: no GPUI img, the picture is fitted whole ({e})"
                )),
            }
        }
        Ok::<_, String>((builders, styling, images))
    })();
    let (found, styling, images) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("background: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_images(images)
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: the builders are the client's own, with styling, layout and images, and the client
    // is only given to the view-render wrap, on the root view's render.
    let client =
        unsafe { background::WrapClient::new(builders, crate::hooks::ProcessMemory, hook_log) };
    background::add(hooks, client);
    BACKGROUND_ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A hook of the title bar's render put on the root view's (macOS): the element it adds to is the
/// root's content element, [`crate::hooks::overlay::APP_CONTENT`] into its output.
struct OnRootContent<H>(H);

impl<H: crate::hooks::view_wrap::ViewHook> crate::hooks::view_wrap::ViewHook for OnRootContent<H> {
    fn after(&self, call: &crate::hooks::view_wrap::RenderCall) {
        let mut content = *call;
        content.out += crate::hooks::overlay::APP_CONTENT;
        self.0.after(&content);
    }
}

/// Plugin buttons in the title bar (#541), on `ChromeView`'s render beside the toolbox:
/// registered when a plugin of [`TITLE_BAR_PLUGINS`] is on at start and the element, text, style
/// (with its layout) and click functions are found. Says in the log why it stays off.
pub fn title_bar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::title_bar;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let wanted: Vec<&str> = TITLE_BAR_PLUGINS
        .iter()
        .copied()
        .filter(|id| config.is_enabled(id))
        // Its rules and widths are hooked on Windows and Linux only.
        .filter(|id| *id != COLLAPSIBLE_UI || !cfg!(target_os = "macos"))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?)))
        .and_then(|(b, t)| Ok((b, t, scan.element_styling()?)))
        .and_then(|(b, t, s)| {
            scan.element_layout()?;
            Ok((b, t, s, scan.element_clicks()?))
        });
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("title bar buttons: off ({e})")),
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_text(abs(text.rva))
        .with_styling(crate::hooks::element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    // Without them a button is the first letter of its name.
    let builders = match located_icons(base) {
        Ok(icons) => builders.with_icons(icons),
        Err(_) => builders,
    };
    // Without them the title bar shows the buttons only when the client draws it again by itself.
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            crate::hooks::frames::Frames::at(
                abs(found.rva),
                abs(found.target.notify_rva),
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("title bar buttons: no redraw ({e})"));
            None
        }
    };
    let clicks: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let buttons = title_bar::TitleButtons::logged(
        Some(std::sync::Arc::new(LazyMenu)),
        crate::hooks::typing::shown_channel,
        clicks,
    );
    if !buttons.route() {
        return log.log("title bar buttons: off, clicks not routed");
    }
    if !buttons.start() {
        return log.log("title bar buttons: off, no thread for the buttons");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on `ChromeView`'s render
    // only.
    let surface = unsafe {
        title_bar::TitleBarHook::new(crate::hooks::ProcessMemory, builders, buttons, frames, out)
    };
    if wanted.contains(&COLLAPSIBLE_UI) {
        let out: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
        // SAFETY: the functions are the client's own, and the surface goes on the root view's
        // render only.
        let menu = unsafe {
            crate::hooks::collapsible_ui::MenuHook::new(crate::hooks::ProcessMemory, builders, out)
        };
        hooks.add(crate::found::View::App, menu);
        if !crate::hooks::collapsible_ui::start() {
            log.log("collapsible_ui: off, its thread did not start");
        }
    }
    // On macOS `ChromeView`'s render is not located (arm64): the root view spans the title bar, so
    // the row is pinned over it at the same place.
    if cfg!(target_os = "macos") {
        hooks.add(crate::found::View::App, OnRootContent(surface));
    } else {
        hooks.add(crate::found::View::WindowChrome, surface);
    }
    log.log(&format!(
        "title bar buttons: on the title bar ({})",
        wanted.join(", ")
    ));
}

/// The call you are in as the proxy knows it: since when, and whether you share your screen.
#[cfg(target_os = "macos")]
struct ProxyCall(std::sync::Mutex<Option<(std::time::Instant, bool)>>);

#[cfg(target_os = "macos")]
impl ProxyCall {
    /// How often the proxy is asked: the timer shows whole seconds.
    const EVERY: Duration = Duration::from_secs(1);

    /// Starts the thread that keeps asking. A proxy that does not answer keeps the last answer.
    fn start() -> std::io::Result<std::sync::Arc<ProxyCall>> {
        let remote = std::sync::Arc::new(ProxyCall(std::sync::Mutex::new(None)));
        let kept = remote.clone();
        std::thread::Builder::new()
            .name("phoecord-call-time".into())
            .spawn(move || {
                loop {
                    let answer = pipe::current_pipe_name()
                        .and_then(|name| pipe::request(&name, &Msg::CallGet { id: 1 }));
                    if let Ok(Msg::CallValue {
                        millis, streaming, ..
                    }) = answer
                    {
                        let since = millis.and_then(|m| {
                            std::time::Instant::now().checked_sub(Duration::from_millis(m))
                        });
                        *kept
                            .0
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            since.map(|since| (since, streaming));
                    }
                    std::thread::sleep(Self::EVERY);
                }
            })?;
        Ok(remote)
    }

    fn now(&self) -> Option<(std::time::Instant, bool)> {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(target_os = "macos")]
impl crate::hooks::call_timer::Elapsed for ProxyCall {
    fn elapsed(&self) -> Option<Duration> {
        self.now().map(|(since, _)| since.elapsed())
    }

    fn streaming(&self) -> bool {
        self.now().is_some_and(|(_, streaming)| streaming)
    }
}

/// AccountPanelServerProfile's press area (P.69): registered only when the plugin is enabled at
/// start and the client's profile opener is located.
#[cfg(target_arch = "x86_64")]
pub fn account_profile_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{account_profile, element};
    use phoecord_transport::config::{Config, Paths};
    const ID: &str = phoecord_plugins::account_panel_server_profile::ID;
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled(ID) {
        return;
    }
    let found = scan.element_builders().and_then(|b| {
        let styling = scan.element_styling()?;
        scan.element_layout()?;
        Ok((b, styling, scan.profile_press()?))
    });
    let (builders, styling, press) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("account panel profile: off ({e})"));
            return;
        }
    };
    let abs = |rva: u32| base + rva as usize;
    let mut workspace_type = [0u8; 16];
    if !crate::hooks::abi::Memory::read(
        &crate::hooks::ProcessMemory,
        abs(press.workspace_type),
        &mut workspace_type,
    ) {
        log.log("account panel profile: off (the workspace type cannot be read)");
        return;
    }
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let (builders, client) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_styling(element::Styling::at(
                abs(styling.rva),
                abs(styling.target.interactivity_rva),
                abs(styling.target.default_style_rva),
                abs(styling.target.alloc_rva),
            ))
            .with_layout(),
            account_profile::Client {
                open: std::mem::transmute::<usize, account_profile::Open>(abs(press.open)),
                hovered: std::mem::transmute::<usize, account_profile::Hovered>(abs(
                    press.hitbox_is_hovered
                )),
                interactivity: std::mem::transmute::<usize, element::Accessor>(abs(styling
                    .target
                    .interactivity_rva)),
                alloc: std::mem::transmute::<
                    usize,
                    unsafe extern "C-unwind" fn(usize, usize) -> usize,
                >(abs(styling.target.alloc_rva)),
                listeners: press.mouse_down_listeners as usize,
                propagate_event: press.propagate_event as usize,
                workspace_type,
            },
        )
    };
    // The settings as they are now; as they were at start where no engine runs here.
    fn settings(config: &phoecord_transport::config::Config) -> (bool, bool) {
        use phoecord_plugins::account_panel_server_profile::PRIORITIZE;
        let left = config
            .plugins
            .get(ID)
            .and_then(|t| t.get(PRIORITIZE)?.as_bool());
        (config.is_enabled(ID), left.unwrap_or(false))
    }
    let started = settings(&config);
    let now = move || crate::start::engine().map_or(started, |e| settings(&e.cfg()));
    let now = std::sync::Arc::new(now);
    let left = now.clone();
    let ask = account_profile::Ask {
        enabled: Box::new(move || now().0),
        left_too: Box::new(move || left().1),
        known_users: Box::new(|| {
            crate::start::engine()
                .and_then(|e| {
                    let account = e.shared.account.lock().ok()?;
                    Some(account.known_ids.iter().copied().collect())
                })
                .unwrap_or_default()
        }),
        own_user: Box::new(|server, last| {
            crate::start::engine()
                .and_then(|e| e.shared.account.lock().ok()?.profile_account(server, last))
        }),
        open_server: Box::new(crate::hooks::open_server::current),
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and each hook goes on the view it is made for.
    let made =
        unsafe { account_profile::hooks(crate::hooks::ProcessMemory, builders, client, ask, out) };
    for (view, hook) in made.into_iter().flatten() {
        hooks.add(view, hook);
    }
}

/// The account on screen ([`crate::hooks::shown_account`]): for ActiveAccountNotifications, and for
/// what the user does in a window or with a button that names no channel. With one account signed
/// in it tells nothing.
#[cfg(target_arch = "x86_64")]
pub fn shown_account_surface(hooks: &mut crate::hooks::view_wrap::ViewHooks, log: &Logger) {
    use crate::hooks::shown_account::{ShownAccount, proxy_teller};
    let to_proxy = in_process().is_none().then(proxy_teller);
    let tell = move |account| {
        Logger::from_env().log("shown account: another account is on screen");
        // Here too: the role menus (`hooks::role_menu`) ask in this process.
        phoecord_transport::on_screen::put(0, account);
        if let Some(tell) = &to_proxy {
            tell(account);
        }
    };
    let known = || crate::ui::accounts::ids();
    let note = |line: &str| Logger::from_env().log(line);
    let hook = ShownAccount::new(crate::hooks::ProcessMemory, known, tell, note);
    let hook = std::sync::Arc::new(hook);
    hooks.add(crate::found::View::AccountPanel, hook.clone());
    hooks.add(crate::found::View::App, hook);
    log.log("shown account: the account panel is watched");
}

/// The call timer on the account panel (2.3.16): registered only when `[plugins.call_timer]` is
/// enabled at start and the functions it draws with are found. The frame functions are optional:
/// without them the time moves only when the panel is drawn anyway.
pub fn call_timer_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{call_timer, element, frames::Frames};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(format) = crate::ui::call_timer::wanted(&config) else {
        return;
    };
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?, scan.element_styling()?)))
        .and_then(|all| {
            scan.element_layout()?;
            Ok(all)
        });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("call timer: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            base + builders.rva as usize,
            base + builders.target.push_child_rva as usize,
            base + builders.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("call timer: no motion ({e})"));
            None
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let call = phoecord_plugins::call_timer::shared_call();
    // Switched off mid-call (the settings page, `/phoecord`): the plugin no longer hears the call
    // end, so the note is cleared here and the row goes with it.
    let enabled = || {
        crate::start::engine()
            .map(|e| e.cfg().is_enabled(crate::ui::call_timer::ID))
            .unwrap_or(true)
    };
    // Shared by the panel's view hook and the panel stack's wrapper hook.
    struct Shared<F> {
        call: std::sync::Arc<phoecord_plugins::call_timer::Call>,
        enabled: F,
    }
    impl<F: Fn() -> bool + Send + Sync + 'static> call_timer::Elapsed for Shared<F> {
        fn elapsed(&self) -> Option<std::time::Duration> {
            if (self.enabled)() {
                self.call.elapsed()
            } else {
                self.call.leave();
                None
            }
        }
        fn streaming(&self) -> bool {
            self.call.streaming()
        }
    }
    let elapsed: std::sync::Arc<dyn call_timer::Elapsed> =
        std::sync::Arc::new(Shared { call, enabled });
    // macOS has no gateway observer in this process yet (no arm64 entry for the inflater), so
    // the proxy's plugin is the one that hears the call.
    #[cfg(target_os = "macos")]
    let elapsed: std::sync::Arc<dyn call_timer::Elapsed> = match ProxyCall::start() {
        Ok(remote) => remote,
        Err(e) => {
            log.log(&format!("call timer: no thread to ask the proxy ({e})"));
            elapsed
        }
    };
    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    user_stack_surface(scan, base, builders, &elapsed, format, &out, log);
    let seen = elapsed.clone();
    // SAFETY: the functions are the client's own, and the hook goes on `PanelView`'s render only.
    let hook = unsafe {
        call_timer::CallTimerHook::new(
            crate::hooks::ProcessMemory,
            builders,
            frames,
            move || seen.elapsed(),
            format,
            out,
        )
    };
    hooks.add(crate::found::View::AccountPanel, hook);
}

/// Whether the panel stack hooks are in: 0 not tried, 1 installed, 2 refused, 3 prepared in the
/// set the Linux views go in and not installed yet ([`linux_panel_stack_installed`] says which).
#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
static PANEL_STACK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Linux: the panel stack hooks go into the set [`prepare_linux_views`] fills, which its caller
/// holds locked (so [`user_stack_hooks`] cannot lock the global set there) and installs. Always:
/// the panel buttons draw there, and their `showButton` switch applies without a restart.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_panel_stack(
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use std::sync::atomic::Ordering;
    if crate::hooks::skip::skipped("call_timer_stack") {
        PANEL_STACK.store(2, Ordering::Release);
        return;
    }
    let placed = scan
        .user_panel()
        .map_err(|e| e.to_string())
        .and_then(|found| {
            // SAFETY: both addresses are the unique matches of their locators in this image.
            unsafe {
                crate::hooks::user_stack::prepare(
                    set,
                    base + found.rva as usize,
                    found.target.wrap_rva.map(|wrap| base + wrap as usize),
                )
            }
            .map_err(|e| e.to_string())
        });
    match placed {
        // In only once the set is installed: `linux_panel_stack_installed` logs it then.
        Ok(()) => PANEL_STACK.store(3, Ordering::Release),
        Err(e) => {
            log.log(&format!("panel stack: no hook ({e})"));
            PANEL_STACK.store(2, Ordering::Release);
        }
    }
}

/// Linux: called once the set [`prepare_linux_panel_stack`] filled is installed (`ok`) or rolled
/// back; only then are the panel stack hooks in, and said to be in `loader.log`.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn linux_panel_stack_installed(log: &Logger, ok: bool) {
    use std::sync::atomic::Ordering;
    if PANEL_STACK
        .compare_exchange(
            3,
            if ok { 1 } else { 2 },
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
    {
        log.log(if ok {
            "panel stack: hooked"
        } else {
            "panel stack: no hook (the UI hooks were not installed)"
        });
    }
}

/// The inline hooks on the user panel render and on the wrapper its last call reaches, both found
/// structurally (the reference mod way), installed once for what draws in the user area's panel stack:
/// the call time ([`call_timer_surface`]) and the Spotify card ([`spotify_player_surface`]).
/// `false`, with `loader.log` saying why, when they are not there; each surface then falls back
/// or stays off.
#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
fn user_stack_hooks(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) -> bool {
    use std::sync::atomic::Ordering;
    match PANEL_STACK.load(Ordering::Acquire) {
        // 3: prepared in the same Linux set as the surfaces asking, so they go in (or are rolled
        // back) together with the hooks.
        1 | 3 => return true,
        2 => return false,
        _ => {}
    }
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        // Prepared (or not) into the views' set before the surfaces ask.
        return false;
    }
    let ok = (|| {
        use crate::hooks::user_stack;
        if crate::hooks::skip::skipped("call_timer_stack") {
            return false;
        }
        let found = scan.user_panel().map(|f| (f.rva, f.target.wrap_rva));
        let (render, wrap) = match found {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("panel stack: no hook ({e})"));
                return false;
            }
        };
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("panel stack: no hook (hook set poisoned)");
            return false;
        };
        // SAFETY: both addresses are the unique matches of their locators in this image.
        let placed = set.install_new(|set| unsafe {
            user_stack::prepare(
                set,
                base + render as usize,
                wrap.map(|wrap| base + wrap as usize),
            )
        });
        match placed {
            Ok(()) => {
                log.log("panel stack: hooked");
                true
            }
            Err(e) => {
                log.log(&format!("panel stack: no hook ({e})"));
                false
            }
        }
    })();
    PANEL_STACK.store(if ok { 1 } else { 2 }, Ordering::Release);
    ok
}

/// The call time inside the user area's panel stack (the reference mod way). Without the hooks, or when
/// one is refused, the overlay of [`call_timer_surface`] stays the only place the time is drawn.
#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
fn user_stack_surface(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    builders: crate::hooks::element::Builders,
    elapsed: &std::sync::Arc<dyn crate::hooks::call_timer::Elapsed>,
    format: crate::ui::call_timer::Format,
    out: &crate::hooks::guard::LogFn,
    log: &Logger,
) {
    use crate::hooks::user_stack;
    if !user_stack_hooks(scan, base, log) {
        log.log("call timer: no panel stack hook, the overlay draws the time");
        return;
    }
    user_stack::set_drawing(user_stack::Drawing::new(
        crate::hooks::ProcessMemory,
        builders,
        elapsed.clone(),
        format,
        out.clone(),
    ));
    log.log("call timer: panel stack hooked");
}

/// The Spotify player's card on the account panel (2.3.17): registered only when
/// `[plugins.spotify_controls]` is enabled at start and the functions it draws with are found.
/// The cover and the frame functions are optional: without them the card has no picture and the
/// bar moves only when the panel is drawn anyway.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
pub fn spotify_player_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{element, frames::Frames, spotify_player};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !crate::ui::spotify_player::wanted(&config) {
        return;
    }
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?, scan.element_styling()?)))
        .and_then(|all| {
            scan.element_layout()?;
            Ok(all)
        });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("spotify player: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let mut builders = unsafe {
        element::Builders::at(
            base + builders.rva as usize,
            base + builders.target.push_child_rva as usize,
            base + builders.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("spotify player: no cover ({e})")),
    }
    // The buttons are PhoeCord's icons, else the client's nearest, else their glyphs.
    if let Err(e) = crate::ui::spotify_icons::start() {
        log.log(&format!("spotify player: no icons of its own ({e})"));
    }
    match located_icons(base) {
        Ok(icons) => builders = builders.with_icons(icons),
        Err(e) => log.log(&format!("spotify player: no client icons ({e})")),
    }
    match scan.element_clicks() {
        Ok(clicks) => {
            // SAFETY: each address is the unique match of that function's locator in this image.
            builders = builders.with_clicks(unsafe {
                crate::hooks::click::Clicks::at(
                    base + clicks.target.interactivity_rva as usize,
                    base + clicks.target.alloc_rva as usize,
                )
            });
            let routed = crate::hooks::click::route(spotify_player::SPOTIFY_KEYS, |key, _app| {
                if spotify_player::enlarge(key) {
                    crate::hooks::element_rules::refresh::want_frame();
                    return;
                }
                let player = phoecord_plugins::spotify_controls::shared_player();
                let now = phoecord_plugins::spotify_controls::unix_ms();
                let track = player.now_playing(now);
                let link = track
                    .as_ref()
                    .and_then(|t| spotify_player::link(key, &t.links));
                if let Some((kind, id)) = link {
                    let id = id.to_string();
                    // An app that starts takes its time: never on the UI thread.
                    std::thread::spawn(move || {
                        if !crate::shell::open_spotify(kind, &id) {
                            Logger::from_env()
                                .log(&format!("spotify player: the {kind} was not opened"));
                        }
                    });
                    return;
                }
                let length = track.map(|track| track.length_secs() * 1000);
                let Some(action) = spotify_player::action(key, length) else {
                    return;
                };
                let command = player.command(&action, now).to_string();
                let shown = player.click(&action, now);
                // Spotify's API is called from the plugin: never on the UI thread. In-process the
                // plugin runs here; through the proxy (#544) it runs there and is told by pipe.
                std::thread::spawn(move || {
                    let redraw = crate::hooks::element_rules::refresh::want_frame;
                    if shown {
                        redraw();
                    }
                    let sent = match in_process() {
                        Some(transport) => transport.player_action(&command),
                        None => player_action_to_proxy(&command),
                    };
                    if let Err(e) = sent {
                        Logger::from_env().log(&format!("spotify player: {command}: {e}"));
                        player.click_failed();
                    } else if shown {
                        // Spotify may have refused it: a paused card is not drawn again by itself.
                        std::thread::sleep(std::time::Duration::from_millis(
                            phoecord_plugins::spotify_controls::CLICKED_MS + 100,
                        ));
                    }
                    if shown {
                        redraw();
                    }
                });
            });
            if !routed {
                log.log("spotify player: no buttons, clicks not routed");
            }
        }
        Err(e) => log.log(&format!("spotify player: no buttons ({e})")),
    }
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("spotify player: no motion ({e})"));
            None
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let player = phoecord_plugins::spotify_controls::shared_player();
    // Switched off mid-track (the settings page, `/phoecord`): the plugin hears nothing more, so
    // the note is cleared here and the card goes with it.
    let enabled = || {
        crate::start::engine()
            .map(|e| e.cfg().is_enabled(crate::ui::spotify_player::ID))
            .unwrap_or(true)
    };
    // The card goes in from the panel stack's wrapper hook (the stack holds the activity card, the
    // voice panel and the account panel), `PanelView`'s render only asks for the next frame.
    if !user_stack_hooks(scan, base, log) {
        log.log("spotify player: off (no panel stack hook)");
        return;
    }
    // SAFETY: the functions are the client's own, and the hook goes on `PanelView`'s render and
    // the panel stack's wrapper only.
    let hook = unsafe {
        spotify_player::SpotifyPlayerHook::new(
            crate::hooks::ProcessMemory,
            builders,
            frames,
            move || {
                if !enabled() {
                    player.stop();
                    return None;
                }
                let now = phoecord_plugins::spotify_controls::unix_ms();
                let track = player.now_playing(now)?;
                let look = crate::start::engine()
                    .map(|e| crate::ui::spotify_player::look(&e.cfg()))
                    .unwrap_or_default();
                Some(spotify_player::Playing {
                    look,
                    position: track.position_secs(now),
                    length: track.length_secs(),
                    subsec_ms: (now.saturating_sub(track.start_ms) % 1000) as u32,
                    paused: track.paused_ms.is_some(),
                    modes: player.modes(now),
                    title: track.title,
                    artists: track.artists,
                    album: track.album,
                    cover: track.cover,
                    links: track.links,
                })
            },
            out,
        )
        .with_base(base)
    };
    let hook = std::sync::Arc::new(hook);
    crate::hooks::user_stack::set_top(hook.clone());
    panel_room(log);
    hooks.add(crate::found::View::AccountPanel, hook);
    crate::hooks::spotify_feed::start();
}

/// The lists' room for the Spotify card ([`crate::hooks::panel_room`]): without its fields the
/// card is drawn as before, over the end of the channel list.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
fn panel_room(log: &Logger) {
    use crate::hooks::{element_rules::refresh, panel_room, user_stack};
    if crate::hooks::skip::skipped("panel_room") {
        return;
    }
    let found = match crate::structural::current().map(|s| &s.targets.panel_height) {
        None => Err("no structural locators on this build".to_owned()),
        Some(found) => found.clone(),
    };
    let at = match found {
        Ok(at) => at,
        Err(why) => {
            log.log(&format!(
                "spotify player: the lists leave no room for the card ({why})"
            ));
            return;
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the locator read the fields from the panel render the stack hooks are on.
    let room =
        unsafe { panel_room::PanelRoom::new(crate::hooks::ProcessMemory, at, refresh::want, out) };
    user_stack::set_room(room);
    log.log("spotify player: the lists leave room for the card");
}

/// The plugins' buttons on the account panel, beside mute and deafen (#1159): pinned onto the
/// panel stack from its wrapper hook ([`crate::hooks::panel_buttons`]). Registered when a button
/// is wanted (`showButton` is not `false`) and the element, style, click and stack functions are
/// found; otherwise `loader.log` says why and the quick toggles stay the way to flip the plugin.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
pub fn panel_buttons_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{element, panel_buttons};
    use phoecord_transport::config::{Config, Paths};
    // VoiceTimeMachine's hotkey works without its button: a press then says why nothing is kept.
    #[cfg(windows)]
    crate::hooks::voice_replay::hotkey(Paths::resolve().config);
    if crate::hooks::skip::skipped("panel_buttons") {
        return log.log("panel buttons: off (PHOECORD_SKIP)");
    }
    // Set up even with every button switched off (`showButton`), so the settings page's switch
    // brings one back at once.
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    crate::ui::show_button::apply(&config);
    let buttons: Vec<panel_buttons::PanelButton> = panel_buttons::BUTTONS
        .iter()
        .take(panel_buttons::MAX_BUTTONS)
        .copied()
        .collect();
    let text = |e: crate::hooks::found::LocatorError| e.to_string();
    let found = (|| {
        let builders = scan.element_builders().map_err(text)?;
        let label = scan.element_text().map_err(text)?;
        let styling = scan.element_styling().map_err(text)?;
        scan.element_layout().map_err(text)?;
        let clicks = scan.element_clicks().map_err(text)?;
        let host = settings_host_of_process()?;
        Ok::<_, String>((builders, label, styling, clicks, host))
    })();
    let (found, label, styling, clicks, host) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("panel buttons: off ({e})")),
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_text(abs(label.rva))
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    // The controller is the client's own icon; without it, its glyph.
    let builders = match located_icons(base) {
        Ok(icons) => builders.with_icons(icons),
        Err(e) => {
            log.log(&format!("panel buttons: no icons, glyphs only ({e})"));
            builders
        }
    };
    if !user_stack_hooks(scan, base, log) {
        return log.log("panel buttons: off (no panel stack hook)");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let shown = panel_buttons::wanted(&config);
    let names: Vec<&str> = shown.iter().map(|b| b.plugin).collect();
    // SAFETY: the builders are the client's own, with their styling, layout, icons and clicks.
    let buttons = unsafe { panel_buttons::PanelButtons::new(builders, host, buttons, out) };
    if !buttons.route() {
        return log.log("panel buttons: off (the clicks are not routed)");
    }
    crate::hooks::user_stack::add_pin(buttons.clone());
    // The mute button's place is read live, and the name beside it makes room; without them the
    // buttons keep the fixed place of the default layout.
    #[cfg(native_hooks)]
    crate::hooks::element_ids::want_anchors(if names.is_empty() {
        0.0
    } else {
        panel_buttons::room(names.len())
    });
    hooks.add(
        crate::found::View::AccountPanel,
        panel_buttons::Entity(buttons),
    );
    log.log(&format!("panel buttons: on ({})", names.join(", ")));
}

/// Everywhere else there is no panel stack hook for the buttons (the structural hooks are
/// x86-64's, Windows and Linux): they stay off.
#[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
pub fn panel_buttons_surface(
    _hooks: &mut crate::hooks::view_wrap::ViewHooks,
    _scan: &crate::hooks::found::Scan<'_>,
    _base: usize,
    log: &Logger,
) {
    let config = phoecord_transport::config::Config::load(
        &phoecord_transport::config::Paths::resolve().config,
    )
    .unwrap_or_default();
    if !crate::hooks::panel_buttons::wanted(&config).is_empty() {
        log.log("panel buttons: off (no panel stack hook on this platform)");
    }
}

/// Everywhere else the card has no panel stack hook to ride on (the structural hooks are
/// x86-64's, Windows and Linux): it stays off.
#[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
pub fn spotify_player_surface(
    _hooks: &mut crate::hooks::view_wrap::ViewHooks,
    _scan: &crate::hooks::found::Scan<'_>,
    _base: usize,
    log: &Logger,
) {
    let config = phoecord_transport::config::Config::load(
        &phoecord_transport::config::Paths::resolve().config,
    )
    .unwrap_or_default();
    if crate::ui::spotify_player::wanted(&config) {
        log.log("spotify player: off (no panel stack hook on this platform)");
    }
}

/// Whether RoleColorEverywhere's message text is on at start (`colorChatMessages`).
pub fn role_colors_on(config: &phoecord_transport::config::Config) -> bool {
    config.is_enabled("role_color_everywhere")
        && plugin_flag(config, "role_color_everywhere", "colorChatMessages", false)
}

/// Whether the header marks are on at start: (UserVoiceShow's speaker, the clocks of MessageLatency
/// and TimezoneDB).
pub fn header_marks_on(config: &phoecord_transport::config::Config) -> (bool, bool) {
    (
        config.is_enabled("user_voice_show")
            && plugin_flag(config, "user_voice_show", "showInMessages", true),
        config.is_enabled("message_latency") || config.is_enabled("timezone_db"),
    )
}

/// The 2.4.9 message row ([`crate::hooks::row_ui`]): the UI kit's accessories, its clicks when
/// the click functions are found, and motion when the frame functions are.
#[allow(clippy::too_many_arguments)]
pub fn row_ui_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
    builders: crate::hooks::element::Builders,
    config: &phoecord_transport::config::Config,
    lang: &str,
) {
    use crate::hooks::{frames::Frames, row_ui};
    // SAFETY: the style's layout was located in this image.
    let mut builders = unsafe { builders.with_layout() };
    if row_settings(config).translate_button
        && let Ok(icons) = located_icons(base)
    {
        builders = builders.with_icons(icons);
    }
    // FakeNitro's emoji and stickers (2.4.10); once the rows are on, the plugin hides the embeds
    // they would show twice.
    match located_images(scan, base) {
        Ok(images) => {
            builders = builders.with_images(images);
            ROW_IMAGES.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Err(e) => log.log(&format!("message rows: no pictures ({e})")),
    }
    let builders = match scan.element_clicks() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(clicks) => builders.with_clicks(unsafe {
            crate::hooks::click::Clicks::at(
                base + clicks.target.interactivity_rva as usize,
                base + clicks.target.alloc_rva as usize,
            )
        }),
        Err(e) => {
            log.log(&format!("message rows: no buttons ({e})"));
            builders
        }
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("message rows: no motion ({e})"));
            None
        }
    };
    let shared = row_ui::Shared::new(frames.is_some());
    // The 2.0.x row (with a text column) is an element: no frame can be asked for it, so an
    // entrance would stay at its start until the next mouse move.
    if crate::hooks::message_row::text_column() != 0.0 {
        shared.end_entrances_at_once();
    }
    if builders.clicks.is_some() {
        let clicks = row_ui::RowClicks::new(
            shared.clone(),
            |channel, message| {
                // The plugin fetches the message and the translation: never on the UI thread.
                std::thread::spawn(move || {
                    use crate::hooks::menu_sink::MenuSink as _;
                    let click = phoecord_transport::menu::MenuClick::Message {
                        channel_id: channel,
                        message_id: message,
                    };
                    LazyMenu.click("translate", "translate", click);
                });
            },
            |message| {
                let model = phoecord_plugins::translate::shared_translations();
                if matches!(
                    model.get(message),
                    Some(
                        phoecord_plugins::translate::MessageTranslation::Translated {
                            native: true,
                            ..
                        }
                    )
                ) {
                    if in_process().is_none() {
                        // The proxy puts the text back, or drops the caption if it cannot.
                        crate::hooks::translations::dismiss_remote(message);
                    } else if let Some(channel) = model.channel_of(message) {
                        std::thread::spawn(move || {
                            use crate::hooks::menu_sink::MenuSink as _;
                            LazyMenu.click(
                                "translate",
                                phoecord_plugins::translate::MENU_DISMISS,
                                phoecord_transport::menu::MenuClick::Message {
                                    channel_id: channel,
                                    message_id: message,
                                },
                            );
                        });
                    }
                    return;
                }
                model.dismiss_card(message);
                crate::hooks::translations::dismiss_remote(message);
            },
        )
        .with_frames(frames)
        .with_show_inline(|channel_id, message_id| {
            std::thread::spawn(move || {
                use crate::hooks::menu_sink::MenuSink as _;
                LazyMenu.click(
                    phoecord_plugins::translate::ID,
                    phoecord_plugins::translate::MENU_SHOW_INLINE,
                    phoecord_transport::menu::MenuClick::Message {
                        channel_id,
                        message_id,
                    },
                );
            });
        })
        .with_rickroll(|channel, message| {
            // The plugin opens its window: never on the UI thread (P.8).
            std::thread::spawn(move || {
                use crate::hooks::menu_sink::MenuSink as _;
                let click = phoecord_transport::menu::MenuClick::Message {
                    channel_id: channel,
                    message_id: message,
                };
                let (plugin, entry) = (
                    phoecord_plugins::anti_rickroll::PLUGIN_ID,
                    phoecord_plugins::anti_rickroll::MENU_CHECK,
                );
                LazyMenu.click(plugin, entry, click);
            });
        })
        .with_remove_deleted(|channel, message| {
            // MessageLogger forgets the message: never on the UI thread (P.101).
            std::thread::spawn(move || {
                use crate::hooks::menu_sink::MenuSink as _;
                let click = phoecord_transport::menu::MenuClick::Message {
                    channel_id: channel,
                    message_id: message,
                };
                let (plugin, entry) = (
                    phoecord_plugins::message_logger::PLUGIN_ID,
                    phoecord_plugins::message_logger::MENU_REMOVE_DELETED,
                );
                LazyMenu.click(plugin, entry, click);
            });
        });
        if !clicks.route() {
            log.log("message rows: clicks not routed");
        }
    }
    log.log(&format!(
        "message rows: UI kit (buttons {}, motion {})",
        if builders.clicks.is_some() {
            "on"
        } else {
            "off"
        },
        if frames.is_some() { "on" } else { "off" },
    ));
    // Read once here: a change of `deleteStyle` or `editStyle` takes a client restart.
    let settings = row_settings(config);
    log.log(&format!(
        "message rows: MessageLogger deleteStyle = {} (overlay: red tint and cover; text: red text only)",
        settings.delete_style.name()
    ));
    log.log(&format!(
        "message rows: MessageLogger editStyle = {} (below: earlier versions small under the message; above: Vencord's, full size above the text)",
        settings.edit_style.name()
    ));
    // UserMessagesPronouns' pronouns after the name in the header (P.10) tell the header's
    // elements by their vtables, which are in the image.
    row_ui::set_image(base, client_image_len());
    ask_proxy_for_timeouts();
    ask_proxy_for_marks();
    // SAFETY: the builders and frames are the client's own, and `add` puts the hook on
    // `RowView`'s render only.
    unsafe {
        row_ui::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            frames,
            phoecord_i18n::Localizer::new(lang),
            settings,
            row_ui::Plugins {
                voice: crate::worker::header_marks_on(config).0,
                latency: crate::worker::header_marks_on(config).1,
                role_colors: role_colors_on(config),
                irc_colors: config.is_enabled("irc_colors"),
                edit_users: config.is_enabled("edit_users"),
                staff_tags: config.is_enabled("staff_tags"),
            },
            shared,
        );
    }
    message_body_surface(hooks, base, log, builders);
}

/// MessageLogger's red text (`deleteStyle = "text"`) where the client takes the body text's
/// colour ([`crate::hooks::body_tint`], the reference mod way): a hook on the body's builder, where the
/// structural locators found it. Whether the hook is in.
#[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
fn body_tint_hook(
    _base: usize,
    log: &Logger,
    _config: &phoecord_transport::config::Config,
) -> bool {
    log.log("message rows: body colour: off (Windows only for now)");
    false
}

/// MessageLogger keeps your own deleted message in place ([`crate::hooks::pending_delete`],
/// The reference mod way): hooks on Phoenix's pending delete, where the structural locators found it.
/// Whether the hooks are in.
#[cfg(not(any(
    all(windows, target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64")
)))]
fn pending_delete_hook(
    _base: usize,
    log: &Logger,
    _config: &phoecord_transport::config::Config,
) -> bool {
    log.log("message logger: own deletions: not kept in place (Windows and Linux only for now)");
    false
}

/// Linux: prepared with the views ([`prepare_linux_pending_delete`]), whose hook set is held here.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn pending_delete_hook(_: usize, _: &Logger, _: &phoecord_transport::config::Config) -> bool {
    false
}

/// Linux: StreamCodecSelector's detour on the voice codec list ([`crate::hooks::codecs`]),
/// prepared in the views' hook set when the plugin is on and its choices change something.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_stream_codecs(log: &Logger, set: &mut crate::hook::HookSet, base: usize) {
    use crate::hooks::codecs;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(preferences) = codecs::Preferences::from_table(
        config
            .plugins
            .get(codecs::ID)
            .filter(|_| config.is_enabled(codecs::ID)),
    ) else {
        return;
    };
    if crate::hooks::skip::skipped("stream_codecs") {
        return;
    }
    let found = match crate::structural::layouts().map(|l| &l.codec_list) {
        Some(Ok(found)) => *found,
        Some(Err(e)) => return log.log(&format!("stream codecs: off ({e})")),
        None => return log.log("stream codecs: off (no structural layouts)"),
    };
    let at = phoecord_sigs::locate::codecs::CodecList {
        serialize: base + found.serialize,
        ..found
    };
    // SAFETY: the serializer is the unique match of its structural locator in this image, with
    // the codec layout read from the client's own serializer.
    match unsafe { codecs::prepare(set, at, preferences) } {
        Ok(()) => log.log(&format!(
            "stream codecs: the codec list hooked (rva {:#x}, codec size {:#x})",
            found.serialize, found.size
        )),
        Err(e) => log.log(&format!("stream codecs: off ({e})")),
    }
}

/// Linux: NotificationVolume's and SecretRingToneEnabler's detour on the sound commands
/// ([`crate::hooks::sounds`]), prepared in the views' hook set when one of them is on.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_sounds(log: &Logger, set: &mut crate::hook::HookSet, base: usize) {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    // SAFETY: the structural locators ran on the client's image, which is at `base`.
    if let Some(on) = unsafe { crate::hooks::sounds::prepare_configured(log, set, base, &config) } {
        log.log(&on);
    }
}

/// Linux: the detours of BetterGifPicker, LoadingQuotes, QuickSwitcherFilter, BetterFriendList,
/// SplitLargeMessages, FormattingBar, BetterSearch, BetterRoleContext and StickerServerIcons, each
/// prepared in the views' hook set when its plugin is on. One that is not
/// found, or whose prologue is refused, is taken back whole and turns off that plugin's part alone.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_chat_and_menus(
    log: &Logger,
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) {
    use crate::hook::{HookError, HookSet};
    use crate::hooks::{
        cdn, format_bar, friends_page, gif_picker_start, loading_tip, quick_switcher, role_menu,
        search_menu, send_limit, skip::skipped, sticker_server_icons,
    };
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let alloc = scan.allocator().map(|a| base + a.rva as usize);
    let alloc = alloc.map_err(|e| e.to_string());
    // SAFETY (all): the structural locators ran on the client's image, which is at `base`.
    for on in [
        unsafe { crate::hooks::sidebar_widths::prepare_configured(log, set, base, &config) },
        unsafe { loading_tip::prepare_configured(log, set, base, &config) },
        unsafe { quick_switcher::prepare_configured(log, set, base, &config) },
        unsafe { send_limit::prepare_configured(log, set, base, &config) },
        unsafe { format_bar::prepare_configured(log, set, base, &config, alloc) },
        unsafe { friends_page::prepare_configured(log, set, base, &config) },
    ]
    .into_iter()
    .flatten()
    {
        log.log(&on);
    }
    let wanted = |id: &str, hook: &str| config.is_enabled(id) && !skipped(hook);
    let Some(layouts) = crate::structural::layouts() else {
        return log.log("chat and menu hooks: off (no structural layouts)");
    };
    let mut put = |id: &str, prepare: &mut dyn FnMut(&mut HookSet) -> Result<String, String>| {
        let before = set.len();
        match prepare(set) {
            Ok(on) => log.log(&format!("{id}: {on}")),
            Err(e) => {
                let _ = set.roll_back(before);
                log.log(&format!("{id}: off ({e})"));
            }
        }
    };
    let hook_log = || -> crate::hooks::guard::LogFn {
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l))
    };
    let refused = |e: HookError| e.to_string();
    let allocator = || {
        let found = scan.allocator().map_err(|e| e.to_string())?;
        Ok::<_, String>((
            base + found.rva as usize,
            base + found.target.dealloc_rva as usize,
        ))
    };
    if wanted(gif_picker_start::ID, "gif_picker_start") {
        put(gif_picker_start::ID, &mut |set| {
            let found = layouts.gif_picker_start.clone()?;
            // SAFETY: the target is the unique match of its locator in this image, and the mode
            // byte comes from the picker's own render.
            unsafe {
                gif_picker_start::prepare(set, base + found.new, found.mode, found.favorites)
            }
            .map_err(refused)?;
            Ok(format!(
                "on (GifPicker::new rva {:#x}, mode byte +{:#x}, favorites {})",
                found.new, found.mode, found.favorites
            ))
        });
    }
    if wanted(sticker_server_icons::ID, "sticker_server_icons") {
        put(sticker_server_icons::ID, &mut |set| {
            let rva = cdn::Builder::GuildIcon
                .locate(scan)
                .map_err(|e| e.to_string())?;
            // SAFETY: the target is the unique match of its locator in this image.
            unsafe { sticker_server_icons::prepare(set, base + rva as usize) }.map_err(refused)?;
            Ok(format!("on (the server icon's address, rva {rva:#x})"))
        });
    }
    // The rows are freed by the client's own function, picked by a weaker rule than on Windows and
    // never seen running: a wrong one would break the client's memory. On by hand until it is.
    if wanted(search_menu::ID, "search_menu")
        && std::env::var_os("PHOECORD_SEARCH_MENU").is_none_or(|v| v != "1")
    {
        log.log("better_search: its rows in the search menu are off on Linux until they are seen live (PHOECORD_SEARCH_MENU=1 shows them); typed filters work");
    } else if wanted(search_menu::ID, "search_menu") {
        put(search_menu::ID, &mut |set| {
            let found = layouts.search_menu.clone()?;
            let parts = search_menu::Parts {
                rows: base + found.rows,
                draw: base + found.draw,
                choose: base + found.choose,
                free: base + found.free,
                allocator: allocator()?,
            };
            // SAFETY: every function is the unique match of its locator in this image.
            unsafe { search_menu::prepare(set, parts, hook_log()) }.map_err(refused)?;
            Ok(format!("its filters are in the search menu ({found:x?})"))
        });
    }
    if role_menu::wanted(&config) && !skipped("role_menu") {
        put(role_menu::ID, &mut |set| {
            let found = layouts.role_menus.clone()?;
            let size = layouts.menu_item_size.clone()?;
            let icon = layouts.menu_icon.clone()?;
            let parts = role_menu::Parts {
                copy_id: base + found.copy_id,
                open: base + found.open,
                mention: base + found.mention,
                settings: base + found.settings,
                workspace: found.workspace.map(|w| role_menu::Workspace {
                    update: base + w.update,
                    type_id: base + w.type_id,
                }),
                allocator: allocator()?,
                size,
                icons: crate::ui::context_menu::IconFields::of(&icon),
                icon: Box::new(move |name| icon.id(name).unwrap_or(icon.none)),
            };
            // SAFETY: every function is the unique match of its locator in this image, and the
            // record's size and icon field were read from its own menus.
            unsafe { role_menu::prepare(set, parts, hook_log()) }.map_err(refused)?;
            role_menu::set_in_place();
            Ok(format!("on in the role menus ({found:x?})"))
        });
    }
}

/// Linux: the pending delete's record, prepared in the views' hook set, which `install_ui`
/// installs with the other threads held. Its removal is inlined on Stable 2.0.101321, so only the
/// record is hooked: your own deleted message is not taken off the screen when you delete it.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_pending_delete(log: &Logger, set: &mut crate::hook::HookSet, base: usize) {
    use crate::hooks::pending_delete;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let ignore_self = config
        .plugins
        .get("message_logger")
        .and_then(|t| t.get("ignoreSelf").or_else(|| t.get("ignore_self")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !config.is_enabled("message_logger")
        || ignore_self
        || crate::hooks::skip::skipped("pending_delete")
    {
        return;
    }
    let found = match crate::structural::layouts().map(|l| &l.pending_delete) {
        Some(Ok(found)) => *found,
        Some(Err(e)) => {
            return log.log(&format!(
                "message logger: own deletions: not kept in place ({e})"
            ));
        }
        None => {
            return log
                .log("message logger: own deletions: not kept in place (no structural layouts)");
        }
    };
    let remove = (found.remove != 0).then_some(base + found.remove);
    let before = set.len();
    // SAFETY: both targets are the unique matches of their structural locator in this image
    // (the removal only when it was found apart).
    match unsafe { pending_delete::prepare(set, base + found.record, remove) } {
        Ok(()) => {
            if remove.is_some() {
                pending_delete::KEEPS_OWN.store(true, std::sync::atomic::Ordering::Release);
            }
            log.log(&format!(
                "message logger: own deletions: the pending delete's record hooked (rva {:#x}){}",
                found.record,
                if remove.is_some() {
                    format!(" and its removal (rva {:#x})", found.remove)
                } else {
                    "; its removal is inlined on this build, so a deleted message of yours is not reported as kept".to_string()
                }
            ));
        }
        Err(e) => {
            let _ = set.roll_back(before);
            log.log(&format!(
                "message logger: own deletions: not kept in place ({e})"
            ));
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn pending_delete_hook(
    base: usize,
    log: &Logger,
    config: &phoecord_transport::config::Config,
) -> bool {
    use crate::hooks::pending_delete;
    let ignore_self = config
        .plugins
        .get("message_logger")
        .and_then(|t| t.get("ignoreSelf").or_else(|| t.get("ignore_self")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // Under `ignoreSelf` your own deletions are not kept: the client takes them off itself.
    if !config.is_enabled("message_logger")
        || ignore_self
        || crate::hooks::skip::skipped("pending_delete")
    {
        return false;
    }
    let Some(layouts) = crate::structural::layouts() else {
        log.log("message logger: own deletions: not kept in place (no structural layouts)");
        return false;
    };
    let found = match &layouts.pending_delete {
        Ok(found) => *found,
        Err(e) => {
            log.log(&format!(
                "message logger: own deletions: not kept in place ({e})"
            ));
            return false;
        }
    };
    if found.remove == 0 {
        log.log(
            "message logger: own deletions: not kept in place (the removal was not found apart)",
        );
        return false;
    }
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("message logger: own deletions: not kept in place (hook set poisoned)");
        return false;
    };
    // SAFETY: both targets are the unique matches of their structural locator in this image.
    let placed = set.install_new(|set| unsafe {
        pending_delete::prepare(set, base + found.record, Some(base + found.remove))
    });
    match placed {
        Ok(()) => {
            // Told to the plugin with the marks' subscription (`hooks::logger_marks`), or in
            // this process once the rows draw the marks.
            pending_delete::KEEPS_OWN.store(true, std::sync::atomic::Ordering::Release);
            log.log(&format!(
                "message logger: own deletions: kept in place (pending delete record rva {:#x}, removal rva {:#x})",
                found.record, found.remove
            ));
            true
        }
        Err(e) => {
            log.log(&format!(
                "message logger: own deletions: not kept in place ({e})"
            ));
            false
        }
    }
}

/// Whether MessageLogger's red text is wanted in the body's builder.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
fn body_red_wanted(config: &phoecord_transport::config::Config) -> bool {
    config.is_enabled("message_logger")
        && row_settings(config).delete_style == crate::ui::row_ui::DeleteStyle::Text
}

/// Whether the header's node hooks ([`header_nodes_hook`]) want to know which message the body's
/// builder builds: it builds the header too (Windows x64, where those hooks are).
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
fn header_frames_wanted(config: &phoecord_transport::config::Config) -> bool {
    let marks = header_marks_on(config);
    cfg!(windows)
        && (config.is_enabled("irc_colors")
            || config.is_enabled("edit_users")
            || config.is_enabled("user_messages_pronouns")
            || config.is_enabled("staff_tags")
            || marks.0
            || marks.1)
        && !crate::hooks::skip::skipped("header_nodes")
}

/// Where the body's builder is hooked on this build (MessageLogger's red text, and which message
/// the header is built for), when either is wanted and it was found; a miss is logged.
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
fn body_tint_found(
    log: &Logger,
    config: &phoecord_transport::config::Config,
) -> Option<phoecord_sigs::table::BodyColorsLayout> {
    if !(body_red_wanted(config) || header_frames_wanted(config))
        || crate::hooks::skip::skipped("body_tint")
    {
        return None;
    }
    let Some(layouts) = crate::structural::layouts() else {
        log.log("message rows: body colour: off (no structural layouts)");
        return None;
    };
    match &layouts.body_colors {
        Ok(found) => Some(*found),
        Err(e) => {
            log.log(&format!("message rows: body colour: off ({e})"));
            None
        }
    }
}

/// Prepares the body builder's hook in `set` (the caller installs it) and logs what happened:
/// MessageLogger's red text when `red` is on, and in any case which message the header is
/// built for ([`crate::hooks::header_nodes::building`]).
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
fn body_tint_place(
    set: &mut crate::hook::HookSet,
    base: usize,
    log: &Logger,
    found: phoecord_sigs::table::BodyColorsLayout,
    red: bool,
    install: impl FnOnce(&mut crate::hook::HookSet) -> Result<(), crate::hook::HookError>,
) -> bool {
    use crate::hooks::body_tint;
    let layout = body_tint::Layout {
        message_id: found.message_id,
        row_colors: found.row_colors,
    };
    // The same marks the row hook draws from: collapsed deleted messages are hidden anyway.
    let is_deleted = |id| phoecord_plugins::message_logger::shared_marks().is_deleted(id);
    let red_text = red.then(|| Box::new(is_deleted) as Box<dyn Fn(u64) -> bool + Send + Sync>);
    // SAFETY: the target is the unique match of its structural locator in this image, and the
    // layout was decoded from it.
    let placed = unsafe { body_tint::prepare(set, base + found.build, layout, red_text) }
        .and_then(|()| install(set));
    match placed {
        Ok(()) => {
            log.log(&format!(
                "message rows: body colour: {} in the body's builder (rva {:#x}, message id +{:#x}, colours +{:#x}); it names its message to the header hooks",
                if red { "deleted text red" } else { "no red text" },
                found.build,
                found.message_id,
                found.row_colors
            ));
            true
        }
        Err(e) => {
            log.log(&format!("message rows: body colour: off ({e})"));
            false
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn body_tint_hook(base: usize, log: &Logger, config: &phoecord_transport::config::Config) -> bool {
    let Some(found) = body_tint_found(log, config) else {
        return false;
    };
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("message rows: body colour: off (hook set poisoned)");
        return false;
    };
    let before = set.len();
    body_tint_place(&mut set, base, log, found, body_red_wanted(config), |set| {
        set.install_since(before)
    })
}

/// Lets the header hooks read whose message a header is built for, and says where from. Which
/// message: told by the body builder's hook ([`crate::hooks::body_tint`]), which builds the header
/// too, by id. Its author is read off the row's `Rc<Message>` when the row renders (the builder is
/// not handed a `Message`) and kept by id.
#[cfg(any(all(windows, target_arch = "x86_64"), target_os = "macos"))]
pub fn header_authors(layouts: &phoecord_sigs::table::Layouts) -> Result<String, String> {
    use crate::hooks::header_nodes;
    let (author, body, row) = match (
        &layouts.message_author,
        &layouts.body_colors,
        &layouts.message_row,
    ) {
        (Ok(author), Ok(body), Ok(row)) => (author, body, row),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return Err(e.clone()),
    };
    if row.rc == 0 || row.message_id != author.message_id {
        return Err(format!(
            "the row's message id +{:#x} is not the serializer's +{:#x}",
            row.message_id, author.message_id
        ));
    }
    header_nodes::set_message_layout(header_nodes::MessageLayout {
        build_id: body.message_id,
        row_rc: row.rc,
        row_value: row.value,
        message_id: author.message_id,
        guild_id: author.guild_id,
        author: author.author,
        user: author.user,
        user_id: author.user_id,
    });
    Ok(format!(
        "authors read off the row's message (row +{:#x} -> +{:#x}, author +{:#x} -> +{:#x} +{:#x}; builder id +{:#x})",
        row.rc, row.value, author.author, author.user, author.user_id, body.message_id
    ))
}

/// IrcColors' colour, the pronouns and the header marks where message headers are UI nodes
/// (Discord 2.0.x, [`crate::hooks::header_nodes`]): a detour on the name producers and the name
/// calls pointed at PhoeCord's, where the structural locators found them. Whether they are in.
#[cfg(all(windows, target_arch = "x86_64"))]
fn header_nodes_hook(
    base: usize,
    log: &Logger,
    config: &phoecord_transport::config::Config,
) -> bool {
    use crate::hooks::{header_nodes, row_ui};
    let plugins = row_ui::Plugins {
        voice: header_marks_on(config).0,
        latency: header_marks_on(config).1,
        role_colors: false,
        irc_colors: config.is_enabled("irc_colors"),
        edit_users: config.is_enabled("edit_users"),
        staff_tags: config.is_enabled("staff_tags"),
    };
    let colours = plugins.irc_colors || plugins.edit_users;
    row_ui::start_edits(config);
    let pronouns = config.is_enabled("user_messages_pronouns");
    if (!plugins.voice && !plugins.latency && !plugins.staff_tags && !colours && !pronouns)
        || crate::hooks::skip::skipped("header_nodes")
    {
        return false;
    }
    let Some(layouts) = crate::structural::layouts() else {
        log.log("message header: off (no structural layouts)");
        return false;
    };
    let nodes = match &layouts.header_nodes {
        Ok(nodes) => nodes,
        Err(e) => {
            log.log(&format!(
                "message header: off ({e}); the row hook looks for the name in the row's elements"
            ));
            return false;
        }
    };
    let found = header_nodes::Found {
        sites: nodes.sites.iter().map(|rva| base + rva).collect(),
        child_node: base + nodes.child_node,
        text: nodes
            .text
            .map(|t| [base + t.node_new, base + t.text_color, base + t.push_text]),
        // Without IrcColors or EditUsers the colour is never changed: the producers are left alone.
        producers: if colours {
            nodes.name_color.iter().map(|rva| base + rva).collect()
        } else {
            Vec::new()
        },
        color_arg: nodes.name_color_arg,
    };
    let decorate: header_nodes::Decorate =
        Box::new(move |message| row_ui::header_decor(&plugins, message));
    let authors = match header_authors(layouts) {
        Ok(read) => read,
        Err(why) => format!("authors from the gateway only ({why})"),
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("message header: off (hook set poisoned)");
        return false;
    };
    // SAFETY: every address is from `phoecord-sigs`' header locators on this image: the
    // `call rel32`s of `child_node`, the client's node functions and the name producers.
    let placed =
        set.install_new(|set| unsafe { header_nodes::prepare(set, &found, decorate, hook_log) });
    match placed {
        Ok((calls, producers)) => {
            header_nodes::set_on();
            log.log(&format!(
                "message header: on ({calls} name call(s), {producers} colour producer(s); IrcColors {}, EditUsers {}, pronouns {pronouns}, marks {}, staff tags {}; {authors})",
                plugins.irc_colors,
                plugins.edit_users,
                plugins.voice || plugins.latency,
                plugins.staff_tags,
            ));
            true
        }
        Err(e) => {
            log.log(&format!("message header: off ({e})"));
            false
        }
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn header_nodes_hook(_: usize, log: &Logger, _: &phoecord_transport::config::Config) -> bool {
    // macOS says so itself (`prepare_name_colours` in `macos/entry.rs`).
    if !cfg!(target_os = "macos") {
        log.log("message header: node hooks off (Windows x64 only for now)");
    }
    false
}

/// Linux: the hook set is held by the views' preparation here, so the red text is prepared with
/// them instead ([`prepare_linux_body_tint`]).
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn body_tint_hook(_: usize, _: &Logger, _: &phoecord_transport::config::Config) -> bool {
    false
}

/// Linux: MessageLogger's red text, prepared in the views' hook set, which `install_ui` installs
/// with the other threads held.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_body_tint(log: &Logger, set: &mut crate::hook::HookSet, base: usize) {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if let Some(found) = body_tint_found(log, &config) {
        body_tint_place(set, base, log, found, body_red_wanted(&config), |_| Ok(()));
    }
}

/// Linux: RoleColorEverywhere's member list headers (P.57), when the plugin is on with `memberList`,
/// prepared in the views' hook set as [`prepare_linux_body_tint`]. Whether it is in the set. A
/// header builder that is not located or not hooked is marked for the plugin list.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_linux_member_header(log: &Logger, set: &mut crate::hook::HookSet, base: usize) -> bool {
    use crate::hooks::member_header::{self, ID};
    use phoecord_transport::config::{Config, Paths};
    let off = |why: &str| {
        phoecord_transport::parts::mark_off(phoecord_transport::parts::MEMBER_HEADER);
        why.to_owned()
    };
    let found = match crate::structural::current().map(|s| &s.targets.member_header) {
        Some(Ok(found)) => Ok(*found),
        Some(Err(e)) => Err(off(e)),
        None => Err(off("no structural locators on this build")),
    };
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("role_color_everywhere")
        || !plugin_flag(&config, "role_color_everywhere", "memberList", true)
    {
        return false;
    }
    if crate::hooks::skip::skipped("member_header") {
        log.log(&format!("{ID}: off (PHOECORD_SKIP)"));
        return false;
    }
    let out: crate::hooks::guard::LogFn = std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let before = set.len();
    let prepared = found.and_then(|h| {
        // SAFETY: the header builder and its theme lookup are the matches of the structural locator
        // in this image, with the arguments it counted.
        unsafe { member_header::prepare(set, base + h.builder, base + h.theme, h.args, out) }
            .map(|()| h)
            .map_err(|e| off(&e.to_string()))
    });
    match prepared {
        Ok(h) => {
            log.log(&format!(
                "{ID}: prepared (header builder {:#x}, {} arguments)",
                h.builder, h.args
            ));
            true
        }
        Err(e) => {
            // Nothing of it was live, so this cannot fail.
            let _ = set.roll_back(before);
            log.log(&format!("{ID}: off ({e})"));
            false
        }
    }
}

/// MessageLogger's red text and earlier versions in the message row's body on 2.0.x
/// ([`crate::hooks::message_body`]): hooks the closures that render the body, where the
/// structural locators found them; without them the row keeps both as before.
fn message_body_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    base: usize,
    log: &Logger,
    builders: crate::hooks::element::Builders,
) {
    use crate::hooks::{abi, message_body};
    let Some(layouts) = crate::structural::layouts() else {
        return;
    };
    let body = match &layouts.message_body {
        Ok(body) => body,
        Err(e) => return log.log(&format!("message rows: body: off ({e})")),
    };
    let layout = message_body::Layout {
        name: base + body.name,
        name_len: body.name_len,
        len: body.len,
    };
    // How a `Div`'s style is reached, from the client's own accessor: without it the red text is
    // a wrapper only.
    let div_style = builders.styling.and_then(|styling| {
        let mut code = [0u8; 40];
        abi::Memory::read(
            &crate::hooks::ProcessMemory,
            styling.style as usize,
            &mut code,
        )
        .then(|| message_body::DivStyle::decode(&code))
        .flatten()
    });
    message_body::configure(layout);
    log.log(&format!(
        "message rows: body: {} render closures (cells {:?}, value {:#x} bytes; div style {})",
        body.closures.len(),
        body.closures.iter().map(|c| c.cell).collect::<Vec<_>>(),
        body.len,
        if div_style.is_some() {
            "read"
        } else {
            "not recognised: red on a wrapper only"
        },
    ));
    let cells = body.closures.iter().map(|c| c.cell).collect::<Vec<_>>();
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own; `add` puts each hook on the body closure whose
    // cell it is given (sigs' `message_body`, in `message_body_render`'s order), and the layout
    // was decoded from this image.
    unsafe {
        message_body::add(
            hooks,
            crate::hooks::ProcessMemory,
            builders,
            crate::hooks::header_name::Image {
                base,
                len: client_image_len(),
            },
            &cells,
            layout,
            div_style,
            crate::hooks::row_ui::ROW_KEYS,
            out,
        );
    }
}

/// ForceOwnerCrown on the client's own crown: sets the "is owner" flag of the owner's member row
/// before the row is built ([`crate::hooks::owner_crown`]). Whether the hook is in.
#[cfg(not(windows))]
pub fn owner_crown_hook(_scan: &crate::hooks::found::Scan<'_>, _base: usize, log: &Logger) -> bool {
    // It installs its own detour under the hook set's lock, which the Linux UI install holds
    // while the surfaces are prepared; and its entry is a Win64 one (3.4.4).
    log.log("owner crown: no native crown (Windows only for now)");
    false
}

#[cfg(windows)]
pub fn owner_crown_hook(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) -> bool {
    use crate::hooks::owner_crown;
    if crate::hooks::skip::skipped("owner_crown") {
        return false;
    }
    let row = match scan.member_row_build() {
        Ok(row) => row,
        Err(e) => {
            log.log(&format!("owner crown: no native crown ({e})"));
            return false;
        }
    };
    // Filled by this process's plugins: the observer's behind a proxy (task 2.4.28).
    let owner = |guild| phoecord_plugins::names::shared_names().owner(guild);
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("owner crown: no native crown (hook set poisoned)");
        return false;
    };
    // SAFETY: the target is the unique match of its locator in this image.
    let placed = set.install_new(|set| unsafe {
        owner_crown::prepare(set, base + row.rva as usize, Box::new(owner))
    });
    match placed {
        Ok(()) => {
            log.log("owner crown: on the client's own crown");
            true
        }
        Err(e) => {
            log.log(&format!("owner crown: no native crown ({e})"));
            false
        }
    }
}

pub fn plugin_flag(
    config: &phoecord_transport::config::Config,
    plugin: &str,
    key: &str,
    default: bool,
) -> bool {
    config
        .plugins
        .get(plugin)
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_bool())
        .unwrap_or(default)
}

/// PinDMs' saved pins, read when the list hooks go in (2.4.25): in an in-process launch `READY`
/// goes past before the plugin sees any event, so without this the pinned DMs would move up only
/// after the first menu click. The plugin's own first read is then skipped.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub fn seed_pins(log: &Logger) {
    use phoecord_plugins::pin_dms::{
        KV_CATEGORIES, KV_PINNED, PLUGIN_ID, SETTING_PINNED, shared_pins,
    };
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    let mut store = phoecord_transport::host::KvStore::new(paths.data.join("plugins"));
    let categories = store.get(PLUGIN_ID, KV_CATEGORIES);
    let kv = store.get(PLUGIN_ID, KV_PINNED);
    let setting = Config::load(&paths.config).ok().and_then(|cfg| {
        let v = cfg.plugins.get(PLUGIN_ID)?.get(SETTING_PINNED)?;
        Some(phoecord_core::Val::from_json(serde_json::to_value(v).ok()?))
    });
    let pins = shared_pins();
    pins.refresh_muted(
        store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_MUTED),
        store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_MUTED_OPEN),
    );
    if pins.load_saved(categories, kv, setting) {
        log.log(&format!(
            "pin_dms: {} saved pin(s) read in {} categor(y/ies)",
            pins.pinned().len(),
            pins.categories().len()
        ));
    }
}

/// Re-reads PinDMs' categories every second (every 100 ms for a few seconds after a click on a
/// dialog or a header, [`crate::hooks::lists::expect_change`]): through the proxy the menu's clicks and the
/// category dialog are handled in the proxy's process, which writes the store this process's
/// list hooks read.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub fn watch_pins() {
    use phoecord_plugins::pin_dms::{KV_CATEGORIES, KV_PINNED, PLUGIN_ID, shared_pins};
    use phoecord_transport::config::Paths;
    let dir = Paths::resolve().data.join("plugins");
    let _ = std::thread::Builder::new()
        .name("phoecord-pins".into())
        .spawn(move || {
            loop {
                std::thread::sleep(crate::hooks::lists::read_every());
                let mut store = phoecord_transport::host::KvStore::new(dir.clone());
                let read = shared_pins().refresh(
                    store.get(PLUGIN_ID, KV_CATEGORIES),
                    store.get(PLUGIN_ID, KV_PINNED),
                );
                note_pins_read(read);
                shared_pins().refresh_muted(
                    store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_MUTED),
                    store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_MUTED_OPEN),
                );
                shared_pins().refresh_dms(store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_DMS));
            }
        });
}

/// Logs once each way a store read met a click applied in the loader: kept over a read the
/// proxy had not written yet (expected after a header click), or given up after the hold.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
fn note_pins_read(read: phoecord_plugins::pin_dms::Refreshed) {
    use phoecord_plugins::pin_dms::Refreshed;
    use std::sync::atomic::{AtomicBool, Ordering};
    static KEPT: AtomicBool = AtomicBool::new(false);
    static EXPIRED: AtomicBool = AtomicBool::new(false);
    let (flag, line) = match read {
        Refreshed::KeptClick => (
            &KEPT,
            "pin_dms: a store read older than the click was skipped (the click stays)",
        ),
        Refreshed::ClickExpired => (
            &EXPIRED,
            "pin_dms: the store never showed the click within the hold; took the store's",
        ),
        Refreshed::Took | Refreshed::Nothing => return,
    };
    if !flag.swap(true, Ordering::Relaxed) {
        Logger::from_env().log(line);
    }
}

/// Which list plugins (2.3.19) are on at start.
pub fn lists_on() -> crate::ui::lists::On {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    crate::ui::lists::On {
        pin_dms: config.is_enabled("pin_dms"),
    }
}

/// Whether PinDMs draws its categories' headers in the DM list (its `categoryHeaders`, on unless
/// set off), read at start.
pub fn pin_headers_on() -> bool {
    use phoecord_plugins::pin_dms::{PLUGIN_ID, SETTING_HEADERS};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    config
        .plugins
        .get(PLUGIN_ID)
        .and_then(|t| t.get(SETTING_HEADERS))
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// UserVoiceShow's badge after the recipient's name in the DM list on Discord 2.0.x, where the DM
/// row builds GPUI `Div`s ([`crate::hooks::dm_name`], the reference mod voice-indicator on the DM list).
/// Registered when `user_voice_show` and its `showInMemberList` are on at start, the DM row's name
/// call is decoded (`dm name` layout) and the element functions (with text, styling and layout)
/// are found; the `Svg` builders draw the client's icon, else the glyph.
#[cfg(target_arch = "x86_64")]
pub fn dm_name_surface(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) {
    use crate::hooks::{dm_name, element, name_marks::NameMark};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("user_voice_show")
        || !plugin_flag(&config, "user_voice_show", "showInMemberList", true)
    {
        return;
    }
    if crate::hooks::skip::skipped("dm_name") {
        return log.log("dm name: off (PHOECORD_SKIP)");
    }
    let Some(layouts) = crate::structural::layouts() else {
        return log.log("dm name: off (no structural layouts)");
    };
    let found = match &layouts.dm_name {
        Ok(found) => found,
        Err(e) => return log.log(&format!("dm name: off ({e})")),
    };
    if found.children != element::CHILDREN {
        return log.log(&format!(
            "dm name: off (a Div keeps its children at +{:#x} on this build, not +{:#x})",
            found.children,
            element::CHILDREN
        ));
    }
    let builders = scan.element_builders().and_then(|b| {
        Ok((
            b,
            scan.element_text()?,
            scan.element_styling()?,
            scan.element_layout()?,
        ))
    });
    let (div, text, styling) = match builders {
        Ok((div, text, styling, _)) => (div, text, styling),
        Err(e) => return log.log(&format!("dm name: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            base + div.rva as usize,
            base + div.target.push_child_rva as usize,
            base + div.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let (builders, icons) = match located_icons(base) {
        Ok(icons) => (builders.with_icons(icons), true),
        Err(_) => (builders, false),
    };
    let voice = phoecord_plugins::user_voice_show::shared_voice();
    let marks: dm_name::Marks = Box::new(move |user| {
        voice
            .badge_of(user)
            .map(NameMark::from)
            .into_iter()
            .collect()
    });
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: the site, the island and the frame offsets are `phoecord-sigs`' DM row locator's on
    // this image, for its own convention, and the builders are the client's own.
    let done = unsafe {
        dm_name::install(
            base + found.site,
            &found.island,
            found.some,
            found.user,
            builders,
            marks,
            hook_log,
        )
    };
    match done {
        Ok(()) => log.log(&format!(
            "dm name: voice badge on (site +{:#x}, recipient at frame +{:#x}/+{:#x}, icons: {icons})",
            found.site, found.some, found.user
        )),
        Err(e) => log.log(&format!("dm name: off ({e})")),
    }
}

/// ImageZoom on the client's media viewer (2.3.18): registered on `Viewer`'s render only when
/// `image_zoom` is on at start, the build is `checked` and its viewer layout has something the
/// callback may do (`hooks::image_zoom::wanted`: the zoom write, confirmed on 0.1.0.2498 by probe
/// v7). The message menu's zoom window stays the plugin's other way in, on every build. The wheel's zoom and the lens are Win32's: on Linux only the kept zoom
/// (`saveZoomValues`) is written.
#[cfg(target_arch = "x86_64")]
pub fn image_zoom_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    build: Option<&str>,
    checked: Result<(), String>,
    log: &Logger,
) {
    use crate::hooks::image_zoom;
    use crate::ui::image_zoom::Settings;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(settings) = Settings::from_config(&config) else {
        return;
    };
    // A part left off is marked for the plugin list (#1205).
    let off = |why: &str| {
        phoecord_transport::parts::mark_off(phoecord_transport::parts::IMAGE_VIEWER);
        log.log(&format!("image zoom: viewer off ({why})"));
    };
    if let Err(e) = checked {
        return off(&e);
    }
    let Some(layout) = image_zoom::for_build(build) else {
        return off("no viewer layout for this build, 2.5.1");
    };
    if !image_zoom::wanted(&layout) {
        return off("the zoom write is not confirmed for this build");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    hooks.add(
        crate::found::View::MediaViewer,
        image_zoom::ViewerZoom::new(crate::hooks::ProcessMemory, layout, settings, out),
    );
    log.log("image zoom: on the media viewer");
}

/// The client behaviour patches the user switched on (2.3.20, AlwaysTrust). Each is located and
/// hooked on its own. Returns whether at least one is on.
#[cfg(target_arch = "x86_64")]
pub fn install_behaviour_patches(
    log: &Logger,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> bool {
    use crate::hooks::behaviour;
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return false;
    }
    let wanted = match Config::load(&paths.config) {
        Ok(cfg) => behaviour::wanted(&cfg),
        Err(e) => {
            log.log(&format!(
                "{}: off ({} not readable: {e:#})",
                behaviour::ID,
                paths.config.display()
            ));
            return false;
        }
    };
    if wanted.is_empty() {
        return false;
    }
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log(&format!("{}: off (hook set poisoned)", behaviour::ID));
        return false;
    };
    let before = set.len();
    let mut on = Vec::new();
    for patch in wanted {
        let name = patch.setting();
        let prepared = match patch.locate(scan) {
            // SAFETY: the target is the unique match of this patch's locator in this image.
            Ok(rva) => unsafe { behaviour::prepare(&mut set, patch, base + rva as usize) }
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match prepared {
            Ok(()) => on.push(name),
            Err(e) => log.log(&format!("{}: {name} off ({e})", behaviour::ID)),
        }
    }
    if on.is_empty() {
        return false;
    }
    match set.install_since(before) {
        Ok(()) => {
            log.log(&format!("{}: patched ({})", behaviour::ID, on.join(", ")));
            true
        }
        Err(e) => {
            log.log(&format!("{}: not installed ({e})", behaviour::ID));
            false
        }
    }
}

/// The picture URL hook (2.3.8) on the running client, for Windows and macOS arm64: USRBG's
/// banners, Decor's decorations, EditUsers' pictures, AlwaysAnimate and StickerServerIcons.
/// `base` is where the client's image is loaded. Whether it went in.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub fn install_picture_hook(
    log: &Logger,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> bool {
    use crate::hooks::cdn;
    use phoecord_plugins::picture_overrides::shared_pictures;
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return false;
    }
    // An unreadable config is already reported by the patches before this one.
    let Ok(cfg) = Config::load(&paths.config) else {
        return false;
    };
    if !cdn::wanted(&cfg) {
        return false;
    }
    let model = shared_pictures();
    // A switched-off `[plugins.picture_hook]` keeps its pictures out even when USRBG or
    // Decor installs the hook (`fill` checks it too).
    let filled = if cfg.is_enabled(cdn::ID) {
        cdn::fill(&cfg, &model)
    } else {
        cdn::Filled::default()
    };
    if filled.refused > 0 {
        log.log(&format!(
            "{}: {} entries refused (a banner needs a user id, every picture an https URL)",
            cdn::ID,
            filled.refused
        ));
    }
    // EditUsers' pictures are in the settings; its observer copy follows them from here on.
    crate::hooks::row_ui::start_edits(&cfg);
    // USRBG and Decor fill the model later, from their databases. AlwaysAnimate (P.46)
    // needs the hook without any picture to swap.
    let animate = cfg.is_enabled(cdn::ANIMATE_PLUGIN);
    let swap = !model.is_empty() || cdn::plugins_on(&cfg);
    // StickerServerIcons needs the server icon's detour alone.
    let icons = cfg.is_enabled(cdn::ICONS_PLUGIN);
    if !swap && !animate && !icons {
        log.log(&format!("{}: off (no pictures to show)", cdn::ID));
        return false;
    }
    let allocator = match scan.allocator() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("{}: off ({e})", cdn::ID));
            return false;
        }
    };
    let shims = (
        base + allocator.rva as usize,
        base + allocator.target.dealloc_rva as usize,
    );
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    if !cdn::attach(shims, model.clone(), hook_log) {
        return false;
    }
    cdn::set_modes(animate, swap, icons);
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log(&format!("{}: off (hook set poisoned)", cdn::ID));
        return false;
    };
    let before = set.len();
    let mut on = Vec::new();
    for builder in cdn::builders(swap, cfg.is_enabled(cdn::EDIT_USERS), animate, icons) {
        let name = builder.name();
        let prepared = match builder.locate(scan) {
            // SAFETY: `attach` has the client's allocator; the target is the unique match
            // of this builder's locator in this image.
            Ok(rva) => unsafe { cdn::prepare(&mut set, builder, base + rva as usize) }
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match prepared {
            Ok(()) => on.push(builder),
            Err(e) => log.log(&format!("{}: {name} off ({e})", cdn::ID)),
        }
    }
    if on.is_empty() {
        return false;
    }
    match set.install_since(before) {
        Ok(()) => {
            let names: Vec<&str> = on.iter().map(|b| b.name()).collect();
            log.log(&format!("{}: hooked ({})", cdn::ID, names.join(", ")));
            // Each kind on its own: a plugin whose builder missed must not edit the client's
            // data for a picture nobody swaps.
            if swap {
                cdn::mark_hooked(&model, &on);
                // On a proxy launch USRBG and Decor run in the proxy: their pictures come over
                // the pipe (#978). The proxy also learns this way that EditUsers' banners can
                // be shown.
                let banner = on.contains(&cdn::Builder::UserBanner)
                    && (cfg.is_enabled("usrbg") || cfg.is_enabled(cdn::EDIT_USERS));
                // Both: 2.0.x asks by product number, and Decor's stand-in one would show a
                // broken picture where nobody swaps it.
                let decoration = on.contains(&cdn::Builder::Decoration)
                    && on.contains(&cdn::Builder::Product)
                    && cfg.is_enabled("decor");
                if (banner || decoration) && crate::worker::in_process().is_none() {
                    crate::hooks::picture_feed::start(banner, decoration, &|l: &str| log.log(l));
                }
            }
            true
        }
        Err(e) => {
            log.log(&format!("{}: not installed ({e})", cdn::ID));
            false
        }
    }
}

/// The client's `Svg` builders, for the icon buttons.
pub fn located_icons(base: usize) -> Result<crate::hooks::element::Icons, String> {
    use crate::hooks::element::{Icons, Two};
    let found = crate::structural::current()
        .ok_or("no structural locators")?
        .targets
        .tweaks
        .svg
        .as_ref()
        .map_err(Clone::clone)?;
    // SAFETY: each address is the structural locator's match for that function in this image.
    Ok(unsafe {
        Icons {
            new: std::mem::transmute::<usize, Two>(crate::hooks::element::returns_through_slot(
                base + found.new,
            )),
            path: std::mem::transmute::<
                usize,
                unsafe extern "C-unwind" fn(usize, usize, *const u8, usize),
            >(crate::hooks::element::returns_through_slot(
                base + found.path,
            )),
            into_any: std::mem::transmute::<usize, Two>(
                crate::hooks::element::returns_through_slot(base + found.into_any),
            ),
            style_box: found.style_box,
            size: found.size,
        }
    })
}

/// A click on the Spotify player card's buttons on a proxy launch: the proxy's SpotifyControls
/// calls Spotify (#544).
pub fn player_action_to_proxy(action: &str) -> Result<(), String> {
    let msg = crate::ipc::modal_event(
        crate::ui::spotify_player::ID,
        &phoecord_core::UiEvent::PlayerAction { action },
    )
    .ok_or("no message for the click")?;
    pipe::current_pipe_name()
        .and_then(|name| pipe::send_all(&name, &[msg]))
        .map_err(|e| format!("the proxy was not told ({e})"))
}

/// A click on a message row on a proxy launch (MessageClickActions runs in the proxy, which
/// knows the messages from the wire): the proxy runs the plugin and answers with the client's
/// own commands it asked for (`message.click`, `message.commands`).
pub fn message_click_to_proxy(
    press: &crate::hooks::message_click::Press,
) -> Result<Vec<(phoecord_core::MessageCommand, u64)>, String> {
    let msg = Msg::MessageClick {
        id: 1,
        message: press.message,
        count: press.count,
        ctrl: press.ctrl,
        shift: press.shift,
        backspace: press.backspace,
    };
    let answer = pipe::current_pipe_name()
        .and_then(|name| pipe::request(&name, &msg))
        .map_err(|e| {
            format!("the proxy was not told ({e}; an older proxy does not know message clicks)")
        })?;
    match answer {
        Msg::MessageCommands { error: Some(e), .. } => Err(format!("the proxy ran nothing ({e})")),
        Msg::MessageCommands { commands, .. } => Ok(commands
            .iter()
            .filter_map(|c| Some((c.command()?, c.message)))
            .collect()),
        other => Err(format!("the proxy answered {other:?}")),
    }
}

/// How long a double click's listener waits for the proxy's answer: the plugin decides a reply
/// or an edit at once, so a longer wait is a stuck proxy, and the UI thread must not hang on it.
const ROW_CLICK_WAIT: Duration = Duration::from_millis(400);

/// [`message_click_to_proxy`] on a thread of its own, waited for at most [`ROW_CLICK_WAIT`]; after
/// a wait that ran out, the double clicks of the next seconds do nothing at once.
pub(crate) fn message_click_waiting(
    press: crate::hooks::message_click::Press,
) -> Result<Vec<(phoecord_core::MessageCommand, u64)>, String> {
    // On Linux the text listener may have needed the same answer on mouse-down.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some((window, _)) = crate::hooks::click::last_context()
        && let Some(answer) = crate::hooks::message_click::selection::take(window, press)
    {
        return answer;
    }
    static WAIT: crate::hooks::ask::Wait = crate::hooks::ask::Wait::new();
    WAIT.ask(
        "phoecord-row-click",
        std::time::Instant::now(),
        ROW_CLICK_WAIT,
        move || message_click_to_proxy(&press),
    )?
}

/// Queues the commands the proxy's plugin asked for, for the listener that is running.
fn queue_message_commands(commands: &[(phoecord_core::MessageCommand, u64)]) {
    for (command, message) in commands {
        if let Err(e) = crate::hooks::message_command::shared().queue(*command, *message) {
            say_row_click_failed(&format!("message {message}: {command:?} not run ({e})"));
        }
    }
}

/// Says why a message row click did nothing: the first time, then every 50th, so a click that
/// keeps failing is in the log without filling it.
fn say_row_click_failed(why: &str) {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n.is_multiple_of(50) {
        Logger::from_env().log(&format!("message row clicks: {why} ({} so far)", n + 1));
    }
}

/// Whether the background surface (3.1.4) is registered: the theme's `[background]` is then
/// served and drawn.
pub static BACKGROUND_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The built-in plugins that put a button in the title bar (`MenuKind::TitleBar`, #541): the
/// surface is registered only while one is on at start. QuestMaster's opens its window.
/// CollapsibleUI's is the loader's own, with a menu. ChannelTabs' are its bookmarks.
const TITLE_BAR_PLUGINS: &[&str] = &[
    "rmcord",
    "quest_master",
    COLLAPSIBLE_UI,
    phoecord_plugins::channel_tabs::PLUGIN_ID,
];

const COLLAPSIBLE_UI: &str = phoecord_plugins::collapsible_ui::PLUGIN_ID;

/// ShowTimeoutDuration on the proxy transport: the observer sees no REST responses, so the
/// authors of the history's messages are known to the proxy's plugin only.
pub fn ask_proxy_for_timeouts() {
    use crate::hooks::{ask, row_ui};
    let fetch = |message| {
        let name = pipe::current_pipe_name().ok()?;
        match pipe::request(&name, &Msg::TimeoutGet { id: 1, message }).ok()? {
            Msg::TimeoutValue {
                until_ms,
                hover_only,
                ..
            } => Some(until_ms.map(|until_ms| row_ui::Timeout {
                until_ms,
                hover_only,
            })),
            _ => None,
        }
    };
    let (stale, retry) = (Duration::from_secs(30), Duration::from_secs(5));
    // An answer slower than the row waits for is drawn when it lands.
    let kept = |message, last: Option<row_ui::Timeout>, answer: Option<_>| {
        if last != answer {
            row_ui::redraw_at(message, std::time::Instant::now());
        }
    };
    match ask::spawn_telling("phoecord-timeout-ask", stale, retry, fetch, kept) {
        Ok(asked) => row_ui::set_remote_timeouts(Box::new(move |message| {
            let on = crate::start::observer()
                .is_some_and(|e| e.cfg().is_enabled("show_timeout_duration"));
            let limit = Duration::from_millis(20);
            on.then(|| asked.get_waiting(message, std::time::Instant::now(), limit))?
        })),
        Err(e) => Logger::from_env().log(&format!("message rows: no timeout thread ({e})")),
    }
}

/// Whether the proxy runs `plugin` for this launch: the observer follows the same `config.toml`,
/// and an in-process launch has no observer (its own plugins answer).
pub(crate) fn proxy_runs(plugin: &str) -> bool {
    crate::start::observer().is_some_and(|e| e.cfg().is_enabled(plugin))
}

/// AntiRickroll's line on history messages, TimezoneDB's clock and WhoReacted's faces on the
/// proxy transport: only the proxy's plugins have them, asked by message id off the UI thread.
pub fn ask_proxy_for_marks() {
    use crate::hooks::{ask, row_ui};
    use phoecord_plugins::{anti_rickroll, timezone_db, who_reacted};
    const STALE: Duration = Duration::from_secs(30);
    const RETRY: Duration = Duration::from_secs(1);
    let ask = |msg: Msg| pipe::request(&pipe::current_pipe_name().ok()?, &msg).ok();
    let no_thread = |what: &str, e: std::io::Error| {
        Logger::from_env().log(&format!("message rows: no {what} thread ({e})"));
    };
    let now = std::time::Instant::now;

    let rickrolls = ask::spawn_telling(
        "phoecord-rickroll-ask",
        STALE,
        RETRY,
        move |message| match ask(Msg::RickrollGet { id: 1, message })? {
            Msg::RickrollValue {
                found,
                custom,
                channel,
                ..
            } => Some(Some(found.then_some((channel, custom)))),
            _ => None,
        },
        move |message, last, answer| {
            if last.flatten() != answer.flatten() {
                row_ui::redraw_at(message, now());
            }
        },
    )
    .map_err(|e| no_thread("rickroll", e))
    .ok();
    let zones = ask::spawn_telling(
        "phoecord-zone-ask",
        STALE,
        RETRY,
        move |message| match ask(Msg::ZoneGet { id: 1, message })? {
            Msg::ZoneValue {
                offset_min: None,
                pending: true,
                ..
            } => {
                // The author is being looked up: draw, and so ask, again.
                row_ui::redraw_at(message, now() + RETRY);
                Some(None)
            }
            Msg::ZoneValue {
                offset_min, h24, ..
            } => Some(Some(timezone_db::Clock {
                offset_min,
                h24,
                pending: false,
            })),
            _ => None,
        },
        move |message, last: Option<timezone_db::Clock>, answer| {
            let drawn =
                |c: Option<timezone_db::Clock>| c.and_then(|c| Some((c.offset_min?, c.h24)));
            if drawn(last) != drawn(answer) {
                row_ui::redraw_at(message, now());
            }
        },
    )
    .map_err(|e| no_thread("local time", e))
    .ok();
    #[cfg(native_hooks)]
    let reactions = (!cfg!(target_os = "linux"))
        .then(|| crate::hooks::reactions::Remote::start(Some(row_ui::redraw_at)))
        .flatten();
    row_ui::set_remote_marks(row_ui::RemoteMarks {
        rickroll: Box::new(move |message| {
            let asked = rickrolls.as_ref()?;
            // The line makes the row taller: wait for the first answer, as the timeouts do.
            let limit = Duration::from_millis(20);
            proxy_runs(anti_rickroll::PLUGIN_ID)
                .then(|| asked.get_waiting(message, now(), limit))?
                .flatten()
        }),
        zone: Box::new(move |message| {
            let asked = zones.as_ref()?;
            proxy_runs(timezone_db::PLUGIN_ID).then(|| asked.get(message, now()))?
        }),
        #[cfg(native_hooks)]
        reactions: Box::new(move |message| {
            let remote = reactions.as_ref()?;
            let (shown, _) =
                proxy_runs(who_reacted::PLUGIN_ID).then(|| remote.show(message, now()))??;
            (!shown.is_empty()).then_some(shown)
        }),
        #[cfg(not(native_hooks))]
        reactions: Box::new(|_| None),
    });
}

/// How the rows show edit history: whether it is inline (not behind the "History" link) and in
/// which style. `editHistory` is one choice: `link` (behind the link, the default), `below`,
/// `above` (inline, in that style) or `off` (nothing is kept, nothing is drawn). Unset, the
/// earlier `inlineEdits` and `editStyle` keys decide, as before.
pub fn edit_history_rows(
    history: Option<&str>,
    legacy_inline: bool,
    legacy_style: Option<&str>,
) -> (bool, crate::ui::row_ui::EditStyle) {
    use crate::ui::row_ui::EditStyle;
    match history.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("link") => (false, EditStyle::Below),
        Some("below") => (true, EditStyle::Below),
        Some("above") => (true, EditStyle::Above),
        // Off: nothing is kept, so the rows have nothing to draw either way.
        Some("off") => (false, EditStyle::Below),
        _ => (
            legacy_inline,
            legacy_style.map_or(EditStyle::Below, EditStyle::parse),
        ),
    }
}

/// The settings of the 2.4.9 row: `[plugins.message_logger]`'s `deleteStyle`, `inlineEdits` and
/// `collapseDeleted` (Vencord's names; `deleteStyle` defaults to `overlay` and `inlineEdits` to off, as the settings list shows),
/// PhoeCord's `editStyle` (`below`, the default, or `above`, Vencord's look),
/// the "Translate" button while Translate is on, and where the row's message text starts.
pub fn row_settings(config: &phoecord_transport::config::Config) -> crate::ui::row_ui::RowSettings {
    use crate::ui::row_ui::{DeleteStyle, RowSettings};
    let translate =
        |key: &str| config.is_enabled("translate") && plugin_flag(config, "translate", key, true);
    let logger = config.plugins.get("message_logger");
    let flag = |key: &str, default: bool| {
        logger
            .and_then(|t| t.get(key))
            .and_then(|v| v.as_bool())
            .unwrap_or(default)
    };
    let (inline_edits, edit_style) = edit_history_rows(
        logger
            .and_then(|t| t.get("editHistory"))
            .and_then(|v| v.as_str()),
        flag("inlineEdits", false),
        logger
            .and_then(|t| t.get("editStyle"))
            .and_then(|v| v.as_str()),
    );
    RowSettings {
        delete_style: logger
            .and_then(|t| t.get("deleteStyle"))
            .and_then(|v| v.as_str())
            .map_or(DeleteStyle::Overlay, DeleteStyle::parse),
        inline_edits,
        edit_style,
        collapse_deleted: flag("collapseDeleted", false),
        translate_button: translate("quickTranslate"),
        text_column: crate::hooks::message_row::text_column(),
    }
}

/// Whether the message rows got the image functions: FakeNitro's pictures are drawn.
pub static ROW_IMAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The client's image length from its base: the PE's on Windows, the mappings' span on Linux.
pub fn client_image_len() -> usize {
    #[cfg(windows)]
    {
        crate::entry::image_len() as usize
    }
    #[cfg(not(windows))]
    {
        crate::hooks::image_range().map_or(0, |r| r.len())
    }
}

/// Plugin quick toggles on the account panel (2.3.17): registered only when
/// `[plugins.quick_toggles]` names a plugin at start and the functions they are built with are
/// found.
pub fn account_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    switch_rows: Result<crate::locators::settings_page::SettingsPage, String>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{account, element, switch};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let ids = crate::ui::account::wanted(&config);
    if ids.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(why) = crate::hooks::skip::not_run_on_mac("account_toggles") {
        return log.log(&format!("account panel surface: off ({why})"));
    }
    // The switches are a card pinned over the panel's root: styled, laid out (2.3.17, run on
    // 0.1.0.2208).
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_styling()?)))
        .and_then(|both| {
            scan.element_layout()?;
            Ok(both)
        })
        .map_err(|e| e.to_string())
        .and_then(|both| {
            Ok((
                both,
                switch_rows?,
                crate::worker::settings_host_of_process()?,
            ))
        });
    let ((builders, styling), rows, host) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("account panel surface: off ({e})"));
            return;
        }
    };
    let Some(switch_layout) = switch::layout_for_build(Some(scan.build)) else {
        log.log("account panel surface: off (no switch row layout for this build)");
        return;
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_styling(element::Styling::at(
                abs(styling.rva),
                abs(styling.target.interactivity_rva),
                abs(styling.target.default_style_rva),
                abs(styling.target.alloc_rva),
            ))
            .with_layout(),
            switch::Switches::at(
                abs(rows.switch_row_rva),
                abs(rows.switch_label_rva),
                abs(rows.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on `PanelView`'s render
    // only.
    let surface = unsafe {
        account::QuickToggles::new(
            crate::hooks::ProcessMemory,
            builders,
            switches,
            host,
            ids,
            out,
        )
    };
    #[cfg(target_os = "macos")]
    log.log("account panel surface: on, not run on a Mac before");
    hooks.add(crate::found::View::AccountPanel, surface);
}

/// GifProviderSwitcher's selector on the GIF picker (P.12): registered only when the plugin is on
/// at start and every function it is built, pinned and clicked with is found.
pub fn gif_provider_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{element, gif_provider};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("gif_provider_switcher") {
        return;
    }
    let text = |e: crate::hooks::found::LocatorError| e.to_string();
    let found = (|| {
        let builders = scan.element_builders().map_err(text)?;
        let styling = scan.element_styling().map_err(text)?;
        scan.element_layout().map_err(text)?;
        let label = scan.element_text().map_err(text)?;
        let clicks = scan.element_clicks().map_err(text)?;
        let host = settings_host_of_process()?;
        Ok::<_, String>((builders, styling, label, clicks, host))
    })();
    let (builders, styling, label, clicks, host) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("gif provider selector: off ({e})")),
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            abs(builders.rva),
            abs(builders.target.push_child_rva),
            abs(builders.target.into_any_rva),
        )
        .with_text(abs(label.rva))
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    let picker = gif_provider::Picker::default();
    let drawn = picker.clone();
    if !gif_provider::route(host.clone(), move |app| drawn.redraw(app)) {
        return log.log("gif provider selector: off (the click is not routed)");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on the picker's render
    // only.
    let surface = unsafe {
        gif_provider::GifProviderHook::new(crate::hooks::ProcessMemory, builders, host, picker, out)
    };
    hooks.add(crate::found::View::GifPicker, surface);
}

/// The toolbox over the title bar (2.3.23): registered only when `[plugins.toolbox]` names a
/// plugin at start and every function it is built and pinned with is found.
pub fn toolbox_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    switch_rows: Result<crate::locators::settings_page::SettingsPage, String>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{element, switch, toolbox};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(wanted) = crate::ui::toolbox::wanted(&config) else {
        return;
    };
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_styling()?)))
        .and_then(|both| {
            // Pinning writes into the style: never without its layout on this build.
            scan.element_layout()?;
            Ok(both)
        })
        .map_err(|e| e.to_string())
        .and_then(|both| {
            Ok((
                both,
                switch_rows?,
                crate::worker::settings_host_of_process()?,
            ))
        });
    let ((builders, styling), rows, host) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("toolbox surface: off ({e})"));
            return;
        }
    };
    let Some(switch_layout) = switch::layout_for_build(Some(scan.build)) else {
        log.log("toolbox surface: off (no switch row layout for this build)");
        return;
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_styling(element::Styling::at(
                abs(styling.rva),
                abs(styling.target.interactivity_rva),
                abs(styling.target.default_style_rva),
                abs(styling.target.alloc_rva),
            ))
            .with_layout(),
            switch::Switches::at(
                abs(rows.switch_row_rva),
                abs(rows.switch_label_rva),
                abs(rows.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    // The button with a menu (2.3.23) needs the text element, the click functions and a route for
    // the click; without any of them the first switch stays.
    let builders = match (scan.element_text(), scan.element_clicks()) {
        (Ok(text), Ok(clicks)) => {
            // SAFETY: each address is the unique match of that function's locator in this image.
            let with_button = unsafe {
                builders
                    .with_text(abs(text.rva))
                    .with_clicks(crate::hooks::click::Clicks::at(
                        abs(clicks.target.interactivity_rva),
                        abs(clicks.target.alloc_rva),
                    ))
            };
            if toolbox::route(host.clone()) {
                with_button
            } else {
                log.log("toolbox surface: no button, the click is not routed");
                builders
            }
        }
        _ => builders,
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on `ChromeView`'s render
    // only.
    let surface = unsafe {
        toolbox::ToolboxHook::new(
            crate::hooks::ProcessMemory,
            builders,
            switches,
            host,
            wanted,
            out,
        )
    };
    hooks.add(crate::found::View::WindowChrome, surface);
}

/// Serves and draws `theme`'s `[background]` picture, or stops drawing one (3.1.4). Does nothing
/// while the background surface is not registered. The loopback server starts on the first
/// picture. `covered`: the animated background ([`crate::backdrop`]) shows it, or something else in
/// its place.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    target_os = "macos",
    target_os = "linux"
))]
pub(crate) fn apply_background(theme: &crate::theme::Theme, covered: bool, log: &Logger) {
    use crate::theme::serve::PictureServer;
    static SERVER: std::sync::OnceLock<Option<PictureServer>> = std::sync::OnceLock::new();
    if !crate::worker::BACKGROUND_ON.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    crate::hooks::background::set_cover(
        theme
            .background
            .as_ref()
            .is_none_or(|b| b.fit == crate::theme::BackgroundFit::Cover),
    );
    crate::hooks::background::set_ground(theme.background.as_ref().and_then(|b| b.color));
    // An animated picture or an effect that is shown behind the client already.
    let image = theme
        .background
        .as_ref()
        .and_then(|b| b.image.as_ref())
        .filter(|_| !covered);
    let file = match image {
        Some(crate::theme::Picture::File(path)) => Some(path),
        Some(crate::theme::Picture::Url(url)) => {
            // An https link: the client's image element loads it itself, no server needed.
            if let Some(Some(server)) = SERVER.get() {
                let _ = server.set(None);
            }
            crate::hooks::background::set_url(Some(url));
            log.log(&format!("background: {url}"));
            return;
        }
        None => None,
    };
    let Some(file) = file else {
        if let Some(Some(server)) = SERVER.get() {
            let _ = server.set(None);
        }
        crate::hooks::background::set_url(None);
        return;
    };
    let server = SERVER.get_or_init(|| match PictureServer::start() {
        Ok(server) => Some(server),
        Err(e) => {
            log.log(&format!("background: off (no loopback server: {e})"));
            None
        }
    });
    let Some(server) = server else {
        return;
    };
    match server.set(Some(file)) {
        Ok(url) => {
            crate::hooks::background::set_url(url.as_deref());
            log.log(&format!("background: {}", file.display()));
        }
        Err(e) => {
            crate::hooks::background::set_url(None);
            log.log(&format!("background: not drawn ({e})"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::row_ui::{DeleteStyle, EditStyle};

    fn config(toml: &str) -> phoecord_transport::config::Config {
        toml::from_str(toml).expect("a config")
    }

    /// Each plugin that draws in the message rows turns them on by itself.
    #[test]
    fn the_plugin_list_on_linux_says_what_is_off() {
        use phoecord_transport::parts::{MEMBER_ROW, State, Status, VIDEO_PLAYER, state};
        // Discord 2.0.x: no member row view, the profile's user known.
        let on = Status::new(
            "2.0.101989".into(),
            super::linux_parts_off(false, true, &[]),
        );
        assert!(matches!(
            state("platform_indicators", &on),
            Some(State::Inactive { .. })
        ));
        for partly in ["user_voice_show", "image_zoom"] {
            assert!(
                matches!(state(partly, &on), Some(State::Partly { .. })),
                "{partly}"
            );
        }
        for whole in [
            "picture_in_picture",
            "view_icons",
            "hide_nitro_clutter",
            "role_color_everywhere",
        ] {
            assert_eq!(state(whole, &on), None, "{whole}");
        }
        let failed = super::linux_parts_off(true, false, &[VIDEO_PLAYER]);
        assert!(!failed.iter().any(|p| p == MEMBER_ROW));
        let on = Status::new("2.0.1".into(), failed);
        assert!(state("picture_in_picture", &on).is_some());
        assert!(state("view_icons", &on).is_some());
    }

    #[test]
    fn any_plugin_with_a_mark_in_the_rows_turns_them_on() {
        for id in [
            "message_logger",
            "show_timeout_duration",
            "message_latency",
            "timezone_db",
            "staff_tags",
            "anti_rickroll",
            "fake_nitro",
        ] {
            let on = config(&format!("[plugins.{id}]\nenabled = true\n"));
            assert!(message_rows_wanted(&on), "{id}");
        }
        let faces = config("[plugins.who_reacted]\nenabled = true\n");
        assert_eq!(message_rows_wanted(&faces), !cfg!(target_os = "linux"));
        assert!(!message_rows_wanted(&config("")));
    }

    #[test]
    fn quick_translate_follows_the_plugin_and_its_own_toggle() {
        let enabled = |value: &str| {
            row_settings(&config(&format!("[plugins.translate]\n{value}"))).translate_button
        };
        assert!(enabled("enabled=true\nreplaceText=false"));
        assert!(!enabled("enabled=true\nquickTranslate=false"));
        assert!(!enabled("enabled=false"));
    }

    /// The in-Discord settings page writes "Text (red text)" as `deleteStyle = "text"` in
    /// `[plugins.message_logger]`; the rows read it as the text style.
    #[test]
    fn the_saved_text_style_reaches_the_rows() {
        let saved = config("[plugins.message_logger]\nenabled = true\ndeleteStyle = \"text\"\n");
        assert_eq!(row_settings(&saved).delete_style, DeleteStyle::Text);
        let unset = config("[plugins.message_logger]\nenabled = true\n");
        assert_eq!(row_settings(&unset).delete_style, DeleteStyle::Overlay);
    }

    /// The one `editHistory` choice sets both the inline switch and the style; unset, the
    /// earlier `inlineEdits` and `editStyle` keys still decide.
    #[test]
    fn the_edit_history_choice_reaches_the_rows() {
        let rows = |t: &str| {
            let r = row_settings(&config(&format!("[plugins.message_logger]\n{t}")));
            (r.inline_edits, r.edit_style)
        };
        assert_eq!(rows(""), (false, EditStyle::Below));
        assert_eq!(rows("editHistory = \"link\"\n"), (false, EditStyle::Below));
        assert_eq!(rows("editHistory = \"below\"\n"), (true, EditStyle::Below));
        assert_eq!(rows("editHistory = \"above\"\n"), (true, EditStyle::Above));
        // The choice wins over the earlier keys.
        assert_eq!(
            rows("editHistory = \"link\"\ninlineEdits = true\neditStyle = \"above\"\n"),
            (false, EditStyle::Below)
        );
        // Earlier configs: the old keys.
        assert_eq!(
            rows("inlineEdits = true\neditStyle = \"above\"\n"),
            (true, EditStyle::Above)
        );
    }

    /// "Above the text (Vencord)" is saved as `editStyle = "above"`; unset (every config
    /// before this setting) keeps the earlier versions under the message.
    #[test]
    fn the_saved_edit_style_reaches_the_rows() {
        let saved = config("[plugins.message_logger]\nenabled = true\neditStyle = \"above\"\n");
        assert_eq!(row_settings(&saved).edit_style, EditStyle::Above);
        let below = config("[plugins.message_logger]\neditStyle = \"below\"\n");
        assert_eq!(row_settings(&below).edit_style, EditStyle::Below);
        let unset = config("[plugins.message_logger]\nenabled = true\n");
        assert_eq!(row_settings(&unset).edit_style, EditStyle::Below);
        let none = config("");
        assert_eq!(row_settings(&none).edit_style, EditStyle::Below);
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;

    /// An observer that missed both `READY`s learns the two accounts from the proxy's answer.
    #[test]
    fn the_proxys_answer_brings_both_accounts_to_an_observer_that_missed_their_readys() {
        let shared = phoecord_transport::host::Shared::new(std::env::temp_dir());
        let engine = phoecord_transport::Engine::new(
            phoecord_plugin_runtime::Chain::new(Vec::new()),
            shared,
            phoecord_transport::config::Config::default(),
        );
        let answer = |accounts: Vec<(u64, Vec<u64>)>, shown| Msg::AccountValue {
            id: 1,
            user_id: Some(202),
            accounts,
            shown,
            first: Some(101),
        };
        let one = answer(vec![(202, vec![22])], None);
        assert_eq!(take_account(&engine, &one), (true, false));
        let both = answer(vec![(101, vec![11, 33]), (202, vec![22, 33])], Some(101));
        assert_eq!(take_account(&engine, &both), (true, true));
        let line = crate::ipc::encode_line(&both).unwrap();
        assert_eq!(crate::ipc::decode_line(&line).unwrap(), both);
        let account = engine.shared.account.lock().unwrap();
        assert_eq!(account.user_id, Some(202));
        assert_eq!(
            account.profile_account(Some(22), None),
            Some((202, "the open server"))
        );
        assert_eq!(
            account.profile_account(Some(33), None),
            Some((101, "the last channel opened"))
        );
        assert_eq!(
            account.profile_account(None, Some(22)),
            Some((101, "the last channel opened"))
        );
    }
}
