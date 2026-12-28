//! `DllMain` and the worker thread.
//!
//! `DllMain` runs under the loader lock, so it does the bare minimum: disable thread
//! notifications and, in the main client process only, start the worker with a raw
//! `CreateThread`. Electron child processes (`--type=` on the command line) load the DLL too, for
//! export forwarding, and then do nothing else. Everything else (log file, client
//! version, signatures, hooks) happens on the worker once the lock is released.

use crate::{
    ipc::{self, Msg},
    log::Logger,
    pipe, signatures, version,
};
// The profile surfaces and the plugin menus' sinks live in the worker shared with Linux.
#[cfg(target_arch = "x86_64")]
use crate::worker::{
    InProcessMenu, IpcMenu, LazyMenu, avatar_surface, profile_surface, role_button_surface,
};
use std::{
    ffi::c_void,
    panic,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, HMODULE, TRUE},
        System::{
            Environment::GetCommandLineW,
            LibraryLoader::{DisableThreadLibraryCalls, GetModuleHandleW},
            SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH},
            Threading::CreateThread,
        },
    },
    core::BOOL,
};

/// `DllMain`. Exported by name so the loader finds it; not part of the forwarded API.
///
/// # Safety
/// Called by the Windows loader only.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, reserved: *mut c_void) -> BOOL {
    match reason {
        DLL_PROCESS_ATTACH => {
            // SAFETY: `module` is this DLL's handle; `worker` has the thread-start signature and
            // needs no argument. The thread handle is closed straight away (we never join).
            unsafe {
                DisableThreadLibraryCalls(module);
                if is_child() {
                    return TRUE;
                }
                // Safe mode: before anything reads the config.
                crate::safe_mode::enter_from_env();
                // Gate-only (2.4.30): the access gate's hook and nothing else, for a build
                // PhoeCord was not checked on (`choice::ENV_GATE_ONLY`).
                let gate_only = crate::choice::gate_only_from_env();
                // `full_ready` (2.2.7): `IDENTIFY` leaves before the worker could hook it, so this
                // one hook goes in now, before the client's code runs (no logging here).
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::hooks::client_state::early_install();
                }
                // `access_gate` (2.4.26): searches live (no signature table entry involved,
                // `hooks::access_gate`'s module doc); installed early so it is in before the
                // client's own sign-in path runs, the same reasoning as `client_state` above.
                #[cfg(target_arch = "x86_64")]
                crate::hooks::access_gate::early_install();
                // PhoeCord Portable (M8): Phoenix's token goes to the portable folder, not to the
                // PC's Credential Manager; only with `PHOECORD_PORTABLE_ROOT` set, first of all
                // so no read of the real store can come before it.
                #[cfg(target_arch = "x86_64")]
                crate::hooks::portable::early_install();
                // 2.2.4: every outgoing frame, `IDENTIFY` too, in an in-process launch.
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::hooks::gateway_send_text::early_install();
                }
                // 2.3.19: the DM list's detour passes through until the worker turns it on.
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::hooks::lists::early_install();
                }
                // Animated backgrounds: the client's composition tree is noted as it is made.
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::backdrop::early_install();
                }
                let h = CreateThread(
                    std::ptr::null(),
                    0,
                    Some(worker),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                );
                if !h.is_null() {
                    CloseHandle(h);
                }
            }
        }
        // FreeLibrary (reserved == null), not process exit: hooks point into this image, so they
        // must be removed before it is unmapped. On process exit nothing needs undoing.
        DLL_PROCESS_DETACH if reserved.is_null() => {
            #[cfg(target_arch = "x86_64")]
            crate::hooks::detour::uninstall_poll();
            #[cfg(target_arch = "x86_64")]
            crate::hooks::voice_flow::uninstall();
            #[cfg(target_arch = "x86_64")]
            crate::backdrop::uninstall();
            if let Ok(set) = crate::hook::global().try_lock() {
                let _ = set.uninstall_all();
            }
        }
        _ => {}
    }
    TRUE
}

/// Whether this process is an Electron child (command line has `--type=`).
fn is_child() -> bool {
    // SAFETY: `GetCommandLineW` returns a pointer to the process's own NUL-terminated command
    // line, valid for the life of the process; it takes no locks, so it is fine under the loader
    // lock. The length is found by scanning to the terminator.
    let cmd = unsafe {
        let p = GetCommandLineW();
        if p.is_null() {
            return false;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    };
    version::is_child_process(&cmd)
}

/// Detects the build from the exe mapped in this process. `.text`'s hash is then taken from the
/// exe file on disk ([`version::file_text_hash`]) when it can be read, because another DLL loaded
/// before this worker runs (another injected mod) may have patched code in memory already.
///
/// Returns the build and the mapped image when its code differs from the file's, which is when
/// [`analyze`] finds functions in the file's bytes instead (see [`version::file_text`]).
fn detect(
    log: &Logger,
    exe: &std::path::Path,
) -> Result<(version::ClientVersion, Option<&'static [u8]>), String> {
    let image = mapped_image()?;
    let (mut v, hash) = version::detect_both(image, exe).map_err(|e| e.to_string())?;
    let mut patched = None;
    match hash {
        Ok(h) if h == v.text_hash => {}
        Ok(h) => {
            patched = Some(image);
            log.log(&format!(
                "in-memory .text differs from {} (sha256 {}): another DLL changed code before the \
                 loader; the build is identified by the file",
                exe.display(),
                v.text_hash
            ));
            v.text_hash = h;
        }
        Err(e) => log.log(&format!(
            "cannot hash .text of {}: {e}; using the in-memory hash",
            exe.display()
        )),
    }
    Ok((v, patched))
}

/// The exe already mapped in this process.
fn mapped_image() -> Result<&'static [u8], String> {
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process.
    // The first page holds the PE headers (the loader maps whole pages); `SizeOfImage` bytes from
    // the base are the mapped image, and we read only the headers, `.text` and the version
    // resource, all of which are mapped.
    unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return Err("cannot get host module handle".into());
        }
        let size = crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000))
            .map_err(|e| e.to_string())?;
        Ok(std::slice::from_raw_parts(base, size))
    }
}

unsafe extern "system" fn worker(_: *mut c_void) -> u32 {
    // A panic must never unwind into the client's process.
    let _ = panic::catch_unwind(run);
    // 2.3.19: the lists' early order runs only once the worker confirmed it on this build; any
    // way out of `run` that did not (an unknown build, an early return, a panic) turns it off.
    #[cfg(all(windows, target_arch = "x86_64"))]
    let _ = panic::catch_unwind(|| {
        if crate::hooks::lists::settle() {
            Logger::from_env()
                .log("lists: early order off (the worker did not confirm it on this build)");
        }
    });
    0
}

/// What the worker tells the proxy about the UI layer.
struct Report {
    version: version::ClientVersion,
    detect_ms: u64,
    ui: bool,
    reason: Option<String>,
}

fn run() {
    let log = Logger::from_env();
    log.begin_session();
    // Portable mode (`phoecord_core::portable`): `phoecord launch` gave this client its folders.
    if let Some(root) = std::env::var_os(phoecord_core::portable::ENV_ROOT) {
        log.log(&format!(
            "portable: root {}",
            std::path::Path::new(&root).display()
        ));
    }
    #[cfg(target_arch = "x86_64")]
    crate::hooks::portable::report(&log);
    #[cfg(target_arch = "x86_64")]
    configure_restart(&log);
    #[cfg(target_arch = "x86_64")]
    configure_taskbar(&log);
    #[cfg(target_arch = "x86_64")]
    start_oneko(&log);
    #[cfg(target_arch = "x86_64")]
    configure_full_ready(&log);
    #[cfg(target_arch = "x86_64")]
    configure_access_gate(&log);
    // Logged here, not from inside `analyze`: `access_gate`'s search needs no signature table
    // entry, so its result must not depend on whether `analyze` can identify the build from one
    // (an unknown build is exactly the case worth seeing this hook's result on — and the one it
    // was live-verified on, module doc).
    #[cfg(target_arch = "x86_64")]
    report_access_gate(&log);
    crate::ui_check::start();
    if crate::choice::gate_only_from_env() {
        // Gate-only (2.4.30): the access gate, the message alerts it leaves held (#1096) and
        // Phoenix's own restart through `phoecord launch` (so the next start is gate-only too);
        // no other hook, no plugins, no transport.
        log.log(&format!(
            "phoecord-loader {} gate-only: only the access gate and the message alerts are hooked",
            env!("CARGO_PKG_VERSION")
        ));
        #[cfg(target_arch = "x86_64")]
        gate_only_message_alerts(&log);
        return;
    }
    crate::ui::safe_mode::start(&log);
    #[cfg(target_arch = "x86_64")]
    start_soundboard_to_voice(&log);
    crate::voice_flow::start(&log, launched_in_process());
    if let Some(r) = analyze(&log) {
        report_to_proxy(&log, r);
    }
}

/// One log line when the running Phoenix is not the build `signatures/discord.json` supports
/// (2.4.22); the compiled-in manifest only, so the loader never reaches the network for it.
fn warn_unsupported(log: &Logger, installed: Option<&str>) {
    let manifest = crate::supported::Manifest::builtin();
    if let Some(line) = crate::supported::mismatch_line(installed, &manifest) {
        log.log(&line);
    }
}

/// Retries in the background (this is our own thread, never the client's), a few times, then
/// gives up quietly: no proxy means a client started without `phoecord run`, which is fine.
fn report_to_proxy(log: &Logger, r: Report) {
    let name = match pipe::current_pipe_name() {
        Ok(n) => n,
        Err(e) => return log.log(&format!("ipc: cannot name the pipe: {e}")),
    };
    // MessageLogger reads a message deleted before PhoeCord saw it from Phoenix's own cache:
    // in this process (in-process launch) and, over the pipe, in the proxy.
    let store_dir =
        phoecord_transport::phoenix_store::data_dir_here().map(|d| d.display().to_string());
    if let Some(dir) = &store_dir {
        phoecord_transport::phoenix_store::set_data_dir(std::path::PathBuf::from(dir));
    }
    let msgs = [
        Msg::Hello {
            loader_version: env!("CARGO_PKG_VERSION").to_string(),
            client_version: r.version.file_version.clone(),
            text_hash: r.version.text_hash.clone(),
            pid: std::process::id(),
            detect_ms: r.detect_ms,
        },
        Msg::Status {
            ui: r.ui,
            reason: r.reason,
        },
        // Last: an older proxy drops the connection at a type it does not know.
        Msg::PhoenixStore {
            dir: store_dir.clone().unwrap_or_default(),
        },
    ];
    // For a proxy that comes later than the tries below, or is started anew (`report::Told`).
    crate::report::keep(&msgs);
    let mut last = None;
    for (i, delay) in ipc::CONNECT_DELAYS_MS.iter().enumerate() {
        std::thread::sleep(Duration::from_millis(*delay));
        match pipe::send_all(&name, &msgs) {
            Ok(()) => {
                return log.log(&format!("ipc: reported to the proxy (attempt {})", i + 1));
            }
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        log.log(&format!(
            "ipc: no proxy reachable on {name} ({e}); giving up, the client runs without it"
        ));
    }
}

/// Identifies the build and resolves signatures; `None` when the build is unknown.
fn analyze(log: &Logger) -> Option<Report> {
    let exe = std::env::current_exe().unwrap_or_default();
    log.log(&format!(
        "phoecord-loader {} started in {}",
        env!("CARGO_PKG_VERSION"),
        exe.display()
    ));
    // Set by `phoecord launch --channel phoenix` (2.2.8): in `in-process` the loader starts the
    // transport itself (2.2.7, after the build is known).
    let launched = crate::choice::Launched::from_env();
    match &launched {
        Some(l) => log.log(&format!("launched with transport {}", l.mode.name())),
        None => log.log("no transport from phoecord launch: proxy-era behaviour"),
    }

    let started = Instant::now();
    let (v, patched_image) = match detect(log, &exe) {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("cannot identify client build: {e}"));
            return None;
        }
    };
    let detect_ms = started.elapsed().as_millis() as u64;
    log.log(&format!(
        "client build: version {} .text sha256 {} (detected in {detect_ms} ms)",
        v.file_version.as_deref().unwrap_or("unknown"),
        v.text_hash,
    ));
    if version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref())
        == version::ClientKind::Phoenix
    {
        warn_unsupported(log, v.file_version.as_deref());
    }
    let off = |v: version::ClientVersion, reason: &str| {
        Some(Report {
            version: v,
            detect_ms,
            ui: false,
            reason: Some(reason.to_string()),
        })
    };

    // The compiled-in public tables, with a hot-fix folder on top when there is one (2.2.10).
    let dir = signatures::default_dir(phoecord_core::portable::local_app_data());
    let (set, errors) = signatures::SignatureSet::load_with_builtin(dir.as_deref());
    for (file, e) in errors {
        log.log(&format!("signature file {file} skipped: {e}"));
    }
    if let Some(dir) = dir.as_deref() {
        for line in signatures::SignatureSet::shrinking_hot_fixes(dir) {
            log.log(&line);
        }
    }
    // A build without a table still gets what the structural locators find (2.4.22): the
    // in-process transport's targets; the UI hooks, which have no structural locator, stay off.
    let (key, sigs): (&str, &[signatures::Signature]) = match set.select(&v) {
        Some(found) => found,
        None => {
            log.log(
                "unknown client build: no signature table; structural locators only, the hooks that need a table stay off (theme and tweaks, which need none, still run, so the proxy may report the UI layer on)",
            );
            ("none (structural locators only)", &[])
        }
    };

    // SAFETY: a null module name returns the handle of the host exe, which is mapped for the
    // life of the process; `.text` is readable memory of `text_len` bytes at `base + text_rva`
    // (the section's virtual size from the exe's own headers).
    let text = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            log.log("cannot get host module handle");
            return off(v, "cannot get host module handle");
        }
        std::slice::from_raw_parts(base.add(v.text_rva as usize), v.text_len as usize)
    };
    // Code another DLL patched in memory (the reference mod jumps out of the start of the functions it takes
    // over) cannot be matched by its own bytes: they are looked for in the file's `.text`, whose
    // offsets are the same RVAs, and hooked in the running code, on top of that patch.
    let pristine = patched_image.and_then(|image| match version::file_text(image, &exe) {
        Ok(t) => {
            log.log("functions are located in the exe file's .text; hooks go on the running code");
            Some(t)
        }
        Err(e) => {
            log.log(&format!(
                "cannot read .text of {}: {e}; locating in the patched memory, functions another                  DLL changed will not be found",
                exe.display()
            ));
            None
        }
    });
    locate_structural(log, &v, pristine.as_deref());
    // The early access_gate hook's second chance (#1135): straight after the structural scan,
    // before anything else this worker installs, so a client stuck on the access screen leaves
    // it as early as the worker can make it.
    #[cfg(target_arch = "x86_64")]
    late_access_gate(log, &v);
    #[cfg(target_arch = "x86_64")]
    if version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref())
        == version::ClientKind::Phoenix
        && !crate::hooks::skip::skipped("patches")
    {
        install_message_alerts(
            log,
            match structural() {
                Some(s) => s.targets.alert_hold.clone(),
                None => Err("the structural locators did not run".into()),
            },
        );
    }
    // NoSystemBadge goes in first, before the signatures and the UI hooks (over a second on
    // 2.0.x, longer when the locators run): the client draws its unread badge as soon as it knows
    // the count and draws it again only when the count changes, so a later detour left the badge
    // of the start on (7medic, 2026-12-16).
    let no_badge = version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref())
        == version::ClientKind::Phoenix
        && !crate::hooks::skip::skipped("patches")
        && install_no_system_badge(log);
    // Before the theme, which gives the animated background its first job.
    let frame_clear = version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref())
        == version::ClientKind::Phoenix
        && !crate::hooks::skip::skipped("patches")
        && install_frame_clear(log);
    // The theme's palette goes in as soon as the structural result names `ManaTheme` (#1160): it
    // needs nothing the signature table, the view wraps or the settings page find, and installed
    // after them (seconds later on 2.0.x) the client's own colours showed first. Its colour remap
    // and background picture follow at the old place ([`install_theme_late`]).
    let early_theme = (version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref())
        == version::ClientKind::Phoenix
        && !crate::hooks::skip::skipped("patches"))
    .then(|| install_theme_early(log))
    .flatten();
    let text = pristine.as_deref().unwrap_or(text);
    log.log(&format!("using signature table {key}"));
    let mut missed = 0;
    for (name, r) in signatures::resolve_all(sigs, text, v.text_rva) {
        // Hooked from `DllMain` already: its first bytes are the hook's jump now, so a rescan
        // cannot match; `report_full_ready` checks it instead.
        #[cfg(target_arch = "x86_64")]
        if (name == crate::found::CLIENT_STATE && crate::hooks::client_state::installed())
            || (name == crate::found::GATEWAY_SEND_TEXT && crate::hooks::gateway_send_text::early())
            || (name == crate::found::DM_LIST_IDS && crate::hooks::lists::early_dm())
        {
            log.log(&format!(
                "signature {name}: hooked before the client started"
            ));
            continue;
        }
        match r {
            Ok(rva) => log.log(&format!("signature {name}: rva {rva:#x}")),
            Err(e) => {
                missed += 1;
                log.log(&format!("signature {name}: {e}; its feature stays off"));
            }
        }
    }
    let kind = version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref());
    let mut menu = false;
    let mut patched = no_badge | frame_clear;
    #[cfg(target_arch = "x86_64")]
    report_full_ready(log, sigs);
    #[cfg(target_arch = "x86_64")]
    report_send_text(log, sigs);
    if kind == version::ClientKind::Phoenix {
        let found = report_network_plan(log, sigs, text, &v, image_len());
        match launched
            .as_ref()
            .filter(|l| l.mode == crate::choice::Mode::InProcess)
        {
            Some(l) => {
                let inflate = found
                    .inflate
                    .as_ref()
                    .map(|f| f.rva)
                    .map_err(ToString::to_string);
                start_in_process(l, found, &v.text_hash);
                // In-process could not start and hooked nothing: the proxy launch's read-only
                // observer still gives the plugins the gateway (P.57's role colours).
                #[cfg(target_arch = "x86_64")]
                if crate::start::nothing_hooked() {
                    // SAFETY: a null module name returns the host exe's base.
                    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
                    crate::worker::install_gateway_observer_at(log, inflate, base);
                }
                #[cfg(not(target_arch = "x86_64"))]
                let _ = inflate;
            }
            // The proxy keeps the wire; the loader still learns from the dispatches (2.4.28).
            None if crate::hooks::skip::skipped("observer") => {
                log.log("gateway observer: off (skipped)")
            }
            None => install_gateway_observer(log, &found),
        }
        use crate::hooks::skip::skipped;
        let patches = !skipped("patches");
        menu = !skipped("context_menu") && install_context_menus(log, sigs, text, &v);
        if patches {
            patched = install_behaviour_patches(log, sigs, text, &v);
            patched |= install_no_unblock_to_jump(log, sigs, text, &v);
            patched |= install_role_menus(log, sigs, text, &v);
            patched |= install_edit_last_patch(log, sigs, text, &v);
            patched |= install_emoji_command_patch(log, sigs, text, &v);
            patched |= install_list_order(log, sigs, text, &v);
            patched |= install_volume_booster(log, sigs, text, &v);
            patched |= install_volume_live(log, sigs, text, &v);
            patched |= install_avatar_zoom(log, sigs, text, &v);
            patched |= install_picture_hook(log, sigs, text, &v);
            patched |= install_attachment_size(log, sigs, text, &v);
            patched |= install_badge_play(log);
        }
        patched |= install_view_wraps(log, sigs, text, &v);
        if patches {
            patched |= install_settings_page(log, sigs, text, &v);
            patched |= install_theme_late(log, early_theme);
            patched |= install_tweaks(log);
            patched |= install_no_accidental_calls(log);
            patched |= install_voice_join(log);
            patched |= install_gif_paste(log);
            patched |= install_super_reaction(log);
            patched |= install_no_server_emojis(log);
            patched |= install_gif_picker_start(log);
            patched |= install_search_menu(log, sigs, text, &v);
            patched |= install_upload_button(log);
            patched |= install_stream_codecs(log);
            patched |= install_web_screen_share(log);
            patched |= install_sounds(log);
            patched |= install_loading_tip(log);
            patched |= install_sidebar_widths(log);
            patched |= install_quick_switcher(log);
            patched |= install_message_box(log, sigs, text, &v);
            patched |= install_friends_page(log);
            patched |= install_ctrl_enter_send(log, sigs, text, &v);
            patched |= install_frame_scripts(log);
            patched |= install_no_mosaic(log);
            patched |= install_plain_folder_icon(log);
            patched |= install_mention_avatars(log, sigs, text, &v);
            patched |= install_member_header(log);
            patched |= install_voice_user_color(log);
            patched |= install_voice_name_view(log);
            patched |= install_avatar_viewer(log);
            patched |= install_settings_menu(log);
        }
        // The element ID recorder waits for `phoecord theme elements record on`; nothing is hooked
        // until then.
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        crate::hooks::element_ids::start(log, base, image_len() as usize, v.file_version.clone());
        crate::hooks::element_rules::start(log, base, image_len() as usize);
        crate::hooks::plugin_parts::start(log);
        crate::hooks::icon_pack::start(log, base);
        #[cfg(target_arch = "x86_64")]
        {
            crate::hooks::server_row::report(log);
            crate::hooks::folder_column::report(log);
        }
    } else {
        log.log("Electron client: the in-process network hooks do not apply");
    }
    if menu || patched {
        return Some(Report {
            version: v,
            detect_ms,
            ui: true,
            reason: None,
        });
    }
    let reason = if missed > 0 {
        format!("{missed} signature(s) did not match")
    } else {
        "signatures resolved, no UI hook installed".to_string()
    };
    off(v, &reason)
}

/// `[phoenix] full_ready` for the early `client_state` hook, read first thing (the hook may run
/// about 0.35 s after start). A missing or unreadable config leaves the default, on.
#[cfg(target_arch = "x86_64")]
fn configure_full_ready(log: &Logger) {
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return;
    }
    match Config::load(&paths.config) {
        Ok(cfg) => crate::hooks::client_state::configure(cfg.phoenix.full_ready),
        Err(e) => log.log(&format!(
            "full_ready: {} not readable ({e:#}); on by default",
            paths.config.display()
        )),
    }
}

/// `[phoenix] access_gate` for the early `access_gate` hook (task 2.4.26), read first thing. A
/// missing or unreadable config leaves the default, on. The hook installs (or not) from
/// `DllMain` regardless of this setting; this only flips whether an installed hook answers
/// "no gate" or passes through (`hooks::access_gate`'s module doc).
#[cfg(target_arch = "x86_64")]
fn configure_access_gate(log: &Logger) {
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return;
    }
    match Config::load(&paths.config) {
        Ok(cfg) => crate::hooks::access_gate::configure(cfg.phoenix.access_gate),
        Err(e) => log.log(&format!(
            "access_gate: {} not readable ({e:#}); on by default",
            paths.config.display()
        )),
    }
}

/// Phoenix's own restart (Ctrl+R) through `phoecord launch` (`hooks::restart`), so the new process
/// gets the loader again. Only in a client a `phoecord launch` started and said where it is. In
/// portable mode the same detour gives the PC's programs their own folders back
/// (`hooks::portable_env`).
#[cfg(target_arch = "x86_64")]
fn configure_restart(log: &Logger) {
    let launcher = std::env::var_os(crate::choice::ENV_LAUNCHER)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file());
    let proxy =
        crate::choice::Launched::from_env().is_some_and(|l| l.mode == crate::choice::Mode::Proxy);
    let outside = crate::hooks::portable_env::from_env(proxy);
    if launcher.is_none() {
        log.log("restart: off (not started by phoecord launch)");
        if outside.is_none() {
            return;
        }
    }
    let pc = outside.as_ref().map(|o| o.describe());
    let installed = match crate::hook::global().lock() {
        Ok(mut set) => {
            let before = set.len();
            crate::hooks::restart::prepare(
                &mut set,
                launcher.clone(),
                proxy,
                outside,
                crate::log::default_log_path(),
            )
            .and_then(|()| set.install_since(before).map_err(|e| e.to_string()))
        }
        Err(_) => Err("hook set poisoned".into()),
    };
    match installed {
        Ok(()) => {
            if let Some(launcher) = launcher {
                log.log(&format!(
                    "restart: Phoenix's own restart goes through {}",
                    launcher.display()
                ));
            }
            if let Some(pc) = pc {
                log.log(&format!(
                    "portable: the browser and other programs of the PC start with its own folders ({pc})"
                ));
            }
        }
        Err(e) => {
            log.log(&format!("restart: off ({e})"));
            if pc.is_some() {
                log.log(&format!(
                    "portable: programs of the PC start with the portable folders ({e}): a link may open a second browser with a fresh profile"
                ));
            }
        }
    }
}

/// Pins made from the running Phoenix window start through `phoecord launch` (`taskbar`, #416).
/// Only in a client a `phoecord launch` started and said where it is.
#[cfg(target_arch = "x86_64")]
fn configure_taskbar(log: &Logger) {
    let Some(launcher) = std::env::var_os(crate::choice::ENV_LAUNCHER)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    else {
        return log.log("taskbar: off (not started by phoecord launch)");
    };
    #[cfg(windows)]
    crate::next_build::watch(launcher.clone(), |line| Logger::from_env().log(line));
    // The window may not exist yet: the thread waits for it and logs the result itself.
    crate::taskbar::start(launcher);
}

/// oneko's cat (P.79): its own window over the client, when `[plugins.oneko]` is on at start.
#[cfg(target_arch = "x86_64")]
fn start_oneko(log: &Logger) {
    use phoecord_transport::config::{Config, Paths};
    let on = Config::load(&Paths::resolve().config)
        .map(|c| c.is_enabled(crate::oneko_window::ID))
        .unwrap_or(false);
    if on {
        // The thread fetches the sprite sheet, waits for the window and logs the result itself.
        crate::oneko_window::start();
    } else {
        log.log("oneko: off");
    }
}

/// Whether `phoecord launch` chose the in-process transport: no proxy runs then.
fn launched_in_process() -> bool {
    crate::choice::Launched::from_env().is_some_and(|l| l.mode == crate::choice::Mode::InProcess)
}

/// SoundboardToVoice (P.72) on a proxy launch, when it is on at start: the plugin runs in the
/// proxy, the microphone is here. In an in-process launch `start::engine_from` does it.
#[cfg(target_arch = "x86_64")]
fn start_soundboard_to_voice(log: &Logger) {
    use crate::hooks::mic_block::{Plugins, watch};
    use phoecord_transport::config::{Config, Paths};
    let in_process = launched_in_process();
    let on = Config::load(&Paths::resolve().config)
        .is_ok_and(|c| c.is_enabled(phoecord_plugins::soundboard_to_voice::PLUGIN_ID));
    if on && !in_process {
        watch(&|line| log.log(line), Plugins::InProxy);
    }
}

/// Logs what the early `access_gate` hook (2.4.26) did. Unlike `report_full_ready`, there is no
/// hashed-table re-check afterwards: the hook's search is live (no `signatures/*.toml` entry to
/// compare against), so `early_install`'s own result, logged here, is the whole story.
#[cfg(target_arch = "x86_64")]
fn report_access_gate(log: &Logger) {
    let Some(status) = crate::hooks::access_gate::status() else {
        return;
    };
    log.log(&format!("access_gate: {status}"));
}

/// When the early `access_gate` hook stayed off (its live search missed, #1135), hooks the
/// reader at the rva the structural locator found instead (`hooks::access_gate::late_install`)
/// and logs which path did it. Nothing is logged when the early hook is already in: its own
/// line ([`report_access_gate`]) already said so.
#[cfg(target_arch = "x86_64")]
fn late_access_gate(log: &Logger, v: &version::ClientVersion) {
    let structural =
        match structural() {
            Some(s) => s.targets.access_gate.clone().and_then(|rva| {
                u32::try_from(rva).map_err(|_| format!("rva {rva:#x} does not fit"))
            }),
            None => Err("the structural locators did not run".into()),
        };
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    if base == 0 {
        return log.log("access_gate: late hook off (cannot get the host module)");
    }
    let version = v.file_version.as_deref().unwrap_or("");
    if let Some(line) = crate::hooks::access_gate::late_install(base, version, structural) {
        log.log(&line);
    }
}

/// Lets message alerts through on an account the client holds them back for
/// (`hooks::message_alerts`, #1096). `hold` is where the client's function is; a build where it is
/// not found keeps the client's answer.
#[cfg(target_arch = "x86_64")]
fn install_message_alerts(log: &Logger, hold: Result<usize, String>) {
    use crate::hooks::{access_gate, message_alerts};
    if !access_gate::enabled() {
        return log.log("message_alerts: left as they are ([phoenix] access_gate = false)");
    }
    let rva = match hold {
        Ok(rva) => rva,
        Err(e) => return log.log(&format!("message_alerts: off (not found: {e})")),
    };
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    if base == 0 {
        return log.log("message_alerts: off (cannot get the host module)");
    }
    let installed = match crate::hook::global().lock() {
        // SAFETY: `base + rva` is the unique match of the structural locator in this image: the
        // access module's function in the client's table of "are alerts held?" functions.
        Ok(mut set) => set.install_new(|set| unsafe { message_alerts::prepare(set, base + rva) }),
        Err(_) => return log.log("message_alerts: off (hook set poisoned)"),
    };
    log.log(&match installed {
        Ok(()) => format!("message_alerts: hook in at rva {rva:#x}, held alerts are let through"),
        Err(e) => format!("message_alerts: off (rva {rva:#x}: {e})"),
    });
}

/// [`install_message_alerts`] on a gate-only start: only this one locator runs, once per Discord
/// build and PhoeCord release (`%LOCALAPPDATA%\PhoeCord\alert-hold.json`), here on the loader's
/// own thread while the client starts.
#[cfg(target_arch = "x86_64")]
fn gate_only_message_alerts(log: &Logger) {
    if crate::hooks::skip::skipped("patches") || !crate::hooks::access_gate::enabled() {
        return log.log("message_alerts: left as they are (access_gate = false or PHOECORD_SKIP)");
    }
    let started = Instant::now();
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process;
    // `SizeOfImage` bytes from it are the mapped image, read through its own section table.
    let image = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return log.log("message_alerts: off (cannot get the host module)");
        }
        match crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000)) {
            Ok(size) => std::slice::from_raw_parts(base, size),
            Err(e) => return log.log(&format!("message_alerts: off ({e})")),
        }
    };
    let pe = match crate::pe::Pe::parse_mapped(image) {
        Ok(pe) => pe,
        Err(e) => return log.log(&format!("message_alerts: off ({e})")),
    };
    // The exe's own size and link time tell two builds of one version apart without hashing it.
    let build = format!(
        "{}+{:x}+{:x} {}",
        pe.file_version().unwrap_or_default(),
        image.len(),
        pe.timestamp,
        env!("CARGO_PKG_VERSION")
    );
    let cache = phoecord_core::portable::local_app_data().map(|dir| {
        std::path::PathBuf::from(dir)
            .join("PhoeCord")
            .join("alert-hold.json")
    });
    let found = crate::hooks::message_alerts::gate_only_rva(
        cache.as_deref(),
        &build,
        &|rva| crate::hooks::access_gate::code_in_memory(image.as_ptr() as usize, rva),
        || crate::structural::alert_hold(&pe, image.as_ptr() as usize),
    );
    if let Ok((_, cached)) = &found {
        log.log(&format!(
            "message_alerts: {} in {} ms",
            if *cached {
                "read from the cache"
            } else {
                "located"
            },
            started.elapsed().as_millis()
        ));
    }
    install_message_alerts(log, found.map(|(rva, _)| rva));
}

/// How long the worker waits to report the first emptied `IDENTIFY`.
#[cfg(target_arch = "x86_64")]
const FULL_READY_WAIT: Duration = Duration::from_secs(30);

/// Logs what the early `client_state` hook did and checks it against the hashed build's table.
#[cfg(target_arch = "x86_64")]
fn report_full_ready(log: &Logger, sigs: &[signatures::Signature]) {
    use crate::hooks::client_state as cs;
    let Some(status) = cs::status() else { return };
    log.log(&format!("full_ready: {status}"));
    match cs::confirm(sigs, structural()) {
        // `IDENTIFY` may still be ahead (the client connects the gateway after its first REST
        // calls): wait for it on a thread of our own, never the client's.
        Ok(_) => {
            std::thread::spawn(|| {
                let log = Logger::from_env();
                let started = Instant::now();
                while started.elapsed() < FULL_READY_WAIT {
                    let (n, len) = cs::emptied();
                    if n > 0 {
                        return log.log(&format!(
                            "full_ready: IDENTIFY's client_state sent its {len} guild versions as \
                             {{}}, the server last open left to READY in {} of {n}",
                            cs::initial_dropped()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                log.log(&format!(
                    "full_ready: no IDENTIFY emptied in {} s (full_ready off, or no guild versions)",
                    FULL_READY_WAIT.as_secs()
                ));
            });
        }
        Err(e) if e == "not installed" => {}
        Err(e) => log.log(&format!("full_ready: {e}")),
    }
}

/// Logs what the early `send_text` hook (2.2.4) did and checks it against the hashed build's table.
#[cfg(target_arch = "x86_64")]
fn report_send_text(log: &Logger, sigs: &[signatures::Signature]) {
    use crate::hooks::gateway_send_text as text;
    let Some(status) = text::status() else { return };
    log.log(&format!("gateway send: {status}"));
    if text::early()
        && let Err(e) = text::confirm(sigs, structural())
    {
        log.log(&format!("gateway send: {e}"));
    }
}

/// MessageLogger's patch of the message menu (2.4.11): a message it keeps after its deletion
/// shows no actions that would fail on it. On with `[plugins.message_logger] enabled = true`;
/// `push_rva` is the menu's append helper, whose cleanup leads to the record's drop glue.
#[cfg(target_arch = "x86_64")]
fn hide_deleted_actions(
    log: &Logger,
    scan: &crate::hooks::found::Scan<'_>,
    push_rva: u32,
    base: usize,
) -> Option<crate::hooks::context_menu::HideDeleted> {
    use phoecord_transport::config::{Config, Paths};
    let id = "message_logger";
    let paths = Paths::resolve();
    if !paths.config.is_file() || !Config::load(&paths.config).is_ok_and(|c| c.is_enabled(id)) {
        return None;
    }
    match scan.menu_item_drop(push_rva) {
        Ok(f) => Some(crate::hooks::context_menu::HideDeleted {
            drop: base + f.rva as usize,
            deleted: crate::hooks::deleted_messages::deleted,
        }),
        Err(e) => {
            log.log(&format!(
                "{id}: a deleted message's menu keeps its actions ({e})"
            ));
            None
        }
    }
}

/// The entries in the client's role menus, if a plugin that has one there is on, from the
/// structural `role menus` layout. A miss leaves the client's own menus. Returns whether the
/// detours are in place.
fn install_role_menus(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::role_menu;
        use phoecord_transport::config::{Config, Paths};
        let id = role_menu::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !role_menu::wanted(&cfg) || crate::hooks::skip::skipped("role_menu") {
            return false;
        }
        let off = |why: &str| {
            log.log(&format!("{id}: nothing added to the role menus ({why})"));
            false
        };
        let Some(layouts) = crate::structural::layouts() else {
            return off("no structural locators on this build");
        };
        let (found, size, icon) = match (
            &layouts.role_menus,
            &layouts.menu_item_size,
            &layouts.menu_icon,
        ) {
            (Ok(found), Ok(size), Ok(icon)) => (*found, *size, icon.clone()),
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return off(e),
        };
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let allocator = match scan.allocator() {
            Ok(found) => found,
            Err(e) => return off(&e.to_string()),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let parts = role_menu::Parts {
            copy_id: base + found.copy_id,
            open: base + found.open,
            mention: base + found.mention,
            settings: base + found.settings,
            workspace: found.workspace.map(|w| role_menu::Workspace {
                update: base + w.update,
                type_id: base + w.type_id,
            }),
            allocator: (
                base + allocator.rva as usize,
                base + allocator.target.dealloc_rva as usize,
            ),
            size,
            icons: crate::ui::context_menu::IconFields::of(&icon),
            icon: Box::new(move |name| icon.id(name).unwrap_or(icon.none)),
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: every function is the unique match of its locator in this image, and the
            // record's size and icon field were read from its own menus.
            Ok(mut set) => {
                set.install_new(|set| unsafe { role_menu::prepare(set, parts, hook_log) })
            }
            Err(_) => return off("hook set poisoned"),
        };
        match installed {
            Ok(()) => {
                role_menu::set_in_place();
                log.log(&format!("{id}: on in the role menus ({found:x?})"));
                true
            }
            Err(e) => off(&e.to_string()),
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The context menu hooks (2.3.5, 2.3.11): plugin entries in Phoenix's own menus. Its entries and
/// clicks go to the engine of an in-process launch, or to the proxy over the loader IPC. Returns
/// whether it is on.
fn install_context_menus(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::context_menu::{self, IdSource, MenuSink, MenuTarget};
        use crate::ui::context_menu as layout;
        use phoecord_core::MenuKind;
        // Without the entry record's layout (a build whose message menu inlines its push, 2.0.101441)
        // only the server menu can be on: its records and their pass are its own.
        let menus = layout::for_build(v.file_version.as_deref());
        if menus.is_none() {
            log.log(&format!(
                "context menu: no menu layout for build {}; the message, user and channel menus are off",
                v.file_version.as_deref().unwrap_or("unknown")
            ));
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let mut targets = Vec::new();
        let mut server_size = None;
        // A build whose builders inline `Vec<MenuItem>::push` (2.0.101652, task 2.4.34): the push
        // names are the client's grow, and PhoeCord's records go into the finished Vecs.
        let grows = menus.is_some()
            && structural()
                .is_some_and(|s| s.targets.layouts.menu_push_grows.as_ref().ok() == Some(&true));
        if grows {
            log.log("context menu: the menu builders inline their push; PhoeCord's entries go into the built menus");
        }
        match menus.map(|_| scan.message_menu()) {
            None => {}
            Some(Ok(f)) if grows => targets.push(MenuTarget {
                kind: MenuKind::Message,
                push: base + f.rva as usize,
                after_anchor: 0,
                anchor_id: Some(crate::ui::context_menu::MESSAGE_ANCHOR_ID),
                ids: IdSource::BuildCall(
                    base + f.target.build_call_rva as usize,
                    menus.map_or(layout::BuildContext::UP_TO_101652, |m| m.context),
                ),
                // No push helper whose cleanup leads to the record's drop glue.
                hide: None,
                grows: Some(context_menu::Grow {
                    pass: None,
                    anchor: context_menu::Anchor::Ids(&[
                        crate::ui::context_menu::MESSAGE_ANCHOR_ID,
                    ]),
                }),
            }),
            Some(Ok(f)) => targets.push(MenuTarget {
                kind: MenuKind::Message,
                push: base + f.rva as usize,
                after_anchor: f
                    .target
                    .after_anchor_rva
                    .map_or(0, |rva| base + rva as usize),
                anchor_id: Some(crate::ui::context_menu::MESSAGE_ANCHOR_ID),
                ids: IdSource::BuildCall(
                    base + f.target.build_call_rva as usize,
                    menus.map_or(layout::BuildContext::UP_TO_101652, |m| m.context),
                ),
                hide: hide_deleted_actions(log, &scan, f.rva, base),
                grows: None,
            }),
            Some(Err(e)) => log.log(&format!("context menu: message menu off ({e})")),
        }
        let found = |name: &str| {
            structural().and_then(|s| s.rva(name)).map(|r| {
                r.and_then(|rva| {
                    (rva < scan.image_len)
                        .then_some(base + rva as usize)
                        .ok_or_else(|| format!("{rva:#x} is outside the image"))
                })
            })
        };
        for (kind, at) in [
            (MenuKind::User, menus.and_then(|m| m.user)),
            (MenuKind::Channel, menus.map(|m| m.channel)),
            (MenuKind::Server, menus.map(|m| m.server)),
        ] {
            if menus.is_none() && kind != MenuKind::Server {
                continue;
            }
            // The user menu's ids come from its builder's arguments wherever the structural
            // locator finds the builder (both builds), else from a native entry's closure.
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
                // Discord 2.0.x's server menu: entries without a handler of their own, clicks
                // through the menu's id dispatcher (`phoecord-sigs` finds it only there), shown in
                // one PhoeCord submenu filled by the menu's submenu builder (2.4.33).
                (MenuKind::Server, closure) => {
                    match (found("server_menu_dispatch"), found("server_menu_submenu")) {
                        (Some(Ok(entry)), Some(Ok(submenu))) => IdSource::Dispatcher {
                            entry,
                            submenu,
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
            // Grow mode: the user and channel menus get their records at their rows pass; the
            // server menu keeps its own record pass (below).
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
                // The 2.0.x server menu with no push helper (2.0.101441 inlines `Vec::push`): its
                // PhoeCord record goes into its finished records, through the client's allocator.
                Err(e) => match (ids, crate::worker::server_records(&scan, base, &found)) {
                    (IdSource::Dispatcher { entry, submenu, .. }, Ok(records)) => {
                        log.log(&format!(
                            "context menu: server menu without a push helper ({e}); its PhoeCord record goes into its {:#x}-byte records",
                            records.size
                        ));
                        server_size = Some(records.size);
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
                    (IdSource::Dispatcher { .. }, Err(why)) => {
                        log.log(&format!("context menu: server menu off ({e}; and {why})"))
                    }
                    _ => log.log(&format!("context menu: {} menu off ({e})", kind.name())),
                },
            }
        }
        let Some(item_size) = menus.map(|m| m.item_size).or(server_size) else {
            return false;
        };
        if targets.is_empty() {
            return false;
        }
        let names: Vec<&str> = targets.iter().map(|t| t.kind.name()).collect();
        let names = names.join(", ");
        // Which user menus are a voice row's: FakeDeafen's entry is only in your own (P.98).
        match structural().map(|s| &s.targets.layouts.voice_menu) {
            Some(Ok(at)) => context_menu::know_voice_menus(*at),
            miss => log.log(&format!(
                "context menu: no Fake deafen entry in your own voice row's menu ({})",
                miss.and_then(|m| m.as_ref().err())
                    .map_or("no structural layouts", String::as_str)
            )),
        }
        if let Some(Ok(at)) = structural().map(|s| &s.targets.layouts.voice_menu_channel) {
            context_menu::know_voice_channels(*at);
        }
        let sink: std::sync::Arc<dyn MenuSink> = match crate::start::running() {
            Some(t) => {
                crate::shell::register_outside();
                std::sync::Arc::new(InProcessMenu(t))
            }
            None => match pipe::current_pipe_name() {
                Ok(name) => std::sync::Arc::new(IpcMenu(name)),
                Err(e) => {
                    log.log(&format!("context menu: off (cannot name the pipe: {e})"));
                    return false;
                }
            },
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        // Each entry's own icon (issue #497), where this build's records were decoded with the
        // size the hook uses.
        let icons = structural()
            .map(|s| &s.targets.layouts)
            .filter(|l| l.menu_item_size.as_ref().ok() == Some(&item_size))
            .map(|l| l.menu_icon.clone());
        let icons = match icons {
            Some(Ok(icon)) => {
                log.log(&format!(
                    "context menu: entry icons on ({} client icons)",
                    icon.names.len()
                ));
                Some(context_menu::MenuIcons {
                    fields: crate::ui::context_menu::IconFields::of(&icon),
                    id: Box::new(move |name| icon.id(name)),
                })
            }
            Some(Err(e)) => {
                log.log(&format!(
                    "context menu: entry icons off, PhoeCord's entries keep the copied entry's ({e})"
                ));
                None
            }
            None => None,
        };
        // Stable 2.0.101989 (#1136): a DM row's menu in the DM list has a builder of its own
        // beside the user menu's; its user and channel ids are read there, and its finished Vec
        // gets the user menu's entries. Only with a grow-mode user menu.
        // Canary 2.0.102037 inlines that builder into the user builder's caller
        // (`dm_menu_inline`), which takes the ids another way.
        let grow_user = targets
            .iter()
            .any(|t| t.kind == MenuKind::User && t.grows.is_some());
        let dm_builder = grow_user
            .then(|| match found("dm_menu_builder") {
                Some(Err(e)) => match found("dm_menu_inline") {
                    Some(Ok(entry)) => Some(Ok((entry, true))),
                    _ => Some(Err(e)),
                },
                other => other.map(|r| r.map(|entry| (entry, false))),
            })
            .flatten();
        let installed = match crate::hook::global().lock() {
            // SAFETY: every target is the unique match of its locator inside this image.
            Ok(mut set) => set.install_new(|set| {
                unsafe { context_menu::prepare(set, targets, item_size, icons, sink, hook_log) }?;
                match dm_builder {
                    // SAFETY: the DM row menu builder `phoecord-sigs` found as the one other
                    // menu builder the user builder's callers run, inside this image.
                    Some(Ok((entry, inline))) => {
                        match unsafe { context_menu::hook_dm_builder(set, entry, inline) } {
                            Ok(()) => log.log(
                                "context menu: DM row menu builder hooked; DM rows get the user \
                                 menu's entries",
                            ),
                            Err(e) => log.log(&format!("context menu: DM row menu off ({e})")),
                        }
                    }
                    Some(Err(e)) => {
                        log.log(&format!("context menu: no DM row menu builder ({e})"));
                    }
                    None => {}
                }
                if grow_user {
                    crate::worker::hook_group_menu(log, set, &found);
                }
                Ok(())
            }),
            Err(_) => {
                log.log("context menu: off (hook set poisoned)");
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "context menu: hooked ({names}); plugin entries show there"
                ));
                // Read back from the code: whether each place really carries its hook.
                log.log(&format!(
                    "context menu: hook sites as the code is now: {}",
                    context_menu::site_report()
                ));
                true
            }
            Err(e) => {
                log.log(&format!("context menu: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (sigs, text, v);
        log.log("context menu: not on this architecture");
        false
    }
}

/// The user or channel menu of a build whose builders inline `Vec<MenuItem>::push` (2.0.101652):
/// the grow its builder calls (`<menu>_menu_push`), the pass it hands its finished Vec to
/// (`<menu>_menu_rows`), and its anchor: the user menu's first of
/// [`crate::ui::context_menu::USER_GROW_ANCHORS`], the channel menu's Copy Link by its handler's
/// vtable (`channel_menu_anchor`). `found` reads a structural name as an absolute address.
#[cfg(target_arch = "x86_64")]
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

/// Builds whose remaining struct layouts the hooks were written against. 0.1.0.2498 moved the
/// menu record, the switch row, the sidebar context, the settings page byte and the `+:emoji:`
/// future; those are adapted per build (`ui::context_menu::for_build`, `switch::layout_for_build`,
/// `settings_sidebar::captures_for_build`, `settings_page::page_byte_for_build`, the emoji twin).
const ADAPTED_LAYOUTS: &[&str] = &["0.1.0.2208"];

/// The gate of the hooks whose functions read other moved fields (`phoecord-recon/tools/dispdiff.py`
/// compares the displacement operands of the two builds, here with `jmp` thunks followed to the
/// function). Of the element builders the settings surfaces use, none moved on 2498: `div`, `push_child`,
/// `into_any_element`, `text`, the style and group functions, the style layout, the click listener
/// list (`+0x2e8`, group `+0x3d0`) and the element id (`+0x390`) read the same displacements on
/// both builds. What moved is the text field (`element_input_new` `+0x5d8` to `+0x5e8`,
/// `_value` `+0x78` to `+0x98`, `_bar` several), so the settings page's text fields are on only
/// where this gate holds, as is the avatar (its size byte moved and was not read live). The
/// view wraps that read a view's struct have their own per-build layouts
/// ([`crate::hooks::view_layout`], read live on both builds).
/// The attachment size, the volume booster and CallTimer read no view's struct: they have their
/// own, per-build checks ([`build_checked`], `VolumeSite::offset`) and are on for 0.1.0.2498.
/// `Err(why)` when `v`'s struct layouts are not the ones the hooks read.
fn layouts_adapted(v: &version::ClientVersion) -> Result<(), String> {
    match v.file_version.as_deref() {
        Some(f) if ADAPTED_LAYOUTS.contains(&f) => Ok(()),
        other => Err(format!(
            "layouts of build {} not adapted yet (2.5.1)",
            other.unwrap_or("unknown")
        )),
    }
}

/// Builds whose functions the patches that read no view's struct (the attachment size's
/// arguments, the volume ceiling's instructions) were checked on: both read as the same code
/// (`phoecord-recon/tools/dispdiff.py`, 2.4.21) and the volume patch also checks each
/// instruction and the `200.0` it loads before it writes anything.
const CHECKED_BUILDS: &[&str] = &["0.1.0.2208", "0.1.0.2498"];

/// [`build_checked`] for a build with a signature table (`sigs` not empty). A build without one
/// (2.0.x) passes when the structural locators ran and found every one of `names`: the hooks this
/// gates find their places by code shape (`phoecord_sigs::table`) and check each instruction and
/// the constant it loads before they write anything, so they need no list of checked builds.
fn checked_or_structural(
    v: &version::ClientVersion,
    sigs: &[signatures::Signature],
    names: &[&str],
) -> Result<(), String> {
    if !sigs.is_empty() || build_checked(v).is_ok() {
        return build_checked(v);
    }
    let found = structural().ok_or("no signature table and no structural result for this build")?;
    for name in names {
        match found.rva(name) {
            Some(Ok(_)) => {}
            Some(Err(why)) => return Err(format!("{name}: {why}")),
            None => return Err(format!("{name}: no structural locator")),
        }
    }
    Ok(())
}

/// `Err(why)` when `v`'s build is not one of [`CHECKED_BUILDS`].
fn build_checked(v: &version::ClientVersion) -> Result<(), String> {
    match v.file_version.as_deref() {
        Some(f) if CHECKED_BUILDS.contains(&f) => Ok(()),
        other => Err(format!(
            "build {} not checked yet (2.5.1)",
            other.unwrap_or("unknown")
        )),
    }
}

/// The settings surface (page, sidebar, title, switch rows, account and toolbox entries): it
/// reads three layouts, each known per build.
/// `Err(why)` when `v`'s build lacks one of them.
fn settings_adapted(v: &version::ClientVersion) -> Result<(), String> {
    let build = v.file_version.as_deref();
    let missing: Vec<&str> = [
        (
            crate::hooks::switch::layout_for_build(build).is_some(),
            "switch row",
        ),
        (
            crate::hooks::settings_page::page_byte_for_build(build).is_some(),
            "page byte",
        ),
        (
            crate::hooks::settings_sidebar::captures_for_build(build).is_some(),
            "sidebar captures",
        ),
    ]
    .into_iter()
    .filter_map(|(known, what)| (!known).then_some(what))
    .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "settings layouts of build {} not known: {} (2.5.1)",
            build.unwrap_or("unknown"),
            missing.join(", ")
        ))
    }
}

/// The settings render and the switch row functions (2.3.3).
#[cfg(target_arch = "x86_64")]
fn find_settings_page(
    text: &[u8],
    v: &version::ClientVersion,
) -> Result<crate::locators::settings_page::SettingsPage, String> {
    settings_adapted(v)?;
    use crate::locators::{Image, Region};
    let image = Image {
        text: Region {
            rva: v.text_rva,
            bytes: text,
        },
        rdata: Region { rva: 0, bytes: &[] },
        functions: Vec::new(),
        image_base: 0,
    };
    crate::locators::settings_page::find(&image)
        .map(|f| f.value)
        .or_else(|aob| {
            // Discord 2.0.x: the masked AOBs miss; the structural locator finds the same functions
            // (equal to them on 0.1.0.2498).
            let fns = structural()
                .ok_or_else(|| aob.to_string())?
                .targets
                .settings_page
                .clone()
                .map_err(|why| format!("{aob}; structurally: {why}"))?;
            crate::locators::settings_page::SettingsPage::from_rvas(fns)
                .ok_or_else(|| format!("{aob}; structurally: an rva does not fit"))
        })
}

/// Whether the function at `address` (`rva` in the image) can be hooked: its entry in the running
/// process is what `text` has there, or a plain jump another DLL put there
/// ([`crate::hooks::patched_entry`]).
#[cfg(target_arch = "x86_64")]
fn check_entry(
    text: &[u8],
    text_rva: u32,
    address: usize,
    rva: u32,
    what: &str,
) -> Result<(), String> {
    use crate::hooks::abi::Memory;
    use crate::hooks::patched_entry::{ENTRY_LEN, Entry, classify, hex};
    let at = (rva - text_rva) as usize;
    let file = text
        .get(at..)
        .map_or(&[][..], |t| &t[..t.len().min(ENTRY_LEN)]);
    let mut memory = [0u8; ENTRY_LEN];
    if !crate::hooks::ProcessMemory.read(address, &mut memory) {
        return Err(format!("{what}: its entry is not readable"));
    }
    match classify(&memory, file) {
        Entry::Intact => Ok(()),
        Entry::Jump => {
            Logger::from_env().log(&format!(
                "{what}: another DLL jumps out of its entry ({}); hooked on top of it",
                hex(&memory)
            ));
            Ok(())
        }
        Entry::Unknown => Err(format!(
            "{what}: its entry was changed by another DLL ({}, the file has {})",
            hex(&memory),
            hex(file)
        )),
    }
}

/// PhoeCord's section in the native settings (2.3.3, 2.3.24): the entries in the sidebar
/// (`crate::hooks::settings_sidebar`) and the pages they open (`crate::hooks::settings_page`),
/// both or neither. Not yet run on Phoenix (2.5.1).
fn install_settings_page(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::{element, settings_page, settings_sidebar, settings_title, switch};
        let found = match find_settings_page(text, v) {
            Ok(f) => f,
            Err(e) => {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        };
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // The page is text and switches: without the text element there is nothing to draw.
        // Without the sidebar's functions no page of PhoeCord's can be opened, and without the
        // click its buttons would do nothing: any of them missing turns the section off.
        let (builders, string, sidebar, clicks) = match scan.element_builders().and_then(|b| {
            Ok((
                b,
                scan.element_text()?,
                scan.settings_sidebar()?,
                scan.element_clicks()?,
            ))
        }) {
            Ok(all) => all,
            Err(e) => {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let abs = |rva: u32| base + rva as usize;
        // Both hooks go on the running code; another DLL's patch at their entry is chained onto
        // when it is a plain jump, and anything else leaves the section off.
        // A list call (2.0.x) is checked as a `call [rip + slot]` by the scan and redirected,
        // not hooked at an entry.
        let list_call = sidebar.target.list == crate::hooks::found::SidebarList::Call;
        let entries = [
            Some(("user settings section render", found.render_rva)),
            (!list_call).then_some(("settings sidebar list", sidebar.rva)),
        ];
        for (what, rva) in entries.into_iter().flatten() {
            if let Err(e) = check_entry(text, v.text_rva, abs(rva), rva, what) {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        }
        let build = v.file_version.as_deref();
        let (Some(switch_layout), Some(page_byte), Some(captures)) = (
            switch::layout_for_build(build),
            settings_page::page_byte_for_build(build),
            settings_sidebar::captures_for_build(build),
        ) else {
            log.log("settings page: off (no layouts for this build)");
            return false;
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
        // Layout and colours, apart: without them the page is a plain column that still works.
        let builders = match scan
            .element_styling()
            .and_then(|styling| Ok((styling, scan.element_layout()?)))
        {
            Ok((styling, _)) => {
                // SAFETY: each address is the unique match of that function's locator in this
                // image, and the style's layout was located in it.
                unsafe {
                    builders
                        .with_styling(element::Styling::at(
                            abs(styling.rva),
                            abs(styling.target.interactivity_rva),
                            abs(styling.target.default_style_rva),
                            abs(styling.target.alloc_rva),
                        ))
                        .with_layout()
                }
            }
            Err(e) => {
                log.log(&format!("settings page: unstyled ({e})"));
                builders
            }
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let host = match crate::worker::settings_host_of_process() {
            Ok(host) => host,
            Err(e) => {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        };
        // The client's text field, for the search and the text settings; without it they are
        // shown as text and the pages say they are read-only.
        // The text field's functions are the same on both checked builds apart from the size of the
        // search bar they build (`input::bar_len_for_build`); any other build stays read-only.
        let inputs = crate::hooks::input::bar_len_for_build(v.file_version.as_deref())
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
                .with_area(crate::worker::text_area(log, &abs))
            }),
            Err(e) => {
                log.log(&format!("settings page: no text fields ({e})"));
                builders
            }
        };
        // The client's bin beside a plugin source; without its icons, a glyph.
        let builders = match crate::worker::located_icons(base) {
            Ok(icons) => builders.with_icons(icons),
            Err(e) => {
                log.log(&format!("settings page: no icons, glyphs only ({e})"));
                builders
            }
        };
        // Asking for frames lets a page's modal see Escape and notice the settings closed; the
        // notify function it sets up redraws the page after a click (0.9.3).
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
                log.log(&format!(
                    "settings page: no frame requests ({e}): a click redraws only through the client"
                ));
                None
            }
        };
        let transitions =
            std::sync::Mutex::new(crate::ui::transitions::Transitions::new(frames.is_some()));
        // The modal joins the client's dismiss stack, so Escape closes it alone.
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
        log.log(&format!(
            "settings page: dismiss stack {}",
            if dismiss.is_some() { "on" } else { "off" }
        ));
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
        // SAFETY: each address is the unique match of its signature in this image, and the
        // vtable is the one the row builder loads.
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
            Err(e) => {
                log.log(&format!("settings page: off (sidebar: {e:?})"));
                return false;
            }
        };
        // The pane's title is a nicety: without it the header says "Developer" and the section
        // still works, so a miss logs its own line and nothing else.
        let title = scan.settings_title();
        let installed = match crate::hook::global().lock() {
            // SAFETY: the render, the list's function and every other function are unique matches
            // of their locators in this image.
            Ok(mut set) => unsafe {
                let before = set.len();
                use crate::hooks::diag::{self, Mode};
                for (name, mode) in [("sidebar", diag::sidebar()), ("render", diag::render())] {
                    if mode != Mode::On {
                        log.log(&format!("settings page: diagnostic, {name} hook {mode:?}"));
                    }
                }
                let render = if diag::render() == Mode::Off {
                    Ok(())
                } else {
                    settings_page::prepare(
                        &mut set,
                        abs(found.render_rva),
                        page_byte,
                        page,
                        hook_log.clone(),
                    )
                };
                let titled = match title {
                    Ok(t)
                        if check_entry(text, v.text_rva, abs(t.rva), t.rva, "settings header")
                            .and(check_entry(
                                text,
                                v.text_rva,
                                abs(t.target.title_rva),
                                t.target.title_rva,
                                "page title",
                            ))
                            .map_err(|e| log.log(&format!("settings title: off ({e})")))
                            .is_ok() =>
                    {
                        settings_title::prepare(
                            &mut set,
                            abs(t.rva),
                            abs(t.target.title_rva),
                            host.clone(),
                            hook_log.clone(),
                        )
                    }
                    Ok(_) => Ok(()),
                    Err(e) => {
                        log.log(&format!("settings title: off ({e})"));
                        Ok(())
                    }
                };
                let placed = render
                    .and(titled)
                    .and_then(|()| {
                        if diag::sidebar() == Mode::Off {
                            return Ok(());
                        }
                        if list_call {
                            settings_sidebar::prepare_list_call(rows, host, hook_log)
                        } else {
                            settings_sidebar::prepare(
                                &mut set,
                                abs(sidebar.rva),
                                rows,
                                host,
                                hook_log,
                            )
                        }
                    })
                    .and_then(|()| set.install_since(before))
                    // The list call is patched last, once the page it opens is hooked.
                    .and_then(|()| {
                        if list_call && diag::sidebar() != Mode::Off {
                            log.log(&format!(
                                "settings sidebar: list caught at the render's call (rva {:#x}), \
                                 the build inlines the list's function",
                                sidebar.rva
                            ));
                            settings_sidebar::redirect_list_call(abs(sidebar.rva))
                        } else {
                            Ok(())
                        }
                    });
                if placed.is_err() {
                    // Also what a prepare that failed half way added.
                    let _ = set.roll_back(before);
                }
                placed
            },
            Err(_) => {
                log.log("settings page: off (hook set poisoned)");
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log("settings page: hooked (sidebar section, not yet live-tested)");
                log.log(&format!(
                    "settings page: carrier page {} ({} or `settings_carrier` under [phoenix] overrides it)",
                    crate::hooks::settings_sidebar::carrier(),
                    crate::hooks::settings_sidebar::CARRIER_VAR
                ));
                true
            }
            Err(e) => {
                log.log(&format!("settings page: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// [`crate::worker::install_behaviour_patches`] on the running client.
fn install_behaviour_patches(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        crate::worker::install_behaviour_patches(log, &scan, base)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The 2.4.23 plugins' client patches ([`crate::hooks::tweaks`]) the user switched on, each from
/// the structural locators and each on its own. Returns whether at least one is in place.
fn install_tweaks(log: &Logger) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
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
        let Some(found) = structural().map(|s| &s.targets.tweaks) else {
            for s in wanted {
                log.log(&format!(
                    "{}: {} off (no structural locators on this build)",
                    s.plugin(),
                    s.label()
                ));
            }
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let image = base..base + image_len() as usize;
        let mut on = false;
        for s in wanted {
            let applied = s.patches(found).and_then(|patches| {
                // SAFETY: as below, `patches` are what the locators found on this build.
                if unsafe { tweaks::trace(s, image.clone(), base, &patches) } {
                    return Ok(patches);
                }
                // SAFETY: `image` is the host exe's mapped range from `base`, and `patches` are
                // what the structural locators found on this build; every site is checked before
                // any write.
                unsafe { tweaks::apply_all(image.clone(), base, &patches) }
                    .map_err(|e| e.to_string())?;
                Ok(patches)
            });
            match applied {
                Ok(patches) => {
                    on = true;
                    if s == tweaks::Switch::ComposerGift {
                        crate::hooks::chat_bar::GIFT_HIDDEN
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    let sites: Vec<String> =
                        patches.iter().map(|p| format!("{:#x}", p.site)).collect();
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
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = log;
        false
    }
}

/// NoAccidentalCalls (2.4.23), if the user switched it on, from the structural `call_buttons`
/// target. Returns whether it is in place.
fn install_no_accidental_calls(log: &Logger) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::calls;
        use phoecord_transport::config::{Config, Paths};
        let id = calls::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| calls::wanted(&cfg)) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.calls) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let target = match found {
            Ok(c) => c,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => set.install_new(|set| unsafe {
                calls::prepare(set, base + target.func, target.video)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = log;
        false
    }
}

/// The frame scripts of the built-in plugins that are on: added to every web view the client
/// creates. Returns whether the hook is in place or waits for the WebView2 runtime to load.
fn install_frame_scripts(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::frame_scripts;
        let Some((ready, refused)) = frame_scripts::configured() else {
            return false;
        };
        for why in refused {
            log.log(&format!("frame_scripts: refused ({why})"));
        }
        frame_scripts::install(&ready, &|line| log.log(line))
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// SuperReactionTweaks, if the user switched it on, from the structural `burst_toggle` target.
/// Returns whether it is in place.
fn install_super_reaction(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::super_reaction;
        use phoecord_transport::config::{Config, Paths};
        let id = super_reaction::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) {
            return false;
        }
        let toggle = match structural().map(|s| &s.targets.burst_toggle) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        use phoecord_sigs::locate::reactions::{BurstNitro, BurstPicker};
        let (picker_id, new_at) = match toggle.picker {
            BurstPicker::Id(at) => (Some(at), None),
            BurstPicker::New(new) => (None, Some(new)),
        };
        let at = super_reaction::Offsets {
            on: toggle.on,
            id: picker_id,
            shown: toggle.shown,
            shown_too: toggle.shown_too,
            nitro: match toggle.nitro {
                BurstNitro::Next => super_reaction::Nitro::Next,
                BurstNitro::Tag { offset, value } => super_reaction::Nitro::Tag { offset, value },
            },
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image, and the
            // offsets come from the same function.
            Ok(mut set) => set.install_new(|set| unsafe {
                super_reaction::prepare(set, base + toggle.model, new_at.map(|n| base + n), at)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: the reaction picker opens with Super Reaction on"
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NoServerEmojis, if the user switched it on, from the structural `autocomplete` target.
/// Returns whether it is in place.
fn install_no_server_emojis(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::no_server_emojis::{self as hook, Shown};
        use phoecord_transport::config::{Config, Paths, same_setting};
        let id = hook::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) {
            return false;
        }
        let shown = Shown::parse(cfg.plugins.get(id).and_then(|table| {
            table
                .iter()
                .find(|(key, _)| same_setting(key, hook::SHOWN))
                .and_then(|(_, value)| value.as_str())
        }));
        match shown {
            Shown::OnlyUnicode | Shown::CurrentServer => {}
            Shown::All => {
                log.log(&format!("{id}: off (shownEmojis = all keeps every emoji)"));
                return false;
            }
        }
        let found = match structural().map(|s| &s.targets.autocomplete) {
            Some(Ok(v)) => v.clone(),
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        let at = hook::Offsets {
            ptr: found.ptr,
            end: found.end,
            item_size: found.item_size,
            kind: found.kind,
            emoji: found.emoji,
            id: found.id,
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image, the `:` collect
            // step under the autocomplete builder, and the offsets come from its own loop and the
            // emoji id helper its converter calls.
            Ok(mut set) => set
                .install_new(|set| unsafe { hook::prepare(set, base + found.collect, at, shown) }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                let kept = match shown {
                    Shown::CurrentServer => " but the current server's",
                    _ => "",
                };
                log.log(&format!(
                    "{id}: server emoji{kept} are left out of the emoji autocomplete"
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// GifPaste, if the user switched it on, from the structural `gif_send` target. Returns whether it
/// is in place.
fn install_gif_paste(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::gif_paste;
        use phoecord_transport::config::{Config, Paths};
        let id = gif_paste::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) {
            return false;
        }
        let send = match structural().map(|s| &s.targets.gif_send) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => set.install_new(|set| unsafe { gif_paste::prepare(set, base + send) }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: the picker's GIFs go to the message box"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// BetterGifPicker, if the user switched it on, from the structural `gif picker start` layout: the
/// detour over the picker's constructor that sets its mode byte to favourites. A miss, or a site
/// the detour cannot take, turns off this plugin alone. Returns whether it is in place.
fn install_gif_picker_start(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::gif_picker_start;
        use phoecord_transport::config::{Config, Paths};
        let id = gif_picker_start::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) || crate::hooks::skip::skipped("gif_picker_start") {
            return false;
        }
        let found = match crate::structural::layouts().map(|l| &l.gif_picker_start) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image, and the mode
            // byte comes from the picker's own render.
            Ok(mut set) => set.install_new(|set| unsafe {
                gif_picker_start::prepare(set, base + found.new, found.mode, found.favorites)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: on (GifPicker::new rva {:#x}, mode byte +{:#x}, favorites {})",
                    found.new, found.mode, found.favorites
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// BetterSearch's filters in the search box's menu (P.75), if the user switched it on, from the
/// structural `search menu` layout. A miss leaves the client's own menu; the filters can still be
/// typed. Returns whether the detours are in place.
fn install_search_menu(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::search_menu;
        use phoecord_transport::config::{Config, Paths};
        let id = search_menu::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) || crate::hooks::skip::skipped("search_menu") {
            return false;
        }
        let off = |why: &str| {
            log.log(&format!("{id}: its filters are not in the menu ({why})"));
            false
        };
        let found = match crate::structural::layouts().map(|l| &l.search_menu) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => return off(e),
            None => return off("no structural locators on this build"),
        };
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let allocator = match scan.allocator() {
            Ok(found) => found,
            Err(e) => return off(&e.to_string()),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let parts = search_menu::Parts {
            rows: base + found.rows,
            draw: base + found.draw,
            choose: base + found.choose,
            free: base + found.free,
            allocator: (
                base + allocator.rva as usize,
                base + allocator.target.dealloc_rva as usize,
            ),
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: every function is the unique match of its locator in this image.
            Ok(mut set) => {
                set.install_new(|set| unsafe { search_menu::prepare(set, parts, hook_log) })
            }
            Err(_) => return off("hook set poisoned"),
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: its filters are in the search menu ({found:x?})"
                ));
                true
            }
            Err(e) => off(&e.to_string()),
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// BetterUploadButton (P.28), if the user switched it on, from the structural `attach button`
/// layout: the detour over the "+" click. A plain click opens the menu and picks "Upload a File"
/// with `Down`, `Enter` (or runs the file dialog's opener, once located); Shift+click keeps the
/// menu. Returns whether the hook is in place.
fn install_upload_button(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::upload_button;
        use phoecord_transport::config::{Config, Paths};
        let id = upload_button::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) || crate::hooks::skip::skipped("upload_button") {
            return false;
        }
        let found = match crate::structural::layouts().map(|l| &l.attach_button) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        // The file dialog's opener is not located (phoecord-recon #19): a plain click opens the
        // menu and presses its keys.
        let opener = 0;
        if !upload_button::useful(opener) {
            log.log(&format!(
                "{id}: off (\"+\" click found at rva {:#x}, menu slot +{:#x}; neither the file dialog's opener nor the menu's keys are known yet)",
                found.click, found.menu
            ));
            return false;
        }
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image; the opener is
            // 0 (unused) until it is located.
            Ok(mut set) => set.install_new(|set| unsafe {
                upload_button::prepare(set, base + found.click, opener)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: on (\"+\" click rva {:#x}, menu slot +{:#x}, {})",
                    found.click,
                    found.menu,
                    if opener == 0 { "menu keys" } else { "opener" }
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// StreamCodecSelector: the voice connection's codec list is
/// rewritten by the client's own serializer's detour (`hooks::codecs`), when the plugin is on and
/// its choices change something. Returns whether the hook is in place.
fn install_stream_codecs(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::codecs;
        use phoecord_transport::config::{Config, Paths};
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        let Some(preferences) = codecs::Preferences::from_table(
            cfg.plugins
                .get(codecs::ID)
                .filter(|_| cfg.is_enabled(codecs::ID)),
        ) else {
            return false;
        };
        if crate::hooks::skip::skipped("stream_codecs") {
            return false;
        }
        let found = match crate::structural::layouts().map(|l| &l.codec_list) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("stream codecs: off ({e})"));
                return false;
            }
            None => {
                log.log("stream codecs: off (no structural locators on this build)");
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let at = phoecord_sigs::locate::codecs::CodecList {
            serialize: base + found.serialize,
            ..found
        };
        let installed = match crate::hook::global().lock() {
            // SAFETY: the serializer is the unique match of its locator in this image, with the
            // codec layout the locator read from the client's own serializer.
            Ok(mut set) => set.install_new(|set| unsafe { codecs::prepare(set, at, preferences) }),
            Err(_) => {
                log.log("stream codecs: off (hook set poisoned)");
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "stream codecs: hooked the codec list (rva {:#x}, codec size {:#x})",
                    found.serialize, found.size
                ));
                true
            }
            Err(e) => {
                log.log(&format!("stream codecs: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NotificationVolume (P.103) and SecretRingToneEnabler (P.71), if the user switched one on, from
/// the structural `sounds` target: the detour over the sender of the client's sound commands. A
/// miss, or a site the detour cannot take, turns off these two alone. Returns whether it is in
/// place.
fn install_sounds(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::sounds;
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("sounds: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: the structural locators ran on the host exe's image, which is at `base`.
        let Some(on) = (unsafe { sounds::prepare_configured(log, &mut set, base, &config) }) else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                log.log(&on);
                true
            }
            Err(e) => {
                log.log(&format!("sounds: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// CollapsibleUI and BetterFolders, if the user switched one on, from the structural
/// `sidebar_widths` target: the detours on what Discord sizes the server and channel lists with.
/// Returns whether they are in.
fn install_sidebar_widths(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::sidebar_widths;
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("sidebar widths: cannot be changed (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: the structural locators ran on the host exe's image, which is at `base`.
        let Some(on) =
            (unsafe { sidebar_widths::prepare_configured(log, &mut set, base, &config) })
        else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                sidebar_widths::installed();
                log.log(&on);
                true
            }
            Err(e) => {
                log.log(&format!("sidebar widths: cannot be changed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// The message box's plugins that are on: SplitLargeMessages' detours on the length check and
/// FormattingBar's on the bar over selected text, from the structural `send limit` and
/// `format bar` layouts. Each is put in by itself, so a miss turns off that one alone. Returns
/// whether any is in place.
fn install_message_box(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::{format_bar, send_limit};
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("split_large_messages, formatting_bar: off (hook set poisoned)");
            return false;
        };
        let mut any = false;
        let mut put = |id: &str, prepare: &dyn Fn(&mut crate::hook::HookSet) -> Option<String>| {
            let before = set.len();
            let Some(on) = prepare(&mut set) else {
                return;
            };
            match set.install_since(before) {
                Ok(()) => {
                    log.log(&on);
                    any = true;
                }
                Err(e) => log.log(&format!("{id}: not installed ({e})")),
            }
        };
        // SAFETY (both): the structural locators ran on the host exe's image, which is at `base`,
        // and the allocator is the unique match of its locator there.
        put(send_limit::ID, &|set| unsafe {
            send_limit::prepare_configured(log, set, base, &config)
        });
        put(format_bar::ID, &|set| unsafe {
            let alloc = scan.allocator().map(|a| base + a.rva as usize);
            let alloc = alloc.map_err(|e| e.to_string());
            format_bar::prepare_configured(log, set, base, &config, alloc)
        });
        any
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// LoadingQuotes (P.78), if the user switched it on, from the structural `loading_tip` target: the
/// detour over what gives the connecting screen its tip. Returns whether it is in place.
fn install_loading_tip(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::loading_tip;
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("loading_quotes: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: the structural locators ran on the host exe's image, which is at `base`.
        let Some(on) = (unsafe { loading_tip::prepare_configured(log, &mut set, base, &config) })
        else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                log.log(&on);
                true
            }
            Err(e) => {
                log.log(&format!("loading_quotes: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// WebScreenShare (P.104), if the user switched it on, from the structural `stream_policy` layout:
/// the detours on a stream's quality and sound. Returns whether they are in place.
fn install_web_screen_share(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::web_screen_share;
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("web_screen_share: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: the structural locators ran on the host exe's image, which is at `base`.
        let Some(on) =
            (unsafe { web_screen_share::prepare_configured(log, &mut set, base, &config) })
        else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                log.log(&on);
                true
            }
            Err(e) => {
                log.log(&format!("web_screen_share: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// QuickSwitcherFilter (P.108), if the user switched it on, from the structural `quick_switcher`
/// target: the detour over the quick switcher's search. Returns whether it is in place.
fn install_quick_switcher(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::quick_switcher;
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("quick_switcher_filter: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: the structural locators ran on the host exe's image, which is at `base`.
        let Some(on) =
            (unsafe { quick_switcher::prepare_configured(log, &mut set, base, &config) })
        else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                log.log(&on);
                true
            }
            Err(e) => {
                log.log(&format!("quick_switcher_filter: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// BetterFriendList, if the user switched it on, from the structural `friends_page` target: the
/// detours over the Friends page's list, its rows and its tabs' texts. Returns whether they are in
/// place.
fn install_friends_page(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::friends_page;
        use phoecord_transport::config::{Config, Paths};
        let Ok(config) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("better_friend_list: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: the structural locators ran on the host exe's image, which is at `base`.
        let Some(on) = (unsafe { friends_page::prepare_configured(log, &mut set, base, &config) })
        else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                log.log(&on);
                true
            }
            Err(e) => {
                log.log(&format!("better_friend_list: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// CtrlEnterSend (P.87), ComposerSelect (P.88) and NoMaskedUrlPaste (P.37), if the user switched
/// any on, from the structural `ctrl_enter` targets: all four hooks or none, shared by all three.
/// ComposerSelect and NoMaskedUrlPaste also need the `text_selection` layout and the client's
/// allocator, to read the selection and send keys; without them they stay off and CtrlEnterSend
/// is installed alone. Returns whether the hooks are in place.
fn install_ctrl_enter_send(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::{ctrl_enter, line_select, no_masked_url_paste};
        use phoecord_transport::config::{Config, Paths};
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        let enter = cfg.is_enabled(ctrl_enter::ID);
        let select_on = cfg.is_enabled(line_select::ID);
        let unmask_on = cfg.is_enabled(no_masked_url_paste::ID);
        if !enter && !select_on && !unmask_on {
            return false;
        }
        let ids = [
            (enter, ctrl_enter::ID),
            (select_on, line_select::ID),
            (unmask_on, no_masked_url_paste::ID),
        ]
        .into_iter()
        .filter_map(|(on, id)| on.then_some(id))
        .collect::<Vec<_>>()
        .join(", ");
        let found = match structural().map(|s| &s.targets.ctrl_enter) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{ids}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!(
                    "{ids}: off (no structural locators on this build)"
                ));
                return false;
            }
        };
        if found.bar {
            // The button row's render is wrapped by the chat bar's hooks already; a second
            // detour on it is not made.
            log.log(&format!(
                "{ids}: off (this build draws the message box in the button row's render)"
            ));
            return false;
        }
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let select = if select_on || unmask_on {
            // The key sender's setup, shared by ComposerSelect and NoMaskedUrlPaste.
            let id = [
                (select_on, line_select::ID),
                (unmask_on, no_masked_url_paste::ID),
            ]
            .into_iter()
            .filter_map(|(on, id)| on.then_some(id))
            .collect::<Vec<_>>()
            .join(", ");
            let scan = crate::hooks::found::Scan {
                sigs,
                text,
                text_rva: v.text_rva,
                image_len: image_len(),
                structural: structural(),
                build: v.file_version.as_deref().unwrap_or(""),
            };
            let layout = match structural().map(|s| &s.targets.text_selection) {
                Some(Ok(l)) => Ok(*l),
                Some(Err(e)) => Err(e.clone()),
                None => Err("no structural locators on this build".to_owned()),
            };
            let image = crate::hooks::input_handler::image_range();
            // QuickReply declares Ctrl+Up/Down: while it is on they stay its keys.
            let quick_reply = cfg.is_enabled("quick_reply");
            if quick_reply && select_on {
                log.log(&format!(
                    "{}: Ctrl+Up/Down are left to QuickReply (on); only Ctrl+Shift+Up/Down are taken",
                    line_select::ID
                ));
            }
            // The key-down's layout, checked against the client's own destructor: the keys
            // sent are copies of it, so anything unsure leaves ComposerSelect and
            // NoMaskedUrlPaste off.
            let none = line_select::key_char_none(
                &crate::hooks::detour::ProcessMemory,
                base + found.drop_event,
                found.key_down.key,
                found.key_down.key_char,
            );
            match (layout, scan.allocator(), image, none) {
                (Ok(layout), Ok(allocator), Some(image), Ok(key_char_none)) => {
                    log.log(&format!(
                        "{id}: key-down checked (key +{:#x}, key_char +{:#x}, None {key_char_none:#x})",
                        found.key_down.key, found.key_down.key_char
                    ));
                    Some(line_select::Setup {
                        select: select_on,
                        unmask: unmask_on,
                        layout,
                        whole: cfg
                            .plugins
                            .get(line_select::ID)
                            .and_then(|t| t.get(line_select::WHOLE_TEXT))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        moves: !quick_reply,
                        alloc: base + allocator.rva as usize,
                        drop_event: base + found.drop_event,
                        image,
                        key_char_none,
                        log: std::sync::Arc::new(|l: &str| Logger::from_env().log(l)),
                    })
                }
                (_, _, _, Err(e)) => {
                    log.log(&format!(
                        "{id}: off (the key-down's layout does not match its destructor: {e})"
                    ));
                    None
                }
                (Err(e), _, _, _) => {
                    log.log(&format!("{id}: off (the editor's selection: {e})"));
                    None
                }
                (_, Err(e), _, _) => {
                    log.log(&format!("{id}: off (no allocator: {e})"));
                    None
                }
                (_, _, None, _) => {
                    log.log(&format!("{id}: off (no image range)"));
                    None
                }
            }
        } else {
            None
        };
        let selects = select.is_some() && select_on;
        let unmasks = select.is_some() && unmask_on;
        if !enter && select.is_none() {
            return false;
        }
        let installed = match crate::hook::global().lock() {
            // SAFETY: the targets are the unique matches of their locators in this image; the
            // allocator shim and the key-down destructor are the client's own.
            Ok(mut set) => set.install_new(|set| unsafe {
                ctrl_enter::prepare(set, base, &found, enter, select)
            }),
            Err(_) => {
                log.log(&format!("{ids}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                if enter {
                    log.log(&format!(
                        "{}: Enter starts a new line and Ctrl+Enter sends in the message box",
                        ctrl_enter::ID
                    ));
                }
                if selects {
                    log.log(&format!(
                        "{}: Ctrl+Shift+Up/Down extend the selection and Ctrl+Up/Down move the caret by paragraph in the message box",
                        line_select::ID
                    ));
                }
                if unmasks {
                    log.log(&format!(
                        "{}: a link pasted over selected text in the message box goes in plain",
                        no_masked_url_paste::ID
                    ));
                }
                true
            }
            Err(e) => {
                log.log(&format!("{ids}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// VoiceChatDoubleClick (P.74), if the user switched it on, from the structural `voice_join`
/// target: the voice channel join a sidebar click reaches. Returns whether it is in place.
fn install_voice_join(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::voice_join;
        use phoecord_transport::config::{Config, Paths};
        let id = voice_join::ID;
        let paths = Paths::resolve();
        let Ok(cfg) = Config::load(&paths.config) else {
            return false;
        };
        if !voice_join::wanted(&cfg) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.voice_join) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let found = match found {
            Ok(v) => v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        if found.joins.is_empty() || found.joins.len() > 4 || found.channel_arg >= 6 {
            log.log(&format!(
                "{id}: off ({} joins with the channel at argument {} do not fit the detours)",
                found.joins.len(),
                found.channel_arg
            ));
            return false;
        }
        let window = voice_join::window(&cfg);
        let hint = voice_join::show_hint(&cfg).then(|| {
            let tr = phoecord_i18n::Localizer::new(&crate::ui::settings::language(&cfg));
            (
                tr.t("voice-double-click-hint-title"),
                tr.t("voice-double-click-hint"),
            )
        });
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let targets: Vec<usize> = found.joins.iter().map(|rva| base + rva).collect();
        let installed = match crate::hook::global().lock() {
            // SAFETY: the targets are the joins the locator found in this image, with the
            // channel id at `channel_arg`.
            Ok(mut set) => set.install_new(|set| unsafe {
                voice_join::prepare(set, &targets, found.channel_arg, window, hint)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: hooked {} join(s), window {} ms",
                    targets.len(),
                    window.as_millis()
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// PlainFolderIcon (P.67), if the user switched it on, from the structural `folder_grid` target.
/// Returns whether it is in place.
fn install_plain_folder_icon(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::plain_folder_icon;
        use phoecord_transport::config::{Config, Paths};
        let id = plain_folder_icon::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| plain_folder_icon::wanted(&cfg)) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.folder_grid) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let g = match found {
            Ok(v) => *v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        let (Some(drop_source), Some(icon_source)) = (g.drop_source, g.icon_source) else {
            log.log(&format!(
                "{id}: off (no drop of a layer's picture or resolver of a server's icon found)"
            ));
            return false;
        };
        let layout = plain_folder_icon::Layout {
            mask_size: g.mask_size,
            layer_size: g.layout.size,
            fields: g.layout.fields,
            image: g.layout.image,
            takes_name: g.takes_name,
        };
        if let Some(why) = layout.unfit() {
            log.log(&format!("{id}: off ({why})"));
            return false;
        }
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        // `PHOECORD_PLAIN_FOLDER_PICTURE` set: the swap of the first server's layer for a picture,
        // as where no glyph builder is found (to tell which of the two a live run of a new build
        // fails in).
        let glyph_on =
            g.glyph.is_some() && std::env::var_os("PHOECORD_PLAIN_FOLDER_PICTURE").is_none();
        let glyph = g
            .glyph
            .filter(|_| std::env::var_os("PHOECORD_PLAIN_FOLDER_PICTURE").is_none());
        let fns = plain_folder_icon::Fns {
            layer: base + g.layer,
            source: base + g.source,
            drop_source: base + drop_source,
            icon_source: base + icon_source,
            glyph: glyph.map(|g| plain_folder_icon::Glyph {
                build: base + g.glyph,
                caller: base + g.caller.0..base + g.caller.1,
                out: g.out,
                props: g.props,
                cx_ref: g.cx_ref,
            }),
        };
        let installed = match crate::hook::global().lock() {
            // SAFETY: the grid, `BlobMask::layer` and `ImageSource::from` are the unique matches
            // of the structural locator in this image, checked for Win64's arguments, and the
            // layout is what it read for them (and fits the detour's buffers, above).
            Ok(mut set) => set.install_new(|set| unsafe {
                plain_folder_icon::prepare(set, base + g.grid, fns, layout)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched ({}, mask {:#x}, layer {:#x}, fields +{:#x}, name {})",
                    if glyph_on {
                        "the open folder's glyph"
                    } else {
                        "a picture"
                    },
                    g.mask_size,
                    g.layout.size,
                    g.layout.fields,
                    g.takes_name
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NoSystemBadge: takes off a taskbar badge the client drew before the detour was in, on a
/// thread of our own (COM is initialised there). Waits `BADGE_CLEAR_DELAY` first, so a call
/// of the client's that was already past the detour's site when it went in has returned. Logs
/// one line.
#[cfg(all(windows, target_arch = "x86_64"))]
fn clear_shown_badge(log: &Logger) {
    const BADGE_CLEAR_DELAY: Duration = Duration::from_secs(1);
    let spawned = std::thread::Builder::new()
        .name("phoecord-no-badge".into())
        .spawn(|| {
            // A panic must never unwind into the client's process.
            let _ = panic::catch_unwind(|| {
                std::thread::sleep(BADGE_CLEAR_DELAY);
                let log = Logger::from_env();
                let id = crate::hooks::no_system_badge::ID;
                match crate::hooks::no_system_badge::clear_shown() {
                    Ok(0) => log.log(&format!(
                        "{id}: no window cleared (none shown yet, or the shell refused)"
                    )),
                    Ok(n) => log.log(&format!(
                        "{id}: taskbar badge drawn before the detour cleared on {n} window(s)"
                    )),
                    Err(e) => log.log(&format!(
                        "{id}: taskbar badge drawn before the detour not cleared ({e}); it goes at the next unread change"
                    )),
                }
            });
        });
    if let Err(e) = spawned {
        log.log(&format!(
            "{}: taskbar badge not cleared (thread not started: {e})",
            crate::hooks::no_system_badge::ID
        ));
    }
}

/// NoSystemBadge (P.64), if the user switched it on, from the structural `taskbar_overlay` and
/// `tray_icon` targets: each part goes on where its target is found. Returns whether any is in
/// place.
fn install_no_system_badge(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::no_system_badge::{self, Tray};
        use phoecord_transport::config::{Config, Paths};
        let id = no_system_badge::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file()
            || !Config::load(&paths.config).is_ok_and(|cfg| no_system_badge::wanted(&cfg))
        {
            return false;
        }
        let Some(targets) = structural().map(|s| &s.targets) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let overlay = match &targets.taskbar_overlay {
            Ok(rva) => Some(base + rva),
            Err(e) => {
                log.log(&format!("{id}: taskbar badge left ({e})"));
                None
            }
        };
        let tray = match &targets.tray_icon {
            Ok(t) => Some(Tray {
                picker: base + t.picker,
                unread: t.unread,
                plain: t.plain,
            }),
            Err(e) => {
                log.log(&format!("{id}: tray picture left ({e})"));
                None
            }
        };
        if overlay.is_none() && tray.is_none() {
            log.log(&format!("{id}: off (neither part is found on this build)"));
            return false;
        }
        let installed = match crate::hook::global().lock() {
            // SAFETY: the overlay wrapper and the tray picker are the unique matches of the
            // structural locator in this image, the picker checked for reading its state in `dl`.
            Ok(mut set) => {
                set.install_new(|set| unsafe { no_system_badge::prepare(set, overlay, tray) })
            }
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (taskbar badge {}, tray picture {})",
                    if overlay.is_some() { "off" } else { "left" },
                    tray.map_or_else(
                        || "left".to_owned(),
                        |t| format!("state {} drawn as {}", t.unread, t.plain)
                    )
                ));
                if overlay.is_some() {
                    clear_shown_badge(log);
                }
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// Lets what lies under the frame show while the animated background does
/// ([`crate::backdrop`]). Returns whether it is in place.
fn install_frame_clear(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let Some(found) = structural().map(|s| &s.targets.frame_draw) else {
            return false;
        };
        let draw = match found {
            Ok(rva) => *rva,
            Err(e) => {
                log.log(&format!("animated background: not on this build ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the frame's drawing is the unique match of the structural locator in this
            // image.
            Ok(mut set) => set
                .install_new(|set| unsafe { crate::backdrop::clear::prepare(set, base + draw) })
                .map_err(|e| e.to_string()),
            Err(_) => Err("hook set poisoned".into()),
        };
        if let Err(e) = &installed {
            log.log(&format!("animated background: not installed ({e})"));
        }
        installed.is_ok()
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NoMosaic (2.4.15), if the user switched it on, from the structural `mosaic` target. Returns
/// whether it is in place.
fn install_no_mosaic(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::no_mosaic;
        use phoecord_transport::config::{Config, Paths};
        let id = no_mosaic::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| no_mosaic::wanted(&cfg)) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.mosaic) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let m = match found {
            Ok(v) => *v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        let layout = no_mosaic::Layout {
            items_ptr: m.items_ptr,
            items_len: m.items_len,
            stride: m.stride,
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the mosaic function and its child function are the unique matches of the
            // structural locator in this image, and the layout is what it read for them.
            Ok(mut set) => set.install_new(|set| unsafe {
                no_mosaic::prepare(set, base + m.func, base + m.child, layout)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (items +{:#x}/+{:#x}, stride {:#x})",
                    m.items_ptr, m.items_len, m.stride
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// BetterSettings' `organizeMenu` (P.76), if the user switched the plugin and the setting on, from
/// the structural `settings_menu` target. Returns whether it is in place.
fn install_settings_menu(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::settings_menu;
        use phoecord_transport::config::{Config, Paths};
        let id = "better_settings: organizeMenu";
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let Some(cfg) = Config::load(&paths.config)
            .ok()
            .filter(settings_menu::wanted)
        else {
            return false;
        };
        let Some(found) = structural().map(|s| &s.targets.settings_menu) else {
            log.log(&format!("{id} off (no structural locators on this build)"));
            return false;
        };
        let found = match found {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{id} off (locator missed: {e})"));
                return false;
            }
        };
        let lang = crate::ui::settings::language(&cfg);
        let name = phoecord_i18n::Localizer::new(&lang).t("phoenix-settings-menu-user");
        let name = crate::hooks::element::intern(&name).unwrap_or("User Settings");
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        // SAFETY: what the structural locator found in this image.
        match unsafe { settings_menu::install(base, found, name, hook_log) } {
            Ok(()) => {
                log.log(&format!("{id} on (rva {:#x})", found.finish_call));
                true
            }
            Err(e) => {
                log.log(&format!("{id} off ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// ViewIcons' copy and save in the media viewer's avatars (P.1), if the user switched the
/// plugin on, from the structural `avatar_viewer` target. Returns whether it is in place.
fn install_avatar_viewer(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::avatar_viewer;
        use phoecord_transport::config::{Config, Paths};
        let id = "view_icons viewer";
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let Ok(cfg) = Config::load(&paths.config) else {
            return false;
        };
        let unlock = avatar_viewer::wanted(&cfg);
        if !unlock && !cfg.is_enabled(crate::hooks::role_menu::ID) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.avatar_viewer) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let v = match found {
            Ok(v) => *v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        let layout = avatar_viewer::Layout {
            items: v.items,
            hide_options: v.hide_options,
            copy: v.copy,
            save: v.save,
            size: v.size,
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the builder is the unique match of the structural locator in this image,
            // and the layout is what it read for the `ViewerStart` it builds.
            Ok(mut set) => set.install_new(|set| unsafe {
                let open = v.open.map(|open| base + open);
                avatar_viewer::prepare(set, base + v.build, layout, unlock, open)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (items +{:#x}, hide options +{:#x}, copy +{:#x}, save +{:#x}, open {:x?}, size {:x?})",
                    v.items, v.hide_options, v.copy, v.save, v.open, v.size
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NoUnblockToJump (2.3.20), if the user switched it on. Returns whether it is.
fn install_no_unblock_to_jump(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::behaviour;
        use phoecord_transport::config::{Config, Paths};
        let id = behaviour::NO_UNBLOCK_ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| behaviour::jump_wanted(&cfg)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.jump_rejection() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => {
                set.install_new(|set| unsafe { behaviour::prepare_jump(set, base + rva as usize) })
            }
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// MessageLogger's edit-last patch (2.4.11), if MessageLogger is on: the Up arrow skips the
/// messages it keeps after their deletion. Returns whether it is installed.
fn install_edit_last_patch(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::deleted_messages;
        use phoecord_transport::config::{Config, Paths};
        let id = "message_logger";
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| cfg.is_enabled(id)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.last_editable_pick() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{id}: edit-last patch off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => set.install_new(|set| unsafe {
                deleted_messages::prepare_edit_last(set, base + rva as usize)
            }),
            Err(_) => {
                log.log(&format!("{id}: edit-last patch off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: edit-last patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: edit-last patch not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// MessageLogger's `+:emoji:` patch (2.4.11), if MessageLogger is on: the command reacts to the
/// newest live message instead of one kept after its deletion. Returns whether it is installed.
fn install_emoji_command_patch(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::deleted_messages;
        use phoecord_transport::config::{Config, Paths};
        let id = "message_logger";
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| cfg.is_enabled(id)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let found = match scan.emoji_command() {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{id}: +:emoji: patch off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: both targets are the unique matches of their locators in this image.
            Ok(mut set) => set.install_new(|set| unsafe {
                deleted_messages::prepare_emoji_command(
                    set,
                    base + found.target.command_step_rva as usize,
                    found.target.twin_step_rva.map(|rva| base + rva as usize),
                    base + found.rva as usize,
                )
            }),
            Err(_) => {
                log.log(&format!("{id}: +:emoji: patch off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: +:emoji: patched (step rva {:#x}, twin {}, reaction rva {:#x})",
                    found.target.command_step_rva,
                    found
                        .target
                        .twin_step_rva
                        .map_or_else(|| "none".to_owned(), |rva| format!("rva {rva:#x}")),
                    found.rva
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: +:emoji: patch not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// Whether the user switched RoleColorEverywhere on with `voiceUsers` (P.97), and this launch does
/// not leave it out (`PHOECORD_SKIP=voice_colours`).
#[cfg(all(windows, target_arch = "x86_64"))]
fn voice_users_on() -> bool {
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    !crate::hooks::skip::skipped("voice_colours")
        && paths.config.is_file()
        && Config::load(&paths.config).is_ok_and(|cfg| {
            cfg.is_enabled("role_color_everywhere")
                && crate::worker::plugin_flag(&cfg, "role_color_everywhere", "voiceUsers", true)
        })
}

/// RoleColorEverywhere's voice users (P.97), if the user switched the plugin on with `voiceUsers`,
/// from the structural `voice_user_row` target. Returns whether it is in place.
fn install_voice_user_color(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::voice_user_color;
        let id = voice_user_color::ID;
        if !voice_users_on() {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.voice_user_row) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let v = match found {
            Ok(v) => *v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: the row builder and its theme lookup are the matches of the structural
            // locator in this image, with the arguments and the palette offset it read.
            Ok(mut set) => unsafe {
                voice_user_color::prepare(
                    &mut set,
                    base + v.builder,
                    base + v.theme,
                    v.args,
                    v.name_at,
                    hook_log,
                )
            }
            .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (voice user row builder {:#x}, {} arguments, name colour at palette +{:#x})",
                    v.builder, v.args, v.name_at
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// The same in Discord's new channel list, whose voice names have a render of their own, from the
/// structural `voice_name_view` target; the classic list's rows do not depend on it. Returns
/// whether it is in place.
fn install_voice_name_view(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::voice_name_view;
        let id = voice_name_view::ID;
        if !voice_users_on() {
            return false;
        }
        let v = match structural().map(|s| &s.targets.voice_name_view) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: the render and its theme lookup are the matches of the structural locator in
            // this image, which checked the arguments, the ids and the palette offset there.
            Ok(mut set) => unsafe {
                voice_name_view::prepare(
                    &mut set,
                    base + v.render,
                    base + v.theme,
                    v.name_at,
                    hook_log,
                )
            }
            .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (voice name view {:#x}, name colour at palette +{:#x})",
                    v.render, v.name_at
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// RoleColorEverywhere's member list headers (P.57), if the user switched the plugin on with
/// `memberList`, from the structural `member_header` target. Returns whether it is in place.
fn install_member_header(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::member_header;
        use phoecord_transport::config::{Config, Paths};
        let id = member_header::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let on = Config::load(&paths.config).is_ok_and(|cfg| {
            cfg.is_enabled("role_color_everywhere")
                && crate::worker::plugin_flag(&cfg, "role_color_everywhere", "memberList", true)
        });
        if !on {
            return false;
        }
        if crate::hooks::skip::skipped("member_header") {
            log.log(&format!("{id}: off (PHOECORD_SKIP)"));
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.member_header) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let h = match found {
            Ok(h) => *h,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: the header builder and its theme lookup are the matches of the structural
            // locator in this image, with the arguments it counted.
            Ok(mut set) => set.install_new(|set| unsafe {
                member_header::prepare(set, base + h.builder, base + h.theme, h.args, hook_log)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (header builder {:#x}, {} arguments)",
                    h.builder, h.args
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// MentionAvatars (P.36), if the user switched it on, from the structural `mention_avatars`
/// target and the client's allocator. Returns whether it is in place.
fn install_mention_avatars(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::mention_avatars;
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("mention_avatars: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // SAFETY: `scan` and `base` are the running client's.
        let Some(m) = (unsafe { mention_avatars::prepare_configured(log, &mut set, &scan, base) })
        else {
            return false;
        };
        match set.install_since(before) {
            Ok(()) => {
                mention_avatars::installed(log, m);
                true
            }
            Err(e) => {
                log.log(&format!("mention_avatars: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The picture URL hook (2.3.8), if `config.toml` switches it on and names pictures, or switches
/// on USRBG or Decor (3.2.7), which fill it later. Each
/// builder is located and hooked on its own. Returns whether at least one is on.
fn install_picture_hook(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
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
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let allocator = match scan.allocator() {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{}: off ({e})", cdn::ID));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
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
            let prepared = match builder.locate(&scan) {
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
                        crate::hooks::picture_feed::start(banner, decoration, &|l: &str| {
                            log.log(l)
                        });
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
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// FixImagesQuality's default mode (2.3.9), if the plugin is on: the formatter of attachment
/// URLs is hooked. Returns whether it is.
fn install_attachment_size(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // On 2.0.x the formatter is the one function loading its `width=`/`&height=` template,
        // and takes its arguments as on 0.1.0.2498 (`out`, the URL, the original size in `r9`).
        if let Err(e) = checked_or_structural(
            v,
            sigs,
            &[crate::hooks::found::PictureUrl::AttachmentUrl.signature()],
        ) {
            log.log(&format!("attachment size: off ({e})"));
            return false;
        }
        use crate::hooks::attachment_size;
        use crate::hooks::found::PictureUrl;
        use phoecord_transport::config::{Config, Paths};
        let id = attachment_size::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| attachment_size::wanted(&cfg)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let located = scan.allocator().and_then(|allocator| {
            let formatter = scan.picture_url(PictureUrl::AttachmentUrl)?;
            Ok((allocator, formatter))
        });
        let (allocator, formatter) = match located {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let shims = (
            base + allocator.rva as usize,
            base + allocator.target.dealloc_rva as usize,
        );
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: the allocator shims and the target are the unique matches of their
            // locators in this image.
            Ok(mut set) => set.install_new(|set| unsafe {
                attachment_size::prepare(set, base + formatter.rva as usize, shims, hook_log)
            }),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: chat images hooked"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// GlobalBadges' animated pictures, if the plugin and its `otherMods` are on: PhoeCord's own badges
/// stand still. Returns whether they play.
fn install_badge_play(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::badge_play;
        use phoecord_plugins::global_badges::PLUGIN_ID as ID;
        use phoecord_transport::config::{Config, Paths, same_setting};
        let paths = Paths::resolve();
        let others = |cfg: &Config| {
            cfg.plugins.get(ID).is_some_and(|table| {
                let mut set = table.iter();
                set.any(|(key, v)| same_setting(key, "otherMods") && v.as_bool() == Some(true))
            })
        };
        // An unreadable config is already reported by the patches before this one.
        if !paths.config.is_file()
            || !Config::load(&paths.config).is_ok_and(|cfg| cfg.is_enabled(ID) && others(&cfg))
        {
            return false;
        }
        let found = match crate::structural::layouts().map(|l| &l.media_picture) {
            Some(Ok(found)) => *found,
            Some(Err(e)) => {
                log.log(&format!("{ID}: animated badges stand still ({e})"));
                return false;
            }
            None => {
                log.log(&format!(
                    "{ID}: animated badges stand still (no structural locators on this build)"
                ));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: the layout is the unique match of its locator in this image.
            Ok(mut set) => {
                set.install_new(|set| unsafe { badge_play::prepare(set, base, found, hook_log) })
            }
            Err(_) => {
                log.log(&format!(
                    "{ID}: animated badges stand still (hook set poisoned)"
                ));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{ID}: animated badges play"));
                true
            }
            Err(e) => {
                log.log(&format!("{ID}: animated badges stand still ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// VolumeBooster (2.3.16), if the user switched it on: the clamps and sliders get the higher
/// ceiling, each group on its own. Returns whether at least one did.
fn install_volume_booster(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // Each group below misses on its own; one structural site is enough to go on.
        let any_site = crate::found::VolumeSite::ALL.map(|site| site.signature());
        let gate = checked_or_structural(v, sigs, &[]).and_then(|()| match structural() {
            Some(found) if sigs.is_empty() => any_site
                .iter()
                .any(|name| matches!(found.rva(name), Some(Ok(_))))
                .then_some(())
                .ok_or_else(|| "no volume site found structurally".to_owned()),
            _ => Ok(()),
        });
        if let Err(e) = gate {
            log.log(&format!("volume booster: off ({e})"));
            return false;
        }
        use crate::hooks::volume;
        use crate::ui::voice;
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let ceiling = match Config::load(&paths.config) {
            Ok(cfg) => voice::ceiling(&cfg),
            Err(e) => {
                log.log(&format!(
                    "{}: off ({} not readable: {e:#})",
                    voice::ID,
                    paths.config.display()
                ));
                return false;
            }
        };
        let Some(ceiling) = ceiling else {
            return false;
        };
        let image_len = image_len();
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len,
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        use crate::found::VolumeSite as Site;
        // The stream slider's three places only make sense together.
        let groups: [(&str, &[Site]); 5] = [
            ("user", &[Site::UserClamp]),
            ("stream", &[Site::StreamClamp]),
            ("engine", &[Site::EngineClamp]),
            ("menu slider", &[Site::MenuSliderMax]),
            (
                "stream slider",
                &[Site::StreamDrag, Site::StreamFill, Site::StreamKeys],
            ),
        ];
        // All are located before any is patched.
        let targets = groups.map(|(name, sites)| {
            let found = sites
                .iter()
                .map(|&s| scan.volume_load(s).map(|f| (f.rva, s.opcodes())))
                .collect::<Result<Vec<_>, _>>();
            (name, found)
        });
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let slot = match volume::Slot::near(base, ceiling) {
            Ok(slot) => slot,
            Err(e) => {
                log.log(&format!("{}: off ({e})", voice::ID));
                return false;
            }
        };
        let mut on = Vec::new();
        for (name, target) in targets {
            let lifted = match target {
                Ok(places) => {
                    let places: Vec<_> = places
                        .into_iter()
                        .map(|(rva, opcodes)| (base + rva as usize, opcodes))
                        .collect();
                    // SAFETY: the host image is mapped for the life of the process; each address
                    // is the unique match of its locator, and the client has not run it yet.
                    unsafe { volume::lift_all(base..base + image_len as usize, &places, &slot) }
                        .map_err(|e| e.to_string())
                }
                Err(e) => Err(e.to_string()),
            };
            // A stream's own volume (Go Live) has its own clamp and slider: said apart, once.
            let stream = match name {
                "stream" => Some("stream clamp"),
                "stream slider" => Some("stream slider"),
                _ => None,
            };
            match lifted {
                // The patch stays for the life of the process.
                Ok(()) => {
                    if let Some(what) = stream {
                        log.log(&format!("{}: {what} raised to {ceiling} %", voice::ID));
                    }
                    on.push(name)
                }
                Err(e) => match stream {
                    Some(what) => log.log(&format!("{}: {what} stays at 200 % ({e})", voice::ID)),
                    None => log.log(&format!("{}: {name} unchanged ({e})", voice::ID)),
                },
            }
        }
        if on.is_empty() {
            return false;
        }
        log.log(&format!(
            "{}: ceiling {ceiling} % ({})",
            voice::ID,
            on.join(", ")
        ));
        // On 2.0.x the audio engine is a DLL of its own that caps the gain at 200 % again, for
        // users and streams alike.
        crate::hooks::media_gain::watch(log, ceiling);
        true
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// VolumeBooster's menu entries follow the client's own sliders at once, if they are on. Returns
/// whether the detours are in.
fn install_volume_live(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::found::VolumeSite;
        use crate::hooks::volume_live;
        use crate::ui::voice::ID;
        use phoecord_transport::config::{Config, Paths};
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        let exact = phoecord_plugins::volume_booster::exact::SETTING;
        let off = cfg.plugins.get(ID).and_then(|t| t.get(exact)?.as_bool()) == Some(false);
        if !cfg.is_enabled(ID) || off {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let setter = |site| -> Result<usize, String> {
            let clamp = scan.volume_load(site).map_err(|e| e.to_string())?;
            // SAFETY: the clamp is the unique match of its locator in this image.
            unsafe { volume_live::setter_of(base + clamp.rva as usize) }
                .ok_or_else(|| "the function of the clamp is not as expected".to_owned())
        };
        let installed = setter(VolumeSite::UserClamp).and_then(|user| {
            let stream = setter(VolumeSite::StreamClamp)?;
            let mut set = crate::hook::global()
                .lock()
                .map_err(|_| "hook set poisoned".to_owned())?;
            // SAFETY: both are the entries `setter_of` checked.
            set.install_new(|set| unsafe { volume_live::prepare(set, user, stream) })
                .map_err(|e| e.to_string())
        });
        match &installed {
            Ok(()) => log.log(&format!("{ID}: the menu entries follow the sliders")),
            Err(e) => log.log(&format!(
                "{ID}: a dragged slider shows in the menu entries only once Discord saves it ({e})"
            )),
        }
        installed.is_ok()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// UnlockedAvatarZoom (P.56), if the user switched it on: the avatar crop slider's maximum load
/// reads PhoeCord's own value. Returns whether it did.
fn install_avatar_zoom(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::volume;
        use crate::ui::avatar_zoom::{self as zoom, ID};
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let max = match Config::load(&paths.config) {
            Ok(cfg) => zoom::max_zoom(&cfg),
            Err(e) => {
                log.log(&format!(
                    "{ID}: off ({} not readable: {e:#})",
                    paths.config.display()
                ));
                return false;
            }
        };
        let Some(max) = max else {
            return false;
        };
        if let Err(e) = checked_or_structural(v, sigs, &[crate::found::AVATAR_CROP_ZOOM]) {
            log.log(&format!("{ID}: off ({e})"));
            return false;
        }
        let image_len = image_len();
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len,
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.avatar_crop_zoom() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let image = base..base + image_len as usize;
        let at = base + rva as usize;
        // Canary since 2.0.101584: the range is one immediate, `mov r64, 1.0 | 2.0 << 32`.
        let packed = at
            .checked_add(zoom::PACKED_LEN)
            .is_some_and(|end| image.contains(&at) && end <= image.end)
            // SAFETY: `at..at + PACKED_LEN` lies inside the mapped image (checked just above).
            && zoom::packed_max(unsafe { (at as *const [u8; zoom::PACKED_LEN]).read_unaligned() });
        if packed {
            // SAFETY: as for the load below: the image is mapped, `at` is the unique match of its
            // locator, and the client has not built the slider yet.
            return match unsafe { volume::set_packed_max(image, at, max) } {
                Ok(()) => {
                    log.log(&format!("{ID}: crop zoom up to {max}x"));
                    true
                }
                Err(e) => {
                    log.log(&format!("{ID}: off ({e})"));
                    false
                }
            };
        }
        // The minimum's load, right before, must read the client's `1.0` too: two checked
        // values for a signature not yet run against the whole `.text`.
        let min_ok = at
            .checked_sub(crate::ui::voice::INSTRUCTION_LEN)
            .filter(|&m| m >= image.start)
            .and_then(|m| {
                // SAFETY: `m..m + 8` lies inside the mapped image (checked: `m` is in it and
                // `at`, eight bytes on, is a located instruction inside it).
                let code = unsafe { (m as *const [u8; 8]).read_unaligned() };
                crate::ui::voice::loaded_from(code, zoom::MIN_LOAD, m)
            })
            .filter(|&c| image.contains(&c) && c + size_of::<f32>() <= image.end)
            // SAFETY: the literal lies inside the mapped image (checked above).
            .is_some_and(|c| {
                unsafe { (c as *const f32).read_unaligned() }.to_bits()
                    == zoom::NATIVE_MIN.to_bits()
            });
        if !min_ok {
            log.log(&format!(
                "{ID}: off (the load before the maximum is not of the 1.0 minimum)"
            ));
            return false;
        }
        let slot = match volume::Slot::near(base, max) {
            Ok(slot) => slot,
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                return false;
            }
        };
        // SAFETY: the host image is mapped for the life of the process; `at` is the unique match
        // of its locator, and the client has not run it yet. The patch stays for the life of the
        // process.
        match unsafe { volume::lift_value(image, at, zoom::MAX_LOAD, zoom::NATIVE_MAX, &slot) } {
            Ok(_) => {
                log.log(&format!("{ID}: crop zoom up to {max}x"));
                true
            }
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The callbacks of the UI surfaces around Phoenix's views (2.3.10). Each surface adds its own
/// here; a view nobody hooks is not touched.
#[cfg(target_arch = "x86_64")]
fn view_surfaces() -> crate::hooks::view_wrap::ViewHooks {
    crate::hooks::view_wrap::ViewHooks::new()
}

/// CallTimer's hover card on a voice user's row (P.25): placed only when `[plugins.call_timer]`
/// is enabled at start and the row builder and the functions the card is drawn with are found.
#[cfg(target_arch = "x86_64")]
fn voice_user_card_surface(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) {
    use crate::hooks::{element, voice_user_card};
    use phoecord_transport::config::{Config, Paths};
    if crate::hooks::skip::skipped("voice_card") {
        return;
    }
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(format) = crate::ui::call_timer::wanted(&config) else {
        return;
    };
    let found = scan.element_layout().and_then(|_| {
        Ok((
            scan.element_builders()?,
            scan.element_text()?,
            scan.element_styling()?,
        ))
    });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("call timer: no hover card ({e})"));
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
    let probe = std::env::var_os(voice_user_card::PROBE_VAR).is_some_and(|v| v == "1");
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    match scan.voice_user_row() {
        Ok(row) => {
            // SAFETY: the builders are the client's own.
            let card = unsafe { voice_user_card::Card::new(builders, format, probe, out.clone()) };
            match voice_row_part(base + row.rva as usize, Box::new(card)) {
                Ok(()) if probe => log.log("call timer: hover card on, argument log on"),
                Ok(()) => log.log("call timer: hover card on"),
                Err(e) => log.log(&format!("call timer: no hover card ({e})")),
            }
        }
        Err(e) => log.log(&format!("call timer: no hover card ({e})")),
    }
    // Discord's new channel list draws its rows elsewhere: each list has its own hook.
    // SAFETY: as above.
    let card = unsafe { voice_user_card::Card::new(builders, format, false, out) };
    log.log(&match voice_row_over(base, card) {
        Ok(()) => "call timer: hover card in the new channel list on".to_owned(),
        Err(why) => format!("call timer: no hover card in the new channel list ({why})"),
    });
}

/// Places `card` on the layer over the voice rows of Discord's new channel list.
#[cfg(target_arch = "x86_64")]
fn voice_row_over(base: usize, card: crate::hooks::voice_user_card::Card) -> Result<(), String> {
    let over = match crate::structural::layouts().map(|l| &l.voice_row_over) {
        Some(Ok(over)) => *over,
        Some(Err(why)) => return Err(why.clone()),
        None => return Err("no structural layouts".to_owned()),
    };
    let mut set = crate::hook::global()
        .lock()
        .map_err(|_| "hook set poisoned".to_owned())?;
    // SAFETY: the render is the unique match of its locator in this image, which read where it
    // keeps the user there.
    unsafe { crate::hooks::voice_row_over::prepare(&mut set, base + over.render, over.user, card) }
        .and_then(|()| set.install_all())
        .map_err(|e| e.to_string())
}

/// FakeDeafen's marks on your own voice row (P.98): placed wherever the row builder and the flags
/// in its record are found, whether the plugin is on or not, as it is switched on without a
/// restart.
#[cfg(target_arch = "x86_64")]
fn voice_mark_surface(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) {
    use crate::hooks::voice_mark;
    if crate::hooks::skip::skipped("voice_mark") {
        return;
    }
    let off = |why: &str| {
        log.log(&format!(
            "fake deafen: no marks on your own voice row ({why})"
        ))
    };
    let (row, flags) = match voice_mark::locate(scan, base) {
        Ok(found) => found,
        Err(why) => return off(&why),
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    match voice_row_part(row, Box::new(voice_mark::Marks::new(flags, out))) {
        Ok(()) => log.log(&format!(
            "fake deafen: marks on your own voice row on (mute +{:#x}, deafen +{:#x})",
            flags.self_mute, flags.self_deaf
        )),
        Err(e) => return off(&e.to_string()),
    }
    // Discord's new channel list makes its rows elsewhere, out of the same record.
    let list = match crate::structural::layouts().map(|l| &l.voice_list_row) {
        Some(Ok(rva)) => base + rva,
        miss => {
            let why = miss.and_then(|m| m.as_ref().err());
            let why = why.map_or("no structural layouts", String::as_str);
            return log.log(&format!(
                "fake deafen: no marks in the new channel list ({why})"
            ));
        }
    };
    let placed = match crate::hook::global().lock() {
        // SAFETY: `list` is the unique match of that function's locator in this image.
        Ok(mut set) => unsafe { crate::hooks::voice_user_row::install_list(&mut set, list) }
            .and_then(|()| set.install_all())
            .map_err(|e| e.to_string()),
        Err(_) => Err("hook set poisoned".to_owned()),
    };
    log.log(&match placed {
        Ok(()) => "fake deafen: marks in the new channel list on".to_owned(),
        Err(why) => format!("fake deafen: no marks in the new channel list ({why})"),
    });
}

/// Adds `part` to the hook on the voice row builder at `target`, placing the hook when it is the
/// first.
#[cfg(target_arch = "x86_64")]
fn voice_row_part(
    target: usize,
    part: Box<dyn crate::hooks::voice_user_row::Part>,
) -> Result<(), crate::hook::HookError> {
    let failed = |why: &str| crate::hook::HookError::Detour(why.into());
    let mut set = crate::hook::global()
        .lock()
        .map_err(|_| failed("hook set poisoned"))?;
    // SAFETY: `target` is the unique match of the row builder's locator in this image.
    unsafe { crate::hooks::voice_user_row::install(&mut set, target) }?;
    if !crate::hooks::voice_user_row::add(part) {
        return Err(failed("no room in the voice row's hook"));
    }
    set.install_all()
}

/// The marks after a name in the member list (2.3.13): ForceOwnerCrown's crown and
/// ShowHiddenThings' timeout mark (P.3). Registered only when one of them is on at start (the
/// crown only where the client's own crown hook is not found) and the element functions (with
/// their layout, to pin) are found. After PlatformIndicators' pills, which it keeps clear of.
/// UserVoiceShow's voice badge (`showInMemberList`, the reference mod voice-indicator) goes first.
///
/// Returns whether the member list's marks can be drawn this way on this build (#1154): the
/// locator found the rows' name builder and, when a plugin needing it is on, its calls were
/// pointed at the hook. `false` puts `member_nodes` in `parts-off.json`.
#[cfg(target_arch = "x86_64")]
fn member_nodes_surface(base: usize, log: &Logger) -> bool {
    use crate::hooks::member_nodes;
    use phoecord_plugins::staff_tags;
    use phoecord_transport::config::{Config, Paths};
    // Only where the member list's rows are UI nodes (Discord 2.0.x): 0.1.0.2498's rows are GPUI
    // views, drawn on by the member-row and name-icon surfaces.
    let nodes = match crate::structural::layouts().map(|l| &l.member_nodes) {
        Some(Ok(nodes)) => nodes,
        Some(Err(e)) => {
            log.log(&format!("member nodes: not on this build ({e})"));
            return false;
        }
        None => return false,
    };
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let on = crate::ui::name::On {
        show_me_your_name: false,
        force_owner_crown: config.is_enabled("force_owner_crown"),
        show_hidden_things: config.is_enabled("show_hidden_things"),
    };
    let platforms_on = config.is_enabled("platform_indicators");
    let platform_flag =
        |key| platforms_on && crate::worker::plugin_flag(&config, "platform_indicators", key, true);
    let phones = platform_flag("colorMobileIndicator");
    let native_crown = row_flags_surface(&nodes.phones, base, phones, on.force_owner_crown, log);
    if phones {
        phones_surface(base, log);
    }
    let platforms = platform_flag("list");
    let voice_on = config.is_enabled("user_voice_show")
        && crate::worker::plugin_flag(&config, "user_voice_show", "showInMemberList", true);
    let staff = config.is_enabled(staff_tags::PLUGIN_ID);
    if !on.force_owner_crown && !on.show_hidden_things && !platforms && !voice_on && !staff {
        // Located, so a plugin switched on (after a restart) draws.
        return true;
    }
    let names = phoecord_plugins::names::shared_names();
    let hidden = phoecord_plugins::show_hidden_things::shared_hidden();
    let voice = phoecord_plugins::user_voice_show::shared_voice();
    let explain: member_nodes::Explain = {
        let (names, hidden, voice) = (names.clone(), hidden.clone(), voice.clone());
        Box::new(move |user| {
            let guild = crate::hooks::open_server::current();
            member_nodes::explain_row(
                user,
                member_nodes::RowFacts {
                    guild,
                    owner: guild.and_then(|g| names.owner(g)),
                    crown_on: on.force_owner_crown,
                    timeouts_on: on.show_hidden_things,
                    timed_out: guild.is_some_and(|g| hidden.timed_out(g, user)),
                    platforms_on: platforms,
                    platforms: if platforms {
                        crate::hooks::member_row::presence(user).len()
                    } else {
                        0
                    },
                    voice_on,
                    in_voice: voice_on && voice.channel_of(user).is_some(),
                    staff: guild
                        .filter(|_| staff)
                        .map(|guild| staff_tags::rank(&names, guild, user)),
                },
            )
        })
    };
    let decorate: member_nodes::Decorate = Box::new(move |user| {
        let models = crate::ui::name::Models {
            names: &names,
            hidden: &hidden,
        };
        let guild = crate::hooks::open_server::current();
        let mut marks = crate::ui::name::style(
            models,
            on,
            phoecord_plugins::names::Place::MemberList,
            guild,
            user,
        )
        .icons;
        let indicators = if platforms {
            crate::hooks::member_row::presence(user)
        } else {
            Vec::new()
        };
        let badge = voice_on.then(|| voice.badge_of(user)).flatten();
        let crowned = marks.contains(&crate::ui::name::Icon::Crown);
        if native_crown {
            marks.retain(|mark| *mark != crate::ui::name::Icon::Crown);
        }
        // The crown already says who it is, the client's too.
        let tag = (staff && !crowned)
            .then(|| crate::ui::name::staff_tag(&names, staff_tags::Place::MemberList, guild, user))
            .flatten();
        member_nodes::pieces(badge, &marks, tag.as_ref(), &indicators)
    });
    let at = |rva: usize| base + rva;
    let fns = member_nodes::NodeFns {
        child_node: at(nodes.child_node),
        node_new: at(nodes.node_new),
        text_color: at(nodes.text_color),
        push_text: at(nodes.push_text),
        style: nodes.style.map(at),
        svg: nodes.svg.map(|svg| member_nodes::SvgFns {
            new: at(svg.new),
            push: at(svg.push),
            color: svg.color,
            size: svg.size,
        }),
    };
    let icons = fns.svg.is_some();
    let sites: Vec<usize> = nodes.sites.iter().copied().map(at).collect();
    let adds: Vec<usize> = nodes.adds.iter().copied().map(at).collect();
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: every address is from `phoecord-sigs`' member row and message header locators on
    // this image: the name builder and its `call rel32`s, the `call rel32`s adding its node, and
    // the client's node functions.
    let done = unsafe {
        member_nodes::prepare(
            at(nodes.builder),
            nodes.stack_args,
            &sites,
            &adds,
            fns,
            decorate,
            explain,
            hook_log,
        )
    };
    match done {
        Ok(n) => {
            log.log(&format!(
                "member nodes: on ({n} calls; crown: {}, timeouts: {}, platforms: {platforms}, voice: {voice_on}, staff tags: {staff}, icons: {icons})",
                on.force_owner_crown, on.show_hidden_things
            ));
            true
        }
        Err(e) => {
            log.log(&format!("member nodes: off ({e})"));
            false
        }
    }
}

/// PlatformIndicators' phone (`phones`) and ForceOwnerCrown's crown (`crown`) in the member list's
/// `rows`, as the client draws them itself ([`crate::hooks::row_phone`]). Returns whether the crown
/// is the client's.
#[cfg(all(windows, target_arch = "x86_64"))]
fn row_flags_surface(
    rows: &[phoecord_sigs::locate::rows::RowPhone],
    base: usize,
    phones: bool,
    crown: bool,
    log: &Logger,
) -> bool {
    use crate::hooks::{row_phone, skip::skipped};
    let phones = phones && !skipped("phones");
    let native = crown && !skipped("owner_crown") && rows.iter().any(|row| row.owner.is_some());
    if crown && !native {
        log.log("owner crown: a glyph (the client's own is not found)");
    }
    if !phones && !native {
        return false;
    }
    let flags = row_phone::Flags {
        phone: phones.then(know_phone),
        owner: native.then(|| -> row_phone::Know {
            let names = phoecord_plugins::names::shared_names();
            Box::new(move |user| {
                crate::hooks::open_server::current()
                    .is_some_and(|guild| names.is_owner(guild, user))
            })
        }),
    };
    let done = if rows.is_empty() {
        Err("no row item decoded on this build".to_owned())
    } else {
        match crate::hook::global().lock() {
            // SAFETY: the rows are their structural locator's answer for this image, as RVAs.
            Ok(mut set) => set
                .install_new(|set| unsafe { row_phone::prepare(set, base, rows, flags) })
                .map_err(|e| e.to_string()),
            Err(_) => Err("hook set poisoned".to_owned()),
        }
    };
    let said = |what: &str| match &done {
        Ok(()) => log.log(&format!("{what} on")),
        Err(e) => log.log(&format!("{what} off ({e})")),
    };
    if phones {
        said("phones in every status: member list");
    }
    if native {
        said("owner crown: the client's own in the member list");
    }
    native && done.is_ok()
}

#[cfg(all(not(windows), target_arch = "x86_64"))]
fn row_flags_surface(
    _rows: &[phoecord_sigs::locate::rows::RowPhone],
    _base: usize,
    _phones: bool,
    _crown: bool,
    _log: &Logger,
) -> bool {
    false
}

/// Whether a user is on a phone, as PlatformIndicators has it.
#[cfg(all(windows, target_arch = "x86_64"))]
fn know_phone() -> crate::hooks::row_phone::Know {
    let presences = phoecord_plugins::platform_indicators::shared_presences();
    Box::new(move |user| crate::hooks::row_phone::on_phone(&presences.indicators(user)))
}

/// PlatformIndicators' phone in every status (`colorMobileIndicator`) in the DM list, on the
/// Friends page and the rest ([`crate::hooks::on_mobile`]); the member list's is in
/// [`row_flags_surface`]. Each part is on or off by itself.
#[cfg(all(windows, target_arch = "x86_64"))]
fn phones_surface(base: usize, log: &Logger) {
    use crate::hook::{HookError, HookSet};
    use crate::hooks::on_mobile;
    if crate::hooks::skip::skipped("phones") {
        return;
    }
    let Some(tweaks) = structural().map(|s| &s.targets.tweaks) else {
        return log.log("phones in every status: off (no structural locators)");
    };
    let Ok(mut set) = crate::hook::global().lock() else {
        return log.log("phones in every status: off (hook set poisoned)");
    };
    let said = |what: &str, done: Result<(), String>| match done {
        Ok(()) => log.log(&format!("phones in every status: {what} on")),
        Err(e) => log.log(&format!("phones in every status: {what} off ({e})")),
    };
    type Prepare<'a> = &'a dyn Fn(&mut HookSet, usize) -> Result<(), HookError>;
    let parts: [(&str, &Result<usize, String>, Prepare<'_>); 3] = [
        // SAFETY: each target is its structural locator's answer for this image.
        (
            "DM list and Friends",
            &tweaks.on_mobile,
            &|set, at| unsafe { on_mobile::prepare(set, at, know_phone()) },
        ),
        // SAFETY: as above.
        ("mark at rest", &tweaks.mark_at_rest, &|set, at| unsafe {
            on_mobile::prepare_at_rest(set, at)
        }),
        // SAFETY: as above.
        ("mark on the move", &tweaks.mark_shape, &|set, at| unsafe {
            on_mobile::prepare_shape(set, at)
        }),
    ];
    for (what, found, prepare) in parts {
        let done = found.clone().and_then(|rva| {
            set.install_new(|set| prepare(set, base + rva))
                .map_err(|e| e.to_string())
        });
        said(what, done);
    }
}

#[cfg(all(not(windows), target_arch = "x86_64"))]
fn phones_surface(_base: usize, _log: &Logger) {}

/// PinDMs' saved pins, read when the list hooks go in (2.4.25): in an in-process launch `READY`
/// goes past before the plugin sees any event, so without this the pinned DMs would move up only
/// after the first menu click. The plugin's own first read is then skipped.
#[cfg(target_arch = "x86_64")]
fn seed_pins(log: &Logger) {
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
#[cfg(target_arch = "x86_64")]
fn watch_pins() {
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
                shared_pins().refresh_dms(store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_DMS));
            }
        });
}

/// Logs once each way a store read met a click applied in the loader: kept over a read the
/// proxy had not written yet (expected after a header click), or given up after the hold.
#[cfg(target_arch = "x86_64")]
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

/// The DM list's order (2.3.19), for PinDMs when on at start. Returns whether it is installed.
fn install_list_order(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::lists::{
            early_dm, early_status, enable, prepare_dm_order, same_as_placed,
        };
        use crate::ui::lists::On;
        if let Some(status) = early_status() {
            log.log(status);
        }
        let on = crate::worker::lists_on();
        if !on.pin_dms {
            return false;
        }
        if on.pin_dms {
            seed_pins(log);
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("lists: order off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        // Each list: its early detour when this build's table has the signature it was placed
        // by, else a detour placed now.
        let mut placed_now = false;
        let mut dm = false;
        if on.pin_dms {
            if early_dm() {
                dm = same_as_placed(sigs, structural(), crate::found::DM_LIST_IDS);
                if !dm {
                    log.log("pin_dms: DM order off (placed early by another build's signature)");
                }
            } else {
                match scan.dm_list_ids() {
                    // SAFETY: the target is the unique match of its locator in this image.
                    Ok(found) => {
                        match unsafe { prepare_dm_order(&mut set, base + found.rva as usize) } {
                            Ok(()) => (dm, placed_now) = (true, true),
                            Err(e) => log.log(&format!("pin_dms: DM order off ({e})")),
                        }
                    }
                    Err(e) => log.log(&format!("pin_dms: DM order off ({e})")),
                }
            }
        }
        // The sync step: its `force` set once after a change of the categories, so the list
        // takes the new order on the next layout (P.84). Without it the order waits for the
        // client's next change of its DM data.
        let mut sync = false;
        if on.pin_dms {
            match scan.dm_list_sync() {
                // SAFETY: the target is the unique match of its structural locator, whose
                // fifth argument it checked is the `force` byte handed to the sync.
                Ok(found) => match unsafe {
                    crate::hooks::lists::prepare_dm_sync(&mut set, base + found.rva as usize)
                } {
                    Ok(()) => (sync, placed_now) = (true, true),
                    Err(e) => log.log(&format!("pin_dms: forced DM list sync off ({e})")),
                },
                Err(e) => log.log(&format!("pin_dms: forced DM list sync off ({e})")),
            }
        }
        // The header's line above a category's first DM (#1526): the rows get their new heights
        // in a forced sync, so it needs that too. Without either detour the header stays a chip.
        let mut line = false;
        if sync {
            match (
                scan.dm_list_row_height(),
                scan.dm_list_row(),
                scan.window_view_stack(),
            ) {
                (Ok(height), Ok(row), Ok(views)) => {
                    // SAFETY: each target is the unique match of its structural locator.
                    let placed = unsafe {
                        crate::hooks::lists::prepare_dm_row_height(
                            &mut set,
                            base + height.rva as usize,
                        )
                        .and_then(|()| {
                            crate::hooks::lists::prepare_dm_row(
                                &mut set,
                                base + row.rva as usize,
                                views,
                            )
                        })
                    };
                    match placed {
                        Ok(()) => line = true,
                        Err(e) => log.log(&format!("pin_dms: header line off ({e})")),
                    }
                }
                (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => {
                    log.log(&format!("pin_dms: header line off ({e})"));
                }
            }
        }
        if line {
            match scan.dm_list_scroll_to() {
                // SAFETY: the target is the unique match of its structural locator.
                Ok(found) => {
                    if let Err(e) = unsafe {
                        crate::hooks::lists::prepare_dm_scroll_to(
                            &mut set,
                            base + found.rva as usize,
                        )
                    } {
                        log.log(&format!("pin_dms: scroll past header lines off ({e})"));
                    }
                }
                Err(e) => log.log(&format!("pin_dms: scroll past header lines off ({e})")),
            }
        }
        if placed_now && let Err(e) = set.install_since(before) {
            log.log(&format!("lists: order not installed ({e})"));
            return false;
        }
        // Exactly these: an early detour whose signature is not this build's is turned off.
        enable(On { pin_dms: dm });
        if !dm {
            return false;
        }
        if sync {
            crate::hooks::lists::set_sync_hooked();
        }
        if line {
            crate::hooks::lists::set_line_hooked();
        }
        let mut names = Vec::new();
        if dm {
            names.push("DM list");
        }
        if sync {
            names.push("DM list sync");
        }
        if line {
            names.push("DM header lines");
        }
        if dm {
            watch_pins();
        }
        log.log(&format!("lists: order on ({})", names.join(", ")));
        true
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// Plugin keys in the chat (2.3.15): the channel tracker on the typing indicator and the key hook,
/// installed from the first draw of the chat input. Always registered: a key no running plugin
/// declares is never taken.
#[cfg(target_arch = "x86_64")]
fn shortcut_surface(hooks: &mut crate::hooks::view_wrap::ViewHooks, log: &Logger) {
    use crate::hooks::{shortcut, typing};
    {
        use phoecord_transport::config::{Config, Paths};
        let config = Config::load(&Paths::resolve().config).unwrap_or_default();
        if config.is_enabled("no_f1") {
            shortcut::take_f1(true);
            log.log("no_f1: F1 is taken once a channel was shown");
        }
    }
    typing::track(hooks, crate::hooks::ProcessMemory);
    // VoiceMessages in the proxy ends a take when another channel is opened.
    typing::on_shown(crate::hooks::shown_account::channel_teller());
    phoecord_plugins::fix_embeds::shown_channel_with(typing::shown_channel);
    phoecord_plugins::jump_to_top::set_shown_channel(typing::shown_channel);
    phoecord_plugins::translate::shown_channel_with(typing::shown_channel);
    let keys = shortcut::Shortcuts::new(std::sync::Arc::new(LazyMenu), typing::shown_channel);
    if !keys.start() {
        return log.log("shortcuts: off, no thread for the keys");
    }
    restart_key(log);
    shortcut::add(hooks, keys, |line: &str| Logger::from_env().log(line));
}

/// Ctrl+R restarts Phoenix through PhoeCord, the way "Restart now" in PhoeCord's settings does:
/// Phoenix 2.0.101321's own Ctrl+R (`nav::Restart`) did nothing live. Only in a client a
/// `phoecord launch` started and said where it is, else the key stays the client's.
#[cfg(target_arch = "x86_64")]
fn restart_key(log: &Logger) {
    use crate::ui::system::{Desktop, RestartError, System};
    let launched = std::env::var_os(crate::choice::ENV_LAUNCHER)
        .map(std::path::PathBuf::from)
        .is_some_and(|p| p.is_file());
    if !launched {
        return log.log("shortcuts: Ctrl+R stays the client's (not started by phoecord launch)");
    }
    crate::hooks::shortcut::on_restart(|| {
        let log = Logger::from_env();
        log.log("shortcuts: Ctrl+R, restarting Phoenix through PhoeCord");
        match Desktop.restart_client() {
            Ok(()) => {}
            Err(RestartError::NoLauncher) => log.log("shortcuts: Ctrl+R: the launcher is gone"),
            Err(RestartError::Failed(e)) => {
                log.log(&format!(
                    "shortcuts: Ctrl+R: the launcher did not start: {e}"
                ));
            }
        }
    });
    log.log("shortcuts: Ctrl+R restarts Phoenix through PhoeCord");
}

/// The built-in plugins whose member list marks need the server that is open.
#[cfg(target_arch = "x86_64")]
const OPEN_SERVER_PLUGINS: &[&str] = &[
    "account_panel_server_profile",
    "force_owner_crown",
    "show_hidden_things",
    "staff_tags",
];

/// Where the server list keeps the server that is open, when a plugin that marks the member list
/// is on at start and the structural locator found it; the reader is configured with it. `None`
/// (and the marks that need a server stay hidden) otherwise.
#[cfg(target_arch = "x86_64")]
fn open_server_target(log: &Logger) -> Option<phoecord_sigs::targets::OpenServer> {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !OPEN_SERVER_PLUGINS.iter().any(|id| config.is_enabled(id)) {
        return None;
    }
    if crate::hooks::skip::skipped("open_server") {
        log.log("open server: off (skipped); the member list's crown and timeouts are hidden");
        return None;
    }
    match structural().map(|s| &s.targets.open_server) {
        Some(Ok(target)) => {
            let out: crate::hooks::guard::LogFn =
                std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
            crate::hooks::open_server::configure(target.field, out);
            Some(*target)
        }
        Some(Err(e)) => {
            log.log(&format!(
                "open server: off ({e}); the member list's crown and timeouts are hidden"
            ));
            None
        }
        None => {
            log.log(
                "open server: off (no structural locators); the member list's crown and timeouts \
                 are hidden",
            );
            None
        }
    }
}

/// The reader of the server that is open: the server list's own detour on its entry function
/// reads it when the buttons under Home wrap it (`rail_on`), else a detour of its own is prepared
/// in `set` on the same function.
#[cfg(target_arch = "x86_64")]
fn open_server_surface(
    set: &mut crate::hook::HookSet,
    base: usize,
    target: phoecord_sigs::targets::OpenServer,
    rail_on: bool,
    log: &Logger,
) {
    if rail_on {
        crate::hooks::open_server::watched();
        log.log(&format!(
            "open server: read by the server list's entries (Rail +{:#x})",
            target.field
        ));
        return;
    }
    // SAFETY: `target.item` is the structural locator's match for the server list's entry
    // function in this image, and the server list's own detours are not prepared (`rail_on`).
    match unsafe { crate::hooks::open_server::prepare(set, base + target.item) } {
        Ok(()) => log.log(&format!(
            "open server: on (the server list's entries, Rail +{:#x})",
            target.field
        )),
        Err(e) => log.log(&format!(
            "open server: off ({e}); the member list's crown and timeouts are hidden"
        )),
    }
}

/// What [`install_theme_early`] leaves for [`install_theme_late`].
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
struct EarlyTheme {
    #[cfg(all(windows, target_arch = "x86_64"))]
    path: std::path::PathBuf,
    #[cfg(all(windows, target_arch = "x86_64"))]
    config: std::path::PathBuf,
    #[cfg(all(windows, target_arch = "x86_64"))]
    theme: crate::theme::Theme,
    /// The palette hook is in.
    palette: bool,
}

/// The theme hook (2.3.1, from the client's start since 2.4.20), first half: [`install_palette`]
/// themes the client with `theme.toml` next to `config.toml` (the file the themes picker writes,
/// 2.3.22). Run straight after the structural locators (#1160), before the signature table, the
/// view wraps and the settings page: the palette hook needs only the structural `ManaTheme` (or,
/// on 0.1.0.2208, the palette accessor's own locator), so a theme picked before the start is in
/// before the client's first frame instead of after the view wraps (about 4 s later on 2.0.x
/// without a table). The detour goes on even when there is no `theme.toml` at start
/// ([`crate::theme::Theme::at_start`]): with nothing to paint a call costs one lock and one
/// check, and the very first pick then applies live too. A locator miss or a refused target
/// turns off only this hook. `None` when the theme is off altogether (logged).
fn install_theme_early(log: &Logger) -> Option<EarlyTheme> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::theme::ID;
        use phoecord_transport::config::Paths;
        let started = Instant::now();
        let paths = Paths::resolve();
        // The release has no `themes/` folder: the loader writes its own copies on a first run
        // (ruling, 2026-12-01).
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
        theme.tint = crate::worker::client_tint(&paths.config, log);
        if !path.is_file() {
            log.log(&format!(
                "{ID}: no {} yet; the client keeps its own colours until a theme is picked",
                path.display()
            ));
        } else if theme.colors.is_empty() {
            log.log(&format!(
                "{ID}: {} sets no palette token yet; the client keeps its own colours",
                path.display()
            ));
        }
        let palette = match theme_image() {
            Ok((base, image)) => install_palette(log, &image, base, &theme),
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                return None;
            }
        };
        log.log(&format!(
            "{ID}: palette {} early, in {} ms (before the view wraps)",
            if palette { "on" } else { "off" },
            started.elapsed().as_millis()
        ));
        Some(EarlyTheme {
            path,
            config: paths.config,
            theme,
            palette,
        })
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        None
    }
}

/// The client's base and its [`crate::locators::Image`], for the theme's locators.
#[cfg(all(windows, target_arch = "x86_64"))]
fn theme_image() -> Result<(usize, crate::locators::Image<'static>), String> {
    // SAFETY: a null module name returns the host exe's base, mapped for `image_len()` bytes
    // for the life of the process.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let len = image_len() as usize;
    if base == 0 || len == 0 {
        return Err("cannot read the client image".into());
    }
    // SAFETY: as above; the image is only read, and stays mapped for the life of the process.
    let bytes: &'static [u8] = unsafe { std::slice::from_raw_parts(base as *const u8, len) };
    let pe = crate::pe::Pe::parse_mapped(bytes).map_err(|e| e.to_string())?;
    let image =
        crate::locators::Image::from_pe(&pe).ok_or_else(|| "no .text section".to_string())?;
    Ok((base, image))
}

/// The theme hook's second half, at its place after the view wraps: the `[remap]` hook
/// ([`install_colour_remap`]), the background picture (whose surface the view wraps add) and a
/// thread that reads `theme.toml` again every `theme::POLL_INTERVAL`, so an edit or a pick
/// applies without a restart (an emptied or removed file gives the client its own colours back).
/// `early` is what [`install_theme_early`] did; `None` keeps the theme off.
fn install_theme_late(log: &Logger, early: Option<EarlyTheme>) -> bool {
    let Some(early) = early else {
        return false;
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::theme::ID;
        let EarlyTheme {
            path,
            config,
            theme,
            palette,
        } = early;
        let remap = match theme_image() {
            Ok((base, image)) => install_colour_remap(log, &image, base, &theme),
            Err(e) => {
                log.log(&format!("{ID}: remap off ({e})"));
                false
            }
        };
        // Nothing is on the screen of it yet: the live reload follows once something is.
        let look = crate::backdrop::start(&config, theme.background.as_ref(), log);
        crate::worker::apply_background(&theme, look.covers, log);
        let background = crate::worker::BACKGROUND_ON.load(std::sync::atomic::Ordering::Relaxed);
        if palette || remap || background {
            crate::worker::watch_theme(path, config, theme);
        }
        palette || remap
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        early.palette
    }
}

/// The palette hook of [`install_theme_early`]: the theme from the client's start (2.4.20), a detour on
/// `App::set_global::<ManaTheme>` and a flush in the overlay render, found by the structural
/// locators; when they miss or their targets refuse, the palette accessor's detour of 2.3.1,
/// found by its AOB (0.1.0.2208 only).
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_palette(
    log: &Logger,
    image: &crate::locators::Image<'_>,
    base: usize,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::theme::ID;
    match structural().map(|s| &s.targets) {
        Some(t) => match &t.mana_theme {
            Ok(found) => {
                if crate::worker::install_mana_theme(log, base, found, &t.overlay_render, theme) {
                    return true;
                }
            }
            Err(e) => log.log(&format!("{ID}: structural locator missed ({e})")),
        },
        None => log.log(&format!("{ID}: no structural locators on this build")),
    }
    log.log(&format!("{ID}: falling back to the palette accessor"));
    if theme.tint.is_some() {
        log.log(&format!(
            "{}: off (the palette accessor does not recolour the client's own colours; the \
             structural theme hook does)",
            phoecord_plugins::client_theme::PLUGIN_ID
        ));
    }
    install_palette_accessor(log, image, base, theme)
}

/// The palette accessor's detour (2.3.1), the fallback of [`install_palette`].
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_palette_accessor(
    log: &Logger,
    image: &crate::locators::Image<'_>,
    base: usize,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::theme::{ID, prepare};
    let rva = match crate::locators::theme::find(image) {
        Ok(f) => f.value.accessor_rva,
        Err(e) => {
            log.log(&format!("{ID}: off ({e})"));
            return false;
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let installed = match crate::hook::global().lock() {
        // SAFETY: the target is the unique match of the accessor's locator in this image.
        Ok(mut set) => {
            set.install_new(|set| unsafe { prepare(set, base + rva as usize, theme, hook_log) })
        }
        Err(_) => {
            log.log(&format!("{ID}: off (hook set poisoned)"));
            return false;
        }
    };
    match installed {
        Ok(()) => {
            log.log(&format!("{ID}: \"{}\" on the palette accessor", theme.name));
            true
        }
        Err(e) => {
            log.log(&format!("{ID}: not installed ({e})"));
            false
        }
    }
}

/// The `[remap]` hook of [`install_theme_late`] (3.1.4): a detour on every copy of the client's colour
/// builder. Goes on with an empty table too (one atomic load per colour), so a `[remap]` added
/// later applies live. A locator miss or a refused target turns off only this hook.
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_colour_remap(
    log: &Logger,
    image: &crate::locators::Image<'_>,
    base: usize,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::colour_remap::{ID, prepare, set_remap};
    let found = match crate::locators::colour::find(image) {
        Ok(f) => f.value,
        Err(e) => {
            log.log(&format!("{ID}: off ({e})"));
            return false;
        }
    };
    set_remap(&theme.remap);
    for (rva, layout) in found.rvas.iter().zip(&found.layouts) {
        if layout.is_none() {
            log.log(&format!(
                "{ID}: copy at {rva:#x} left alone (its colour layout is not known)"
            ));
        }
    }
    let targets: Vec<(usize, crate::locators::colour::Layout)> = found
        .rvas
        .iter()
        .zip(&found.layouts)
        .filter_map(|(&rva, layout)| Some((base + rva as usize, (*layout)?)))
        .collect();
    let installed = match crate::hook::global().lock() {
        // SAFETY: every target is a match of the builder's locator in this image (each starts a
        // function and calls a helper in .text), with the layout told from that helper.
        Ok(mut set) => set.install_new(|set| unsafe { prepare(set, &targets) }),
        Err(_) => {
            log.log(&format!("{ID}: off (hook set poisoned)"));
            return false;
        }
    };
    match installed {
        Ok(()) => {
            log.log(&format!(
                "{ID}: on {} cop{} of the colour builder, {} entr{}",
                targets.len(),
                if targets.len() == 1 { "y" } else { "ies" },
                theme.remap.len(),
                if theme.remap.len() == 1 { "y" } else { "ies" }
            ));
            true
        }
        Err(e) => {
            log.log(&format!("{ID}: not installed ({e})"));
            false
        }
    }
}

/// The view-render wrap: one detour for each view a surface hooks, each located on its own.
/// Returns whether at least one is on.
fn install_view_wraps(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // The account panel and the window chrome carry the settings entries, whose layouts are
        // known per build; the profile, member and message-row wraps read fields of the views,
        // known per build too (`view_layout`, read live on both); the avatar's size byte is
        // 0.1.0.2208's or decoded from the build's code.
        let all = layouts_adapted(v);
        let settings = settings_adapted(v);
        let views = crate::hooks::view_layout::for_build(v.file_version.as_deref());
        if let (Err(e), Err(_), None) = (&all, &settings, &views) {
            log.log(&format!("view wrap: off ({e})"));
            return false;
        }
        // The avatar reads its size byte: 0.1.0.2208's is read, any other build's is decoded from
        // its code (`hooks::avatar::decoded`). The text fields have their own layouts
        // (`hooks::input`).
        let avatar_known = all.is_ok() || crate::hooks::avatar::decoded().is_some();
        if let (Err(e), false) = (&all, avatar_known) {
            log.log(&format!(
                "view wrap: without the avatar ({e}; its size byte was not decoded on this build)"
            ));
        }
        if let Some(layout) = views {
            crate::hooks::view_layout::set_current(layout);
        }
        use crate::found::View;
        use crate::hooks::view_wrap;
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        // Which render the message row hooks wrap: `RowView`'s on the 0.1.0.x builds read live,
        // The reference mod `MessageRow::render` where the structural locators decoded it (2.0.x).
        let row = crate::hooks::message_row::configure(
            v.file_version.as_deref(),
            crate::structural::layouts().map(|l| l.message_row.clone()),
        );
        match &row {
            crate::hooks::message_row::RowTarget::RowView => {}
            crate::hooks::message_row::RowTarget::Structural(layout) => {
                view_wrap::set_args(View::MessageRow, layout.window, layout.app);
                log.log(&format!(
                    "message rows: the reference mod MessageRow render at {:#x} (message id +{:#x}, window arg {}, app arg {})",
                    layout.render, layout.id, layout.window, layout.app
                ));
            }
            crate::hooks::message_row::RowTarget::Off(why) => {
                log.log(&format!(
                    "message rows: off (no row's message id on this build: {why}); MessageLogger writes into the text"
                ));
            }
        }
        let mut hooks = view_surfaces();
        if let Some(layout) = views {
            // A field a build does not have decoded (2.0.x: the profile's user id, the gone member
            // row view) leaves only the wraps that read it out.
            if layout.profile_known() {
                profile_surface(&mut hooks, &scan, base, log);
            } else {
                phoecord_transport::parts::mark_off(phoecord_transport::parts::PROFILE_USER);
                log.log(
                    "view wrap: profile off (the viewed user's offset is not known on this build); \
                     probing its state instead (`profile probe` lines)",
                );
                let out: crate::hooks::guard::LogFn =
                    std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
                hooks.add(
                    crate::found::View::Profile,
                    crate::hooks::profile_probe::ProfileProbe::new(
                        crate::hooks::ProcessMemory,
                        out,
                    ),
                );
            }
            // Before the overlay and the modals: the picture is the innermost layer.
            crate::worker::background_surface(&mut hooks, &scan, base, log);
            crate::worker::overlay_surface(&mut hooks, &scan, base, log);
            crate::worker::modal_surface(&mut hooks, &scan, base, log);
            crate::worker::message_row_surface(&mut hooks, &scan, base, log);
            crate::worker::message_click_surface(&mut hooks, &scan, base, log);
            if layout.member_known() {
                crate::worker::member_row_surface(&mut hooks, &scan, base, log);
                crate::worker::name_icons_surface(&mut hooks, &scan, base, log);
            } else {
                log.log("view wrap: member rows off (no member row view on this build; 2.0.x: see `member nodes`)");
            }
            crate::worker::voice_row_surface(&mut hooks, &scan, base, log);
            crate::worker::member_count_surface(&mut hooks, &scan, base, log);
            crate::worker::dm_pin_surface(&mut hooks, &scan, base, log);
            crate::worker::chat_bar_surface(&mut hooks, &scan, base, log);
            crate::worker::character_counter_surface(&mut hooks, &scan, base, log);
            crate::worker::draft_surface(&mut hooks, log);
            crate::worker::typing_surface(&mut hooks, &scan, base, log);
            crate::worker::typing_row_surface(&mut hooks, &scan, base, log);
            crate::worker::streamer_mode_surface(&mut hooks, &scan, base, log);
            crate::worker::go_live_surface(&scan, base, log);
        }
        let member_nodes_on = member_nodes_surface(base, log);
        crate::worker::dm_name_surface(&scan, base, log);
        crate::worker::image_zoom_surface(
            &mut hooks,
            v.file_version.as_deref(),
            build_checked(v),
            log,
        );
        shortcut_surface(&mut hooks, log);
        if avatar_known {
            avatar_surface(&mut hooks, &scan, base, log);
            crate::worker::radial_status_surface(&mut hooks, None, &scan, base, log);
        } else if phoecord_transport::config::Config::load(
            &phoecord_transport::config::Paths::resolve().config,
        )
        .is_ok_and(|cfg| cfg.is_enabled(phoecord_plugins::radial_status::PLUGIN_ID))
        {
            log.log("radial status: off (the avatar's size byte was not decoded on this build)");
        }
        role_button_surface(&mut hooks, &scan, base, log);
        crate::worker::role_dots_surface(&mut hooks, &scan, base, log);
        crate::worker::media_buttons_surface(&mut hooks, &scan, base, log);
        crate::worker::quest_card_surface(&mut hooks, &scan, base, log);
        crate::worker::title_bar_surface(&mut hooks, &scan, base, log);
        if settings.is_ok() {
            crate::worker::account_surface(
                &mut hooks,
                &scan,
                find_settings_page(text, v),
                base,
                log,
            );
            crate::worker::toolbox_surface(
                &mut hooks,
                &scan,
                find_settings_page(text, v),
                base,
                log,
            );
            crate::worker::gif_provider_surface(&mut hooks, &scan, base, log);
            crate::worker::spotify_player_surface(&mut hooks, &scan, base, log);
        }
        // On `PanelView`'s render with the account entries' own builders: it reads none of the
        // panel's fields, only what the render leaves in `out`, so it needs no settings page
        // (Stable 2.0.101989 started without one, and without the time on the voice panel).
        crate::worker::call_timer_surface(&mut hooks, &scan, base, log);
        crate::worker::account_profile_surface(&mut hooks, &scan, base, log);
        crate::worker::shown_account_surface(&mut hooks, log);
        // The plugins' buttons beside mute and deafen (#1159): pinned onto the panel stack, which
        // needs no settings page either.
        crate::worker::panel_buttons_surface(&mut hooks, &scan, base, log);
        // Not a view: its own inline hook.
        voice_user_card_surface(&scan, base, log);
        voice_mark_surface(&scan, base, log);
        let rail_wanted = crate::worker::rail_wanted();
        let open_server = open_server_target(log);
        if hooks.is_empty() && !rail_wanted && open_server.is_none() {
            return false;
        }
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("view wrap: off (hook set poisoned)");
            return false;
        };
        let before = set.len();
        let locate = |view| match (&row, view) {
            (crate::hooks::message_row::RowTarget::Structural(layout), View::MessageRow)
                if layout.render < image_len() as usize =>
            {
                Ok(base + layout.render)
            }
            _ => scan
                .view_render(view)
                .map(|found| base + found.rva as usize)
                .map_err(|e| e.to_string()),
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let skip = std::env::var(crate::hooks::skip::VAR).unwrap_or_default();
        if !skip.is_empty() {
            log.log(&format!("{}: leaving out {skip}", crate::hooks::skip::VAR));
        }
        hooks.skip(|view| crate::hooks::skip::names(&skip, view.signature()));
        // SAFETY: each address is the unique match of that view's render locator in this image.
        let results = unsafe { view_wrap::prepare(&mut set, hooks, locate, &hook_log) };
        let mut on = Vec::new();
        let mut off: Vec<String> = Vec::new();
        for (view, result) in results {
            match result {
                Ok(()) => on.push(view.signature()),
                Err(e) => {
                    log.log(&format!("view wrap: {} off ({e})", view.signature()));
                    off.push(view.signature().to_string());
                }
            }
        }
        // The member list is drawn on through the member row view (0.1.0.x) or the member name
        // builder's node hooks (2.0.x); the plugin list warns only when both are off, and about
        // RoleColorEverywhere's role headers when their builder is not located
        // (`phoecord_transport::parts::REQUIRES`).
        if !views.is_some_and(|l| l.member_known()) {
            off.push(View::MemberRow.signature().to_string());
        }
        if !member_nodes_on {
            off.push(phoecord_transport::parts::MEMBER_NODES.to_string());
        }
        if !structural().is_some_and(|s| s.targets.member_header.is_ok()) {
            off.push(phoecord_transport::parts::MEMBER_HEADER.to_string());
        }
        // For the plugin list: `phoecord plugins` and the Plugins page say which plugins are on
        // with a part off here (#1154).
        // Plus the parts a plugin turned off at runtime (`parts::mark_off`, #1205).
        off.extend(phoecord_transport::parts::runtime_off());
        let status =
            phoecord_transport::parts::Status::new(v.file_version.clone().unwrap_or_default(), off);
        phoecord_transport::parts::write(
            &phoecord_transport::config::Paths::resolve().data,
            &status,
        );
        phoecord_transport::parts::set_current(status);
        // Before the detours go live: the chat bar is drawn beside the client's button row from
        // the first frame, and over the composer only on a build where that row is not hooked.
        if on.contains(&View::ComposerButtons.signature()) {
            crate::hooks::chat_bar::ROW_WRAPPED.store(true, std::sync::atomic::Ordering::Release);
        }
        let rail_on = rail_wanted
            && !crate::hooks::skip::skipped("server_list")
            && crate::worker::rail_surface(&mut set, &scan, base, log);
        if rail_on {
            on.push("server_list");
        }
        if let Some(target) = open_server {
            open_server_surface(&mut set, base, target, rail_on, log);
            if !rail_on && crate::hooks::open_server::reading() {
                on.push("open_server");
            }
        }
        if on.is_empty() {
            return false;
        }
        match set.install_since(before) {
            Ok(()) => {
                log.log(&format!("view wrap: on ({})", on.join(", ")));
                if rail_on {
                    crate::hooks::server_row::installed(log);
                    crate::hooks::folder_column::installed();
                }
                // Install optional toolbar hooks separately. The verified row and menu
                // hooks stay active even if the toolbar cannot be installed.
                let before_toolbar = set.len();
                if on.contains(&View::MessageRow.signature())
                    // SAFETY: the scan describes the running image.
                    && unsafe { crate::hooks::toolbar::prepare(log, &mut set, &scan, base) }
                {
                    match set.install_since(before_toolbar) {
                        Ok(()) => crate::hooks::toolbar::activate(),
                        Err(error) => {
                            log.log(&format!("translate: toolbar install failed ({error})"));
                        }
                    }
                }
                // The rows now say what was deleted or edited, so the plugin running in this
                // process stops writing it into the messages' text; and they show
                // translations, so Translate stops answering its menu entry in the chat.
                // A plugin may open a modal only once the root view's render is wrapped.
                if on.contains(&View::App.signature()) {
                    crate::ui::modal::set_available(true);
                }
                // The row hands MessageLogger's red text and earlier versions to the message's
                // body only once a closure that draws it is wrapped.
                if crate::hooks::message_body::VIEWS
                    .iter()
                    .any(|view| on.contains(&view.signature()))
                {
                    crate::hooks::message_body::set_on();
                }
                if on.contains(&View::MessageRow.signature()) {
                    // On the proxy transport the marks come from the proxy's MessageLogger,
                    // where the rows know which message they draw (the reference mod row on 2.0.x).
                    if crate::worker::in_process().is_none()
                        && crate::hooks::message_row::rows_known()
                        && phoecord_transport::config::Config::load(
                            &phoecord_transport::config::Paths::resolve().config,
                        )
                        .is_ok_and(|cfg| cfg.is_enabled("message_logger"))
                    {
                        crate::hooks::logger_marks::start();
                    }
                    if crate::worker::in_process().is_none()
                        && crate::hooks::message_row::rows_known()
                        && phoecord_transport::config::Config::load(
                            &phoecord_transport::config::Paths::resolve().config,
                        )
                        .is_ok_and(|cfg| cfg.is_enabled("translate"))
                    {
                        crate::hooks::translations::start();
                    }
                    crate::ui::restart::message_rows_are_in();
                    phoecord_plugins::message_logger::shared_marks().show_in_rows();
                    // In this process the plugin learns here that the client keeps your own
                    // deleted messages (on the proxy transport, with the marks' subscription).
                    if crate::worker::in_process().is_some()
                        && crate::hooks::pending_delete::KEEPS_OWN
                            .load(std::sync::atomic::Ordering::Acquire)
                    {
                        let marks = phoecord_plugins::message_logger::shared_marks();
                        marks.client_keeps_own();
                        // The record detour says each delete it gave up.
                        marks.kept_reports_on();
                    }
                    phoecord_plugins::translate::shared_translations().show_in_rows();
                    phoecord_plugins::message_link_embeds::shared_previews().show_in_rows();
                    phoecord_plugins::message_link_embeds::shared_previews().redraw_with(|id| {
                        crate::hooks::row_ui::redraw_at(id, std::time::Instant::now());
                    });
                    crate::hooks::fake_pictures::start();
                }
                true
            }
            Err(e) => {
                log.log(&format!("view wrap: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// What the structural locators found on the running build (2.4.22), once [`locate_structural`]
/// ran; every [`crate::hooks::found::Scan`] of this process asks it first.
fn structural() -> Option<&'static crate::structural::Structural> {
    crate::structural::current()
}

/// Runs the structural locators on the mapped exe (its `.text` replaced by `pristine`, the
/// file's, when another DLL patched the running code), or reads what they found on this build
/// from `%LOCALAPPDATA%\PhoeCord\locators.json`, and logs each target.
fn locate_structural(log: &Logger, v: &version::ClientVersion, pristine: Option<&[u8]>) {
    if crate::structural::current().is_some() {
        return;
    }
    let started = Instant::now();
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the
    // process; `SizeOfImage` bytes from it are the mapped image. Only the readable sections are
    // read, through the headers' own section table.
    let image = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return log.log("structural locators: cannot get the host module");
        }
        let Ok(size) = crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000)) else {
            return log.log("structural locators: cannot read the image size");
        };
        std::slice::from_raw_parts(base, size)
    };
    let Ok(pe) = crate::pe::Pe::parse_mapped(image) else {
        return log.log("structural locators: cannot parse the mapped exe");
    };
    let cache = crate::structural::Cache::default_path(phoecord_core::portable::local_app_data());
    // The fingerprint is read where the locators read (#1160): the file's `.text` when another
    // DLL patched the running code, else the mapped image.
    let probes = crate::structural::pe_probes(&pe, pristine);
    let found = crate::structural::cached_checked(
        cache.as_deref(),
        &crate::structural::build_key(v),
        &probes,
        || crate::structural::locate(&pe, image.as_ptr() as usize, pristine),
    );
    let Some((targets, source)) = found else {
        return log
            .log("structural locators: not an x86-64 exe with a function table; signatures only");
    };
    let cached = source == crate::structural::Source::Cached;
    log.log(&match &source {
        crate::structural::Source::Cached => "structural cache: hit".to_string(),
        crate::structural::Source::Located { lookup } => format!("structural cache: {lookup}"),
    });
    log.log(&format!(
        "structural locators: {} in {} ms (source {}, PhoeCord {})",
        if cached { "read from the cache" } else { "ran" },
        started.elapsed().as_millis(),
        phoecord_sigs::SOURCE,
        crate::structural::PHOECORD
    ));
    let s = crate::structural::Structural { targets };
    for line in s.report() {
        log.log(&line);
    }
    crate::structural::set_current(s, v.file_version.as_deref().unwrap_or(""));
}

/// `SizeOfImage` of the host exe, 0 when unreadable (every locator then fails as out of image).
pub(crate) fn image_len() -> u32 {
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process;
    // its first page holds the PE headers.
    unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return 0;
        }
        crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000))
            .map_or(0, |n| u32::try_from(n).unwrap_or(0))
    }
}

/// Logs which network entry points this Phoenix build could run in-process, and whether the
/// launch would (all or nothing, 2.2.8); returns what the locators found. The transport is
/// started only by an `in-process` launch ([`start_in_process`]).
fn report_network_plan(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
    image_len: u32,
) -> crate::hooks::found::HookPlan {
    #[allow(unused_mut)]
    let mut found = crate::hooks::found::HookPlan::locate(&crate::hooks::found::Scan {
        sigs,
        text,
        text_rva: v.text_rva,
        image_len,
        structural: structural(),
        build: v.file_version.as_deref().unwrap_or(""),
    });
    // Hooked from `DllMain`: the rescan cannot match its patched first bytes.
    #[cfg(target_arch = "x86_64")]
    if crate::hooks::gateway_send_text::early() {
        found.send_text = Ok(crate::hooks::found::Found {
            rva: crate::hooks::gateway_send_text::rva(),
            target: crate::hooks::found::GatewaySendText,
        });
    }
    for line in found.failures() {
        log.log(&line);
    }
    let plan = crate::plan::Plan::from_hooks(&found);
    // The network half only: every UI surface logs its own line when it installs.
    for line in plan.report_network() {
        log.log(&line);
    }
    log.log(if plan.all_in_process() {
        "network: every entry point found; an in-process launch runs here without the proxy"
    } else {
        "network: through the proxy for this launch"
    });
    found
}

/// An `in-process` launch (2.2.8): the loader runs the plugin chain (2.2.7). On other targets
/// than Windows x64 there is no detour, so nothing starts.
fn start_in_process(
    launched: &crate::choice::Launched,
    found: crate::hooks::found::HookPlan,
    text_hash: &str,
) {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        crate::start::start(
            launched,
            found,
            base..base + image_len() as usize,
            text_hash,
            log,
        );
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (launched, found, text_hash);
        Logger::from_env().log("in-process: not on this architecture; nothing hooked");
    }
}

/// The read-only gateway observer of a proxy launch (2.4.28), on the shared worker code.
fn install_gateway_observer(log: &Logger, found: &crate::hooks::found::HookPlan) {
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    crate::worker::install_gateway_observer(log, found, base);
}

#[cfg(test)]
mod layout_gate_tests {
    use super::*;

    fn with(f: Option<&str>) -> version::ClientVersion {
        version::ClientVersion {
            file_version: f.map(str::to_string),
            text_hash: String::new(),
            text_rva: 0,
            text_len: 0,
        }
    }
    fn at(f: &str) -> version::ClientVersion {
        with(Some(f))
    }

    #[test]
    fn hooks_that_read_moved_layouts_stay_off_on_2498() {
        assert!(build_checked(&at("0.1.0.2208")).is_ok());
        assert!(build_checked(&at("0.1.0.2498")).is_ok());
        assert!(build_checked(&at("0.1.0.9999")).is_err());
        assert!(build_checked(&with(None)).is_err());
        assert!(layouts_adapted(&at("0.1.0.2208")).is_ok());
        let e = layouts_adapted(&at("0.1.0.2498")).unwrap_err();
        assert!(e.contains("0.1.0.2498"), "{e}");
        assert!(layouts_adapted(&with(None)).is_err());
    }

    #[test]
    fn the_settings_area_is_on_for_both_checked_builds_and_off_for_others() {
        assert!(settings_adapted(&at("0.1.0.2208")).is_ok());
        assert!(settings_adapted(&at("0.1.0.2498")).is_ok());
        assert!(settings_adapted(&at("0.1.0.7")).is_err());
        assert!(settings_adapted(&with(None)).is_err());
    }
}
