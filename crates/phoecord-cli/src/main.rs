//! `phoecord`: command line front end. Thin: every command calls library code.
//!
//! Every user-facing string comes from the `.ftl` bundles of `phoecord-i18n` through one `Localizer`.

mod app_icon;
mod catalog;
mod check;
mod client_watch;
mod detach;
mod dev;
mod early_access;
mod help;
#[cfg(unix)]
mod linux_launch;
mod log;
mod phoenix_release;
mod plugin_list;
mod portable_proxy;
mod safe_start;
mod selftest;
mod signatures;
mod sigs;
mod theme;
mod timing;
mod upgrade;
mod verbose_log;

use anyhow::{Context, Result};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use phoecord_i18n::{Args, Localizer, Resolved, resolve_language};
use phoecord_installer::launch::Occupant;
use phoecord_installer::log::Step;
use phoecord_installer::shortcut::Outcome;
use phoecord_installer::uninstall::Kept;
use phoecord_installer::{portable_ca, portable_phoenix_dir};
use phoecord_plugin_runtime::Chain;
use phoecord_plugin_runtime::package::PackageSet;
use phoecord_plugin_runtime::wasm::WasmRuntime;
use phoecord_proxy::config::{Config, Paths, PhoenixRelease, PhoenixTransport};
use phoecord_proxy::{Proxy, ca, server, trust};
use std::path::Path;
use std::time::{Duration, Instant};

/// Help texts are set at run time by `help::localize`: clap wants `&'static str` here.
#[derive(Parser)]
#[command(
    name = "phoecord",
    version,
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true
)]
struct Cli {
    #[arg(long, global = true, value_name = "CODE")]
    lang: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

/// The Discord channels `--channel` accepts.
#[derive(Clone, Copy, clap::ValueEnum)]
enum ChannelArg {
    Stable,
    Ptb,
    Canary,
    Phoenix,
}

impl From<ChannelArg> for phoecord_installer::Channel {
    fn from(c: ChannelArg) -> Self {
        match c {
            ChannelArg::Stable => Self::Stable,
            ChannelArg::Ptb => Self::Ptb,
            ChannelArg::Canary => Self::Canary,
            ChannelArg::Phoenix => Self::Phoenix,
        }
    }
}

/// `--transport`: how a Desktop Phoenix launch carries its traffic (2.2.8).
#[derive(Clone, Copy, clap::ValueEnum)]
enum TransportArg {
    Auto,
    Proxy,
    InProcess,
}

impl From<TransportArg> for PhoenixTransport {
    fn from(t: TransportArg) -> Self {
        match t {
            TransportArg::Auto => Self::Auto,
            TransportArg::Proxy => Self::Proxy,
            TransportArg::InProcess => Self::InProcess,
        }
    }
}

/// `--release`: the Phoenix release to follow (2.4.31).
#[derive(Clone, Copy, clap::ValueEnum)]
enum ReleaseArg {
    Stable,
    Canary,
}

impl From<ReleaseArg> for PhoenixRelease {
    fn from(r: ReleaseArg) -> Self {
        match r {
            ReleaseArg::Stable => Self::Stable,
            ReleaseArg::Canary => Self::Canary,
        }
    }
}

/// `on` or `off`.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Subcommand)]
enum AutostartCmd {
    /// Open Discord through PhoeCord at sign-in instead of Discord's own start-up entry (Windows).
    Discord {
        #[arg(value_enum)]
        state: OnOff,
        #[arg(long, value_enum, hide_possible_values = true)]
        channel: Option<ChannelArg>,
    },
}

#[derive(Subcommand)]
enum PhoenixCmd {
    /// Installs Discord Phoenix on a PC that does not have it, with shortcuts through PhoeCord.
    Install {
        #[arg(long, value_enum, hide_possible_values = true)]
        release: Option<ReleaseArg>,
        #[arg(long)]
        accept_terms: bool,
        /// Print `progress: <stage> <percent>` lines (not localized) instead of the human
        /// download line, and exit with 10 (network), 11 (bad package), 12 (disk) on failure.
        #[arg(long)]
        progress: bool,
    },
}

/// What `launch` was asked to start: an explicit command, or a channel (none: the only client).
struct Launch {
    command: Vec<String>,
    channel: Option<phoecord_installer::Channel>,
    /// `--transport`; `None`: `[phoenix] transport` from the config.
    transport: Option<PhoenixTransport>,
    /// `--also-inject`; empty: `[phoenix] also_inject` from the config.
    also_inject: Vec<std::path::PathBuf>,
    /// `--gate-only` (`Some(true)`) or `--full` (`Some(false)`); `None`: `[phoenix] gate_only`.
    gate_only: Option<bool>,
    /// `--safe`: every plugin off for this start.
    safe: bool,
    /// How safe mode sees this start; set once the client is known, for a full start with the
    /// loader.
    start: std::sync::OnceLock<safe_start::Plan>,
    /// `--build`: `latest`, `installed` or a version kept beside it; `None`: `[phoenix] build`.
    build: Option<String>,
    /// `--release`; `None`: `[phoenix] release`.
    release: Option<PhoenixRelease>,
    /// `--client`: the client in this folder (PhoeCord's own Phoenix install next to the
    /// early-access one, or a build kept beside it); `None`: the first of the channel. A folder
    /// that holds no such client is an error, never another client.
    client: Option<std::path::PathBuf>,
    /// The folder a restarted client was picked by ([`ENV_CLIENT`]): unlike `--client`, one that
    /// is gone (Discord replaced an early-access build) falls back to the first of the channel.
    restart_client: Option<std::path::PathBuf>,
    /// `--dry-run`: every step up to starting the client, then stop (times the start).
    dry_run: bool,
}

/// The folder a launch's client was picked by (`--client`), passed to the client so Phoenix's own
/// restart (`phoecord launch --channel phoenix --after-exit`) picks the same one again.
const ENV_CLIENT: &str = "PHOECORD_CLIENT";

/// `phoecord plugins export|import`: the plugin list file.
#[derive(Subcommand)]
enum PluginsCmd {
    /// Write which plugins are on and their settings to a file.
    Export {
        #[arg(value_name = "FILE", default_value = "phoecord-plugins.toml")]
        file: std::path::PathBuf,
    },
    /// Read a plugin list file: show what would change, ask, then apply.
    Import {
        #[arg(value_name = "FILE")]
        file: std::path::PathBuf,
        /// Apply without asking.
        #[arg(long)]
        yes: bool,
    },
}
#[derive(Subcommand)]
enum SourceCmd {
    Add {
        #[arg(value_name = "LINK")]
        link: String,
        #[arg(long)]
        name: Option<String>,
    },
    List,
    Remove {
        #[arg(value_name = "LINK|NAME")]
        which: String,
    },
}

#[derive(Subcommand)]
enum Cmd {
    Run,
    Launch {
        #[arg(
            long,
            value_enum,
            conflicts_with = "command",
            hide_possible_values = true
        )]
        channel: Option<ChannelArg>,
        #[arg(
            long,
            value_enum,
            conflicts_with = "command",
            hide_possible_values = true
        )]
        transport: Option<TransportArg>,
        /// Another DLL to load into Discord Phoenix after PhoeCord's loader (repeat for more), for
        /// a mod you run alongside, such as another mod's phoenix.dll. Replaces `[phoenix] also_inject`.
        #[arg(long, value_name = "DLL", conflicts_with = "command")]
        also_inject: Vec<std::path::PathBuf>,
        /// Start Discord Phoenix with the access gate's bypass only: no other hook, no plugins.
        #[arg(long, conflicts_with_all = ["command", "full"])]
        gate_only: bool,
        /// Start Discord Phoenix with every hook even on a build PhoeCord has no table for.
        #[arg(long, conflicts_with = "command")]
        full: bool,
        /// Start Discord Phoenix with every plugin off, for this start only.
        #[arg(long, conflicts_with = "command")]
        safe: bool,
        /// Which Discord Phoenix build to start: `latest`, `installed`, or a version kept beside it.
        #[arg(long, value_name = "VERSION", conflicts_with = "command")]
        build: Option<String>,
        /// Which Discord Phoenix release to follow: stable or canary.
        #[arg(
            long,
            value_enum,
            conflicts_with = "command",
            hide_possible_values = true
        )]
        release: Option<ReleaseArg>,
        /// First wait for this process to end: how the loader restarts the client it is in.
        #[arg(long, value_name = "PID", hide = true)]
        after_exit: Option<u32>,
        /// The client in this folder, when a channel has several (PhoeCord's own Phoenix
        /// install next to the one ordinary Discord installs).
        #[arg(long, value_name = "DIR", hide = true, conflicts_with = "command")]
        client: Option<std::path::PathBuf>,
        /// Do everything up to starting the client, log how long each step took, and stop.
        #[arg(long, hide = true)]
        dry_run: bool,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    Setup {
        #[arg(long)]
        accept_terms: bool,
        #[arg(long, value_enum, hide_possible_values = true)]
        channel: Option<ChannelArg>,
        #[arg(long)]
        loader: bool,
        /// Do not open Discord through PhoeCord at sign-in (Windows).
        #[arg(long)]
        no_discord_autostart: bool,
    },
    /// Start-up entries PhoeCord manages.
    Autostart {
        #[command(subcommand)]
        cmd: AutostartCmd,
    },
    /// Safe mode on or off (`[phoenix] safe_mode`).
    SafeMode {
        #[arg(value_enum)]
        state: OnOff,
    },
    /// Discord Phoenix on this PC.
    Phoenix {
        #[command(subcommand)]
        cmd: PhoenixCmd,
    },
    /// Downloads the newest build of a Phoenix release for the next start; `launch` runs it.
    #[command(hide = true)]
    PhoenixUpdate {
        #[arg(long, value_enum)]
        release: Option<ReleaseArg>,
    },
    /// Starts the launch that handed over to a PhoeCord update again (the setup runs it).
    #[command(hide = true)]
    ResumeLaunch,
    /// Reads Discord Phoenix ahead of its next start, in the background: the given exes, else the
    /// ones the next start may open.
    #[command(hide = true)]
    WarmClient {
        exe: Vec<std::path::PathBuf>,
    },
    Uninstall,
    Stop,
    Upgrade,
    Trust,
    Untrust,
    Plugins {
        #[command(subcommand)]
        cmd: Option<PluginsCmd>,
    },
    Install {
        target: String,
        #[arg(long, value_name = "NAME|LINK")]
        source: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    Update {
        id: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    Remove {
        id: String,
    },
    Catalog,
    /// Plugin sources of the user's own.
    Source {
        #[command(subcommand)]
        cmd: SourceCmd,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Toggle {
        name: String,
    },
    Log {
        #[arg(short, default_value_t = 20)]
        n: usize,
    },
    ImportVencord {
        #[arg(long, value_name = "FILE")]
        path: Option<std::path::PathBuf>,
    },
    Selftest,
    Check {
        exe: std::path::PathBuf,
        #[arg(long, value_name = "DIR", default_value = "signatures")]
        signatures: std::path::PathBuf,
        #[arg(long)]
        no_addresses: bool,
    },
    Sigs {
        exe: std::path::PathBuf,
        #[arg(long)]
        no_addresses: bool,
    },
    Paths,
    Signatures {
        #[command(subcommand)]
        cmd: signatures::SignaturesCmd,
    },
    Theme {
        #[command(subcommand)]
        cmd: theme::ThemeCmd,
    },
    Dev {
        #[command(subcommand)]
        cmd: dev::DevCmd,
    },
}

/// A message with `{ $name }` variables, from `(name, value)` pairs.
fn tf(l: &Localizer, key: &str, vars: &[(&str, &str)]) -> String {
    let mut a = Args::new();
    for (k, v) in vars {
        a.set(*k, v.to_string());
    }
    l.t_args(key, &a)
}

/// The console's messages (`PHOECORD_LOG`, else info), and `proxy.log` with verbose logs on.
fn init_logs(data: &std::path::Path) {
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let console = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_filter(
            tracing_subscriber::EnvFilter::try_from_env("PHOECORD_LOG")
                .unwrap_or_else(|_| "phoecord_proxy=info,phoecord=info".into()),
        );
    let switch = verbose_log::Switch::new(data);
    let dir = data.to_path_buf();
    let file = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(move || verbose_log::writer(&dir))
        .with_filter(tracing_subscriber::filter::dynamic_filter_fn(
            move |meta, _| verbose_log::wanted(meta) && switch.on(),
        ));
    // Portable mode: `<data>\portable.log` always gets PhoeCord's info messages, whatever the
    // switches say, written from the first line on (a launch that hangs still leaves it).
    let portable_dir = data.to_path_buf();
    let portable_file = phoecord_core::portable::current().map(|_| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_target(false)
            .with_writer(move || verbose_log::portable_writer(&portable_dir))
            .with_filter(tracing_subscriber::filter::dynamic_filter_fn(|meta, _| {
                meta.target().starts_with("phoecord") && *meta.level() <= tracing::Level::INFO
            }))
    });
    tracing_subscriber::registry()
        .with(console)
        .with(file)
        .with(portable_file)
        .init();
    if phoecord_core::portable::current().is_some() {
        tracing::info!(
            "portable log: phoecord {} pid {} exe {} args {:?}",
            env!("CARGO_PKG_VERSION"),
            std::process::id(),
            std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            std::env::args().skip(1).collect::<Vec<_>>()
        );
        std::panic::set_hook(Box::new(|info| {
            tracing::error!("portable: panic: {info}");
        }));
    }
    if phoecord_core::verbose::is_on(data) {
        tracing::info!(
            "verbose logs on: phoecord {} ({} {}), pid {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::process::id()
        );
    }
}

fn chain() -> Chain {
    Chain::new(phoecord_plugins::builtin())
}

fn main() {
    timing::begin();
    let paths = Paths::resolve();
    init_logs(&paths.data);
    // The language is needed before clap runs, so that `--help` is already translated.
    let raw: Vec<String> = std::env::args().collect();
    let resolved = language(&paths, help::lang_from_args(&raw).as_deref());
    let l10n = Localizer::new(&resolved.lang);
    for w in &resolved.warnings {
        eprintln!("{}: {w}", l10n.t("cli-warning-prefix"));
    }
    let matches = help::localize(Cli::command(), &l10n).get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    // Whether nobody sees what a failed start prints; asked before the command runs.
    let unseen = matches!(cli.cmd, Some(Cmd::Run | Cmd::Launch { .. })) && detach::is_hidden_copy();
    let background = matches!(cli.cmd, Some(Cmd::Run));
    let (config, log) = (paths.config.clone(), paths.data.join("phoecord.log"));
    if let Err(e) = dispatch(cli, paths, &resolved, &l10n) {
        if phoecord_core::portable::current().is_some() {
            tracing::error!("portable: stopped with an error: {e:#}");
            portable_error_box(&describe_error(&e, &l10n));
        } else if unseen && !(background && another_proxy_runs(&config)) {
            let log = tf(
                &l10n,
                "cli-start-failed-log",
                &[("path", &log.display().to_string())],
            );
            message_box(
                "PhoeCord",
                &format!("{}\n\n{log}", describe_error(&e, &l10n)),
                true,
            );
        }
        eprintln!(
            "{}: {}",
            l10n.t("cli-error-prefix"),
            describe_error(&e, &l10n)
        );
        std::process::exit(1);
    }
}

/// Whether a PhoeCord proxy answers on the configured address: a `phoecord run` that failed at
/// sign-in because a launch was faster is no failure to the user.
fn another_proxy_runs(config: &std::path::Path) -> bool {
    let listen = Config::load(config)
        .unwrap_or_else(|_| Config::default())
        .listen;
    matches!(
        phoecord_installer::launch::probe_proxy(&listen),
        Occupant::PhoeCord(_)
    )
}

/// Portable mode: a launch that fails says so in a window (there is no console to read), and
/// where the log is. Never shown for the commands that ran in a terminal.
#[cfg(windows)]
fn portable_notice(text: &str) {
    notice_box(text, false);
}

#[cfg(not(windows))]
fn portable_notice(_: &str) {}

#[cfg(windows)]
fn portable_error_box(text: &str) {
    notice_box(text, true);
}

#[cfg(windows)]
fn notice_box(text: &str, error: bool) {
    // A terminal reads the error itself; a window is only for a process nobody watches.
    if error && std::env::var_os(detach::ENV).is_none() {
        return;
    }
    let body = if error {
        format!(
            "{text}\n\nThe log to send: data\\phoecord\\portable.log (in the PhoeCord Portable folder)."
        )
    } else {
        text.to_string()
    };
    message_box("PhoeCord Portable", &body, error);
}

/// A plain message box; returns when it is closed.
#[cfg(windows)]
fn message_box(title: &str, body: &str, error: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (b, t) = (wide(body), wide(title));
    // SAFETY: both buffers are NUL-terminated and live for the call; no owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            b.as_ptr(),
            t.as_ptr(),
            MB_OK
                | if error {
                    MB_ICONERROR
                } else {
                    MB_ICONINFORMATION
                }
                | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn portable_error_box(_: &str) {}

#[cfg(not(windows))]
fn message_box(_: &str, _: &str, _: bool) {}

/// The error chain as one line; a few known errors get their localized text.
fn describe_error(e: &anyhow::Error, l10n: &Localizer) -> String {
    if let Some(c) = e.downcast_ref::<phoecord_installer::launch::ChooseError>() {
        use phoecord_installer::launch::ChooseError;
        return match c {
            ChooseError::NotInstalled(phoecord_installer::Channel::Phoenix) => {
                l10n.t("cli-err-phoenix-not-installed")
            }
            ChooseError::NotInstalled(ch) => tf(
                l10n,
                "cli-err-channel-not-installed",
                &[("channel", ch.name())],
            ),
            ChooseError::Several(list) => {
                let list: Vec<String> = list
                    .iter()
                    .map(|(ch, root)| format!("  --channel {:<6} {}", ch.name(), root.display()))
                    .collect();
                tf(
                    l10n,
                    "cli-err-several-clients",
                    &[(
                        "list",
                        &list.join(
                            "
",
                        ),
                    )],
                )
            }
        };
    }
    if let Some(b) = e.downcast_ref::<phoecord_installer::launch::BuildError>() {
        use phoecord_installer::launch::BuildError;
        return match b {
            BuildError::Missing { version, kept } => tf(
                l10n,
                "cli-err-phoenix-build-missing",
                &[("version", version), ("builds", &kept.join(", "))],
            ),
            BuildError::NoClient(dir) => tf(
                l10n,
                "cli-err-phoenix-client-missing",
                &[("dir", &dir.display().to_string())],
            ),
            BuildError::Conflict { client, build } => tf(
                l10n,
                "cli-err-phoenix-build-conflict",
                &[("client", client), ("build", build)],
            ),
        };
    }
    if e.downcast_ref::<phoecord_installer::launch::NoDiscord>()
        .is_some()
    {
        let key = if cfg!(windows) {
            "cli-err-no-discord-windows"
        } else if cfg!(target_os = "macos") {
            "cli-err-no-discord-macos"
        } else {
            "cli-err-no-discord-linux"
        };
        return l10n.t(key);
    }
    format!("{e:#}")
}

fn dispatch(cli: Cli, paths: Paths, resolved: &Resolved, l10n: &Localizer) -> Result<()> {
    // No subcommand: say what this is and start nothing. Autostart, shortcuts and the installer
    // window all pass `run` or `launch` explicitly, so this is only someone opening the program.
    let Some(cmd) = cli.cmd else {
        println!("{}", l10n.t("cli-intro").trim_end());
        // PhoeCord Portable: the program in `app\` was double-clicked. Its window would close at
        // once with nothing started; say what to open instead.
        if phoecord_core::portable::current().is_some() && detach::opened_by_double_click() {
            tracing::info!("portable: started with no command (a double click); nothing to do");
            portable_notice(
                "phoecord.exe is the engine of PhoeCord Portable and starts nothing by itself.\n\n\
                 Start \"PhoeCord Portable.exe\" (in the folder above app\\) instead.",
            );
        }
        return Ok(());
    };
    // A shortcut, autostart or double click gives `run` and `launch` a console window of their own:
    // they start again without one (`detach`).
    if matches!(cmd, Cmd::Run | Cmd::Launch { .. } | Cmd::ResumeLaunch)
        && detach::relaunch_hidden(&paths.data)
    {
        return Ok(());
    }
    if matches!(cmd, Cmd::Run | Cmd::Launch { .. }) {
        timing::report_handover();
        timing::step("start (language, command line)");
    }
    match cmd {
        Cmd::Run => runtime()?.block_on(run(paths, None, l10n, lang_flag(resolved))),
        Cmd::Launch {
            command,
            channel,
            transport,
            also_inject,
            gate_only,
            full,
            safe,
            build,
            release,
            after_exit,
            client,
            dry_run,
        } => {
            if let Some(pid) = after_exit {
                let listen = Config::load(&paths.config)
                    .map(|c| c.listen)
                    .unwrap_or_else(|_| Config::default().listen);
                wait_for_old_client(pid, &listen);
            }
            let launch = Launch {
                command,
                channel: channel.map(Into::into),
                transport: transport.map(Into::into),
                also_inject,
                gate_only: match (gate_only, full) {
                    (true, _) => Some(true),
                    (_, true) => Some(false),
                    _ => None,
                },
                safe,
                start: Default::default(),
                build,
                release: release.map(Into::into),
                // A restart of a client picked by its folder comes back to that folder.
                restart_client: client
                    .is_none()
                    .then(|| std::env::var_os(ENV_CLIENT).map(Into::into))
                    .flatten(),
                client,
                dry_run,
            };
            let splash_paths = Paths {
                config: paths.config.clone(),
                data: paths.data.clone(),
            };
            let r = runtime()?.block_on(run(paths, Some(launch), l10n, lang_flag(resolved)));
            // However the launch ended (a client that did not start too), the update splash goes.
            upgrade::splash_done(&splash_paths);
            r
        }
        Cmd::Setup {
            accept_terms,
            channel,
            loader,
            no_discord_autostart,
        } => setup(
            &paths,
            l10n,
            &resolved.lang,
            accept_terms,
            channel.map(Into::into),
            loader,
            no_discord_autostart,
        ),
        Cmd::Autostart {
            cmd: AutostartCmd::Discord { state, channel },
        } => autostart_discord(&paths, l10n, state == OnOff::On, channel.map(Into::into)),
        Cmd::SafeMode { state } => safe_mode(&paths, l10n, state == OnOff::On),
        Cmd::Phoenix {
            cmd:
                PhoenixCmd::Install {
                    release,
                    accept_terms,
                    progress,
                },
        } => {
            ask_terms(l10n, &resolved.lang, accept_terms)?;
            let done =
                phoenix_release::install_command(&paths, release.map(Into::into), l10n, progress);
            if let Err(e) = &done {
                // The exit code is part of the contract of `phoenix install` (RUNBOOK).
                eprintln!(
                    "{}: {}",
                    l10n.t("cli-error-prefix"),
                    describe_error(e, l10n)
                );
                std::process::exit(phoenix_release::install_exit_code(e));
            }
            done
        }
        Cmd::PhoenixUpdate { release } => {
            phoenix_release::update_command(&paths, release.map(Into::into), l10n)
        }
        Cmd::ResumeLaunch => upgrade::resume_launch(&paths, l10n),
        Cmd::WarmClient { exe } => {
            std::process::exit(warm_client(&paths, exe).exit_code());
        }
        Cmd::Uninstall => uninstall(l10n),
        Cmd::Stop => upgrade::stop(l10n),
        Cmd::Upgrade => upgrade::run(&paths, l10n),
        Cmd::Trust => {
            let ca = ca::Authority::load_or_create(&ca_dir(&paths)?)?;
            trust::install(&ca.ca_pem_path)
        }
        Cmd::Untrust => trust::uninstall(),
        Cmd::Plugins { cmd: None } => plugins(&paths, l10n),
        Cmd::Plugins {
            cmd: Some(PluginsCmd::Export { file }),
        } => plugin_list::export(&paths, l10n, &chain().manifests(), &file),
        Cmd::Plugins {
            cmd: Some(PluginsCmd::Import { file, yes }),
        } => plugin_list::import(&paths, l10n, &chain().manifests(), &file, yes),
        Cmd::Install {
            target,
            source,
            yes,
        } => catalog::install(&paths, l10n, &target, source.as_deref(), yes),
        Cmd::Update { id, yes } => catalog::update(&paths, l10n, id.as_deref(), yes),
        Cmd::Remove { id } => catalog::remove(&paths, l10n, &id),
        Cmd::Catalog => catalog::list(&paths, l10n),
        Cmd::Source { cmd } => match cmd {
            SourceCmd::Add { link, name } => {
                catalog::source_add(&paths, l10n, &link, name.as_deref())
            }
            SourceCmd::List => catalog::source_list(&paths, l10n),
            SourceCmd::Remove { which } => catalog::source_remove(&paths, l10n, &which),
        },
        Cmd::Enable { name } => switch(&paths, &name, Some(true), l10n),
        Cmd::Disable { name } => switch(&paths, &name, Some(false), l10n),
        Cmd::Toggle { name } => switch(&paths, &name, None, l10n),
        Cmd::Log { n } => log::run(&paths, n, l10n),
        Cmd::ImportVencord { path } => import_vencord(&paths, path, l10n),
        Cmd::Dev { cmd } => dev::run(cmd, &paths, l10n),
        Cmd::Signatures { cmd } => signatures::run(cmd, l10n),
        Cmd::Theme { cmd } => theme::run(cmd, &paths, l10n),
        Cmd::Selftest => runtime()?.block_on(selftest::run(paths, l10n)),
        Cmd::Check {
            exe,
            signatures,
            no_addresses,
        } => check::run(&exe, &signatures, !no_addresses, l10n),
        Cmd::Sigs { exe, no_addresses } => sigs::run(&exe, !no_addresses, l10n),
        Cmd::Paths => {
            for (key, p) in [
                ("cli-paths-config", paths.config.clone()),
                ("cli-paths-ca", ca_dir_shown(&paths).join("ca.pem")),
                ("cli-paths-plugins", paths.data.join("plugins")),
            ] {
                println!("{}", paths_line(l10n, key, &p.display().to_string()));
            }
            let extra = Config::load(&paths.config)
                .map(|c| c.clients)
                .unwrap_or_default();
            // Phoenix is a Windows client: elsewhere its line would only show a Windows path.
            if cfg!(windows) {
                println!(
                    "{}",
                    phoenix_line(l10n, &phoecord_installer::discover::discover_with(&extra))
                );
            }
            let source = l10n.t(&format!("lang-source-{}", resolved.source.id()));
            println!(
                "{}",
                paths_line(
                    l10n,
                    "cli-paths-language",
                    &format!("{} ({source})", l10n.language())
                )
            );
            Ok(())
        }
    }
}

/// The `phoecord paths` line for Desktop Phoenix: its install folder and build, or that it was
/// not found.
fn phoenix_line(l10n: &Localizer, clients: &[phoecord_installer::discover::Client]) -> String {
    let value = match clients
        .iter()
        .find(|c| c.channel == phoecord_installer::Channel::Phoenix)
    {
        Some(c) => match &c.version {
            Some(v) => format!("{} ({v})", c.root.display()),
            None => c.root.display().to_string(),
        },
        // Portable mode looks in its own folder only: say which.
        None => match phoecord_core::portable::current() {
            Some(p) => tf(
                l10n,
                "cli-paths-phoenix-missing-in",
                &[(
                    "path",
                    &phoecord_installer::discover::own_phoenix_dir(&p.phoenix_local())
                        .display()
                        .to_string(),
                )],
            ),
            None => l10n.t("cli-paths-phoenix-missing"),
        },
    };
    paths_line(l10n, "cli-paths-phoenix", &value)
}

/// The labels of `phoecord paths`.
const PATHS_LABELS: [&str; 5] = [
    "cli-paths-config",
    "cli-paths-ca",
    "cli-paths-plugins",
    "cli-paths-phoenix",
    "cli-paths-language",
];

/// One line of `phoecord paths`: the label `key`, then `value`, in one column for every label.
fn paths_line(l10n: &Localizer, key: &str, value: &str) -> String {
    let longest = PATHS_LABELS.iter().map(|k| l10n.t(k).chars().count()).max();
    let label = l10n.t(key);
    // Ten columns at least, as before.
    let pad = (longest.unwrap_or(0) + 1).max(10) - label.chars().count();
    format!("{label}{}{value}", " ".repeat(pad))
}

/// `--lang`, then `language` in config.toml (read without creating the file), then the OS.
fn language(paths: &Paths, flag: Option<&str>) -> Resolved {
    let cfg = if paths.config.exists() {
        Config::load(&paths.config).ok().and_then(|c| c.language)
    } else {
        None
    };
    resolve_language(
        flag,
        cfg.as_deref(),
        phoecord_i18n::detect_os_language().as_deref(),
    )
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Runtime::new()?)
}

/// The warning for `run` and `launch` when the CA they load is not in the OS trust stores.
/// The folder of the proxy CA (`ca.pem` + `ca.key`): the data folder, or in portable mode the
/// PC's one PhoeCord CA (the installed PhoeCord's, else the shared portable one, made once).
pub(crate) fn ca_dir(paths: &Paths) -> Result<std::path::PathBuf> {
    if phoecord_core::portable::current().is_none() {
        return Ok(paths.data.clone());
    }
    let c = portable_ca::choose(&portable_ca::RealStore, &portable_ca::Places::system())
        .context("finding the PhoeCord certificate of this PC")?;
    match c.source {
        portable_ca::Source::Installed => {
            tracing::info!("portable: using the installed PhoeCord's certificate")
        }
        portable_ca::Source::Shared => {
            tracing::info!("portable: using the shared portable certificate of this PC")
        }
        portable_ca::Source::SharedNew => tracing::info!(
            "portable: created the shared portable certificate of this PC in {}",
            c.dir.display()
        ),
    }
    Ok(c.dir)
}

/// [`ca_dir`] for display only: creates nothing (the shared folder when the PC has no CA yet).
fn ca_dir_shown(paths: &Paths) -> std::path::PathBuf {
    if phoecord_core::portable::current().is_none() {
        return paths.data.clone();
    }
    let places = portable_ca::Places::system();
    portable_ca::find(&portable_ca::RealStore, &places)
        .map(|c| c.dir)
        .or(places.shared)
        .unwrap_or_else(|| paths.data.clone())
}

fn ca_warning(ca_pem: &std::path::Path, l10n: &Localizer) -> Option<String> {
    phoecord_installer::ca::is_untrusted(&phoecord_installer::system::RealSystem, ca_pem).then(
        || {
            tf(
                l10n,
                "cli-warn-ca-untrusted",
                &[("path", &ca_pem.display().to_string())],
            )
        },
    )
}

/// Put the loader DLL back into the newest build of every client the user opted in for (Discord
/// moves to a new `app-x.y.z` folder on each update). Never fails the caller: problems are logged.
fn reconcile_loader(l10n: &Localizer) {
    use phoecord_installer::loader::{self, Outcome};
    let Ok(env) = phoecord_installer::system::Env::system() else {
        return;
    };
    for r in loader::ensure_loader(&env, &loader::default_source(&env)) {
        match &r.outcome {
            Outcome::UpToDate { .. } | Outcome::Unsupported(_) => {}
            Outcome::Installed { .. } => {
                tracing::info!("{}", loader_line(l10n, &r.channel, &r.outcome))
            }
            _ => tracing::warn!("{}", loader_line(l10n, &r.channel, &r.outcome)),
        }
    }
}

/// With "open Discord with PhoeCord at sign-in" on, take Discord's own Run value away again when
/// Discord wrote it back (it does when its own "Open Discord" setting is on). Never fails the caller.
fn reconcile_discord_autostart() {
    let Ok(env) = phoecord_installer::system::Env::system() else {
        return;
    };
    match phoecord_installer::discord_autostart::enforce(
        &env,
        &phoecord_installer::system::RealSystem,
    ) {
        Ok(removed) if !removed.is_empty() => tracing::info!(
            "Discord's own start-up entries taken away again: {}",
            removed.join(", ")
        ),
        Ok(_) => {}
        Err(e) => tracing::warn!("Discord start-up entries: {e:#}"),
    }
}

/// What happened to the loader of Discord `channel`, in words.
fn loader_line(
    l10n: &Localizer,
    channel: &str,
    outcome: &phoecord_installer::loader::Outcome,
) -> String {
    use phoecord_installer::loader::Outcome;
    let (key, path) = match outcome {
        Outcome::Unsupported(_) => return l10n.t("cli-loader-unsupported"),
        Outcome::InjectedAtLaunch { source } => ("cli-loader-injected", source),
        Outcome::NothingToInject { beside, installed } => {
            return tf(
                l10n,
                "cli-loader-nothing-to-inject",
                &[
                    ("beside", &beside.display().to_string()),
                    ("installed", &installed.display().to_string()),
                ],
            );
        }
        Outcome::Installed { path } => ("cli-loader-installed", path),
        Outcome::UpToDate { path } => ("cli-loader-up-to-date", path),
        Outcome::Foreign { path } => ("cli-loader-foreign", path),
        Outcome::SourceMissing { source } => ("cli-loader-source-missing", source),
        Outcome::NoBuild { client_dir } => ("cli-loader-no-build", client_dir),
        // No channel: install.log itself could not be read.
        Outcome::Failed(why) if channel.is_empty() => {
            return tf(l10n, "cli-loader-check-failed", &[("why", why)]);
        }
        Outcome::Failed(why) => {
            return tf(
                l10n,
                "cli-loader-failed",
                &[("channel", channel), ("why", why)],
            );
        }
    };
    tf(
        l10n,
        key,
        &[("channel", channel), ("path", &path.display().to_string())],
    )
}

/// The language when it came from `--lang`, for `Host::t` (the config and the OS are read live).
fn lang_flag(resolved: &Resolved) -> Option<String> {
    (resolved.source == phoecord_i18n::Source::Flag).then(|| resolved.lang.clone())
}

async fn run(
    paths: Paths,
    launch: Option<Launch>,
    l10n: &Localizer,
    lang_flag: Option<String>,
) -> Result<()> {
    // Once per start, first in `phoecord.log`: whether this run keeps everything in its folder.
    if let Some(portable) = phoecord_core::portable::current() {
        println!("{}", portable.log_line());
    }
    // Autostart's `run` is the moment to install a downloaded PhoeCord update (2.4.5): nothing is
    // running through it yet. `launch` installs one too when no Discord runs (2026-12-11), and
    // the setup starts this launch again through the new build.
    if launch.is_none() && upgrade::at_run_start(&paths, l10n) {
        return Ok(());
    }
    // Looked at again once the client runs (`upgrade::spawn_launch_check`), never before it.
    let check_paths = Paths {
        config: paths.config.clone(),
        data: paths.data.clone(),
    };
    let dry_run = launch.as_ref().is_some_and(|l| l.dry_run);
    if launch.is_some() {
        let env: Vec<(String, String)> = std::env::var(ENV_CLIENT)
            .ok()
            .map(|v| (ENV_CLIENT.to_string(), v))
            .into_iter()
            .collect();
        if upgrade::at_launch_start(&paths, l10n, env) {
            return Ok(());
        }
        timing::step("PhoeCord update: apply a ready download");
    }
    // `run` is what autostart starts and `launch` starts the client: both keep the loader in place,
    // before Discord can load the DLL.
    reconcile_loader(l10n);
    timing::step("loader file check");
    reconcile_discord_autostart();
    timing::step("Discord autostart entries");
    let cfg = Config::load_or_init(&paths.config)?;
    // Early-access Phoenix (ordinary Discord's own): PhoeCord's own Phoenix install into `clients`
    // once, and the "Discord Phoenix (PhoeCord)" shortcut for it.
    let mut cfg = early_access::startup(&paths, &cfg, l10n).unwrap_or(cfg);
    timing::step("config and early-access shortcuts");
    // Portable mode (M7): a launch never goes through a proxy this folder did not start (the
    // installed PhoeCord's, with the PC's config and plugins). It reuses its own recorded proxy
    // or listens on a free port of its own; the client is told that address.
    let portable = phoecord_core::portable::current().is_some();
    let (listen, _reuses_own) = if portable && launch.is_some() {
        portable_proxy::choose(
            &paths.data,
            phoecord_installer::launch::probe_proxy,
            portable_proxy::process_alive,
            portable_proxy::free_port,
        )?
    } else {
        (cfg.listen.clone(), false)
    };
    if portable && launch.is_some() {
        tracing::info!(
            "portable: the client will use the proxy at {listen} (own running proxy reused: {_reuses_own})"
        );
    }
    // Portable mode: the proxy CA is trusted once and kept; only the 1.0.4 crash marker goes. The
    // PC's own DiscordPhoenix folder is cleaned only when no proxy of this folder still runs.
    if portable && launch.is_some() && portable_ca::drop_old_marker(portable, &paths.data) {
        tracing::info!("portable: deleted the old certificate marker (the certificate stays)");
    }
    if portable
        && launch.is_some()
        && phoecord_installer::launch::probe_proxy(&listen) == Occupant::Nobody
    {
        // The same for `%LOCALAPPDATA%\DiscordPhoenix` of the PC, which the client made and a
        // crash kept (M9): only what the marker says PhoeCord saw not exist.
        if let Some(real) = portable_phoenix_dir::real_dir() {
            match portable_phoenix_dir::cleanup_leftover(portable, &real, &paths.data) {
                Ok(true) => tracing::info!(
                    "portable: removed %LOCALAPPDATA%\\DiscordPhoenix the client created"
                ),
                Ok(false) => {}
                Err(e) => tracing::warn!("portable: could not remove {}: {e:#}", real.display()),
            }
        }
    }
    // The trust check is a store lookup of some 50 ms: one per launch (a start that passed it
    // needs no warning from it again below).
    let mut ca_known_trusted = false;
    // Pick the client (and for Phoenix its transport) before anything starts: a wrong or missing
    // choice must change nothing.
    let mut client_start = match &launch {
        Some(l) => {
            let start = client_start(l, &cfg, &paths, &listen, l10n)?;
            timing::step("client and transport chosen");
            // In-process: no proxy process at all, not even an idle one (2.2.8).
            if let ClientStart::InProcess(s) = &start {
                if dry_run {
                    tracing::info!("dry run: the client would start in-process now");
                    return Ok(());
                }
                let dir_guard = begin_phoenix_dir(portable, &paths);
                let plan = l.start.get();
                if let Some(plan) = plan {
                    plan.begin();
                }
                let r = start_injected(s, l10n);
                timing::step("client started (in-process)");
                upgrade::splash_done(&check_paths);
                let followed = r.as_ref().ok().map(|pid| follow(plan, *pid));
                let _ = upgrade::spawn_launch_check(&check_paths).join();
                if let Some((watch, exited)) = followed {
                    // Portable: this process stays until the client is gone, to take back the
                    // folder the client made on the PC (M9).
                    if let Some(g) = dir_guard
                        && exited.join().is_ok_and(|e| e.is_ok())
                    {
                        end_phoenix_dir(g);
                    }
                    if let Some(watch) = watch {
                        watch.wait();
                    }
                }
                return r.map(drop);
            }
            // Phoenix on the proxy trusts only the OS store: with PhoeCord's CA not in it, every
            // connection fails and the client never gets past its start. Say so instead.
            if let ClientStart::Injected(s) = &start {
                let ca_pem = paths.data.join("ca.pem");
                // A CA that is missing or half written is made now, so the check sees the new one.
                if !portable {
                    ca::Authority::load_or_create(&paths.data)?;
                }
                // Portable: trusted below, once this launch owns the proxy, and only for it. A Linux
                // Phoenix that got the CA in a file of its own needs no store.
                if !portable
                    && !trusts_by_file(s)
                    && phoecord_installer::ca::is_untrusted(
                        &phoecord_installer::system::RealSystem,
                        &ca_pem,
                    )
                {
                    anyhow::bail!(tf(
                        l10n,
                        "cli-err-phoenix-ca-untrusted",
                        &[("path", &ca_pem.display().to_string())],
                    ));
                }
                ca_known_trusted = true;
            }
            timing::step("PhoeCord CA trust check");
            Some(start)
        }
        None => None,
    };
    // Safe mode: this process runs no plugin, and serves nobody else.
    let plan = launch.as_ref().and_then(|l| l.start.get());
    let safe = plan.is_some_and(safe_start::Plan::is_safe);
    let listen = match plan.and_then(|p| p.listen.clone()) {
        Some(own) if safe => {
            if let Some(plan) = plan {
                plan.enter();
            }
            cfg.held = true;
            own
        }
        _ => listen,
    };
    if client_start.is_some() {
        let occupant = phoecord_installer::launch::probe_proxy(&listen);
        timing::step("proxy probe");
        match occupant {
            Occupant::PhoeCord(version) => {
                if let Some(start) = client_start.take() {
                    if dry_run {
                        tracing::info!(
                            "dry run: a proxy {version} runs; the client would start now"
                        );
                        return Ok(());
                    }
                    if let Some(plan) = plan {
                        plan.begin();
                    }
                    let r = reuse_proxy(start, &listen, &version, l10n);
                    timing::step("client started (proxy reused)");
                    upgrade::splash_done(&check_paths);
                    let pid = r.as_ref().ok().copied().flatten();
                    let watch = pid.and_then(|pid| follow(plan, pid).0);
                    // The client is up: only now look for a newer PhoeCord, then exit once it is
                    // known how the start went.
                    let _ = upgrade::spawn_launch_check(&check_paths).join();
                    if let Some(watch) = watch {
                        watch.wait();
                    }
                    return r.map(drop);
                }
            }
            Occupant::Other => {
                anyhow::bail!(tf(l10n, "cli-err-port-taken", &[("listen", &listen)]))
            }
            Occupant::Nobody => {}
        }
    }
    let paths_data = paths.data.clone();
    // Portable: the PC's one PhoeCord CA, never one of this folder's own.
    let ca_dir = ca_dir(&paths)?;
    let proxy = Proxy::with_ca_dir(paths, cfg, chain(), false, &ca_dir)?;
    timing::step("proxy: plugin chain built");
    // A safe start's proxy leaves the token to the one on the usual port.
    if !safe {
        proxy.publish_dev_token()?;
    }
    proxy.shared.set_language_flag(lang_flag);
    phoecord_plugins::register_strings(&proxy.shared.strings);
    // On the proxy transport the client's menus run plugins here, so this process opens links,
    // writes the clipboard, saves files and plays videos for them (a text the clipboard does not
    // take is shown as a notification).
    phoecord_loader::shell::register_outside();
    if !ca_known_trusted && let Some(w) = ca_warning(&proxy.ca.ca_pem_path, l10n) {
        eprintln!("{w}");
    }
    timing::step("proxy: token, strings, CA warning");
    // WASM plugin packages in `<data>/plugins/<id>/`: loaded now, and again on every folder scan.
    match WasmRuntime::shared() {
        Ok(rt) => proxy.watch_packages(
            PackageSet::new(rt, proxy.paths.data.join("plugins"))
                .with_strings(proxy.shared.strings.clone()),
        ),
        Err(e) => tracing::warn!("WASM plugins are off: {e}"),
    }
    timing::step("proxy: WASM runtime and packages");
    proxy.spawn_reloader();
    // VoiceMessages runs in this process, so it records here; the device opens only for a take.
    #[cfg(windows)]
    phoecord_proxy::voice_record::lend(&proxy, phoecord_loader::microphone::WaveIn::new);
    // The loader inside the client reports here (Windows only; elsewhere this does nothing).
    // Its message-menu hook (2.3.5) lists and runs plugin entries through this proxy's chain.
    phoecord_proxy::ipc::set_ui(proxy.clone());
    phoecord_proxy::ipc::spawn(proxy.paths.config.clone());
    let listener = server::bind(&listen)
        .await
        .with_context(|| tf(l10n, "cli-err-listen", &[("listen", &listen)]))?;
    timing::step("proxy: listener bound");
    // Portable: say where this folder's proxy listens, so a second launch from it reuses it.
    let _portable_record = if portable && client_start.is_some() && !safe {
        let port = listener.local_addr()?.port();
        match portable_proxy::Published::write(&paths_data, port) {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!("portable: cannot record the proxy port: {e:#}");
                None
            }
        }
    } else {
        None
    };
    tracing::info!(
        "{}",
        tf(
            l10n,
            "cli-listening",
            &[
                ("listen", &listen),
                ("plugins", &proxy.chain.enabled_ids().join(", "))
            ]
        )
    );
    let mut server = tokio::spawn(server::serve(proxy.clone(), listener));
    if dry_run {
        tracing::info!("dry run: the proxy listens; the client would start now");
        return Ok(());
    }

    if let Some(ClientStart::Injected(s)) = &client_start {
        // Portable: this launch owns the proxy, so the PC's one CA is trusted now (once per PC,
        // kept; no prompt when it is trusted already). Then the CA an older portable PhoeCord made
        // in this folder leaves Trusted Root (that one only, by thumbprint).
        if portable {
            tracing::info!(
                "portable: checking that Windows trusts the PhoeCord certificate {} (if not, Windows \
                 asks once: answer Yes; waits {} s at most)",
                proxy.ca.ca_pem_path.display(),
                phoecord_proxy::trust::PROMPT_LIMIT.as_secs()
            );
            let added = portable_ca::ensure_trusted(
                portable,
                &portable_ca::RealStore,
                &proxy.paths.data,
                &proxy.ca.ca_pem_path,
            )
            .context("trusting the proxy certificate")?;
            if added {
                tracing::info!("portable: the proxy certificate is trusted now and stays trusted");
            }
            match portable_ca::retire_legacy(
                portable,
                &portable_ca::RealStore,
                &proxy.paths.data,
                &proxy.ca.ca_pem_path,
                &portable_ca::Places::system(),
            ) {
                Ok(portable_ca::Legacy::None) => {}
                Ok(portable_ca::Legacy::Removed) => tracing::info!(
                    "portable: removed this folder's old certificate from Windows (the PC's one stays)"
                ),
                Ok(portable_ca::Legacy::Deleted) => {
                    tracing::info!("portable: deleted this folder's old, untrusted certificate")
                }
                Err(e) => tracing::warn!("portable: {e:#}; trying again on the next start"),
            }
        }
        let mut _dir_guard = begin_phoenix_dir(portable, &proxy.paths);
        tracing::info!(
            "portable: starting {} (loader {})",
            s.exe.display(),
            s.dll.display()
        );
        if let Some(plan) = plan {
            plan.begin();
        }
        let pid = start_injected(s, l10n)?;
        let watch = plan.map(|p| p.watch(pid));
        tracing::info!("portable: the client started as process {pid}; waiting for it");
        if portable {
            // A client that runs but never talks to the proxy is the "nothing shows" case: say so.
            tokio::spawn(async {
                let mut waited = 0u64;
                for next in [30u64, 90, 300] {
                    tokio::time::sleep(Duration::from_secs(next - waited)).await;
                    waited = next;
                    let n =
                        phoecord_proxy::server::ACCEPTED.load(std::sync::atomic::Ordering::Relaxed);
                    if n == 0 {
                        tracing::warn!(
                            "portable: {waited} s after the start the client has not connected to the proxy yet (see loader.log in data\\local)"
                        );
                    } else {
                        tracing::info!(
                            "portable: {waited} s after the start: {n} connections served"
                        );
                        break;
                    }
                }
            });
        }
        timing::step("client started (own proxy)");
        upgrade::splash_done(&check_paths);
        drop(upgrade::spawn_launch_check(&check_paths));
        let started = Instant::now();
        // This proxy serves the Phoenix it started: it stops when that Phoenix ends, however it
        // ends (closed, crashed, killed in Task Manager), like a launch of an Electron client.
        let exited = tokio::task::spawn_blocking(move || wait_exit(pid));
        tokio::select! {
            r = &mut server => return r?,
            _ = interrupted() => return Ok(()),
            w = exited => match w.map_err(anyhow::Error::from).and_then(|r| r).inspect(|code| {
                if let Some(watch) = watch {
                    watch.ended(*code);
                }
            }) {
                Ok(code) if started.elapsed() >= Duration::from_secs(15) => {
                    tracing::info!(
                        "{}",
                        tf(l10n, "cli-client-exited", &[("status", &format!("exit code: {code}"))])
                    );
                    if serve_others(&proxy, &mut server, cfg!(windows).then_some(pid)).await?
                        && let Some(g) = _dir_guard.take()
                    {
                        end_phoenix_dir(g);
                    }
                    return Ok(());
                }
                // Exited at once: handed over to a Phoenix that was already running.
                Ok(code) => tracing::info!(
                    "{}",
                    tf(l10n, "cli-launcher-exited", &[("status", &format!("exit code: {code}"))])
                ),
                Err(e) => tracing::warn!("cannot follow Discord Phoenix: {e:#}"),
            },
        }
        // The process we started handed over to another Discord of the same folder: serve while
        // any process of that folder runs, then end like a normal exit (cleanup included).
        let dir = s.exe.parent().map(std::path::Path::to_path_buf);
        tokio::select! {
            r = &mut server => r??,
            _ = interrupted() => {}
            () = watch_dir(dir) => {
                tracing::info!("no Discord of the launched folder is left; stopping");
                if serve_others(&proxy, &mut server, None).await?
                    && let Some(g) = _dir_guard.take()
                {
                    end_phoenix_dir(g);
                }
            }
        }
        return Ok(());
    }
    if let Some(ClientStart::Command(cmd)) = client_start {
        tracing::info!(
            "{}",
            tf(
                l10n,
                "cli-starting",
                &[("program", &format!("{:?}", cmd.get_program()))]
            )
        );
        let started = Instant::now();
        let dir = std::path::Path::new(cmd.get_program())
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(std::path::Path::to_path_buf);
        let mut child = tokio::process::Command::from(cmd)
            .spawn()
            .with_context(|| l10n.t("cli-err-start-discord"))?;
        timing::step("client started (own proxy)");
        upgrade::splash_done(&check_paths);
        drop(upgrade::spawn_launch_check(&check_paths));
        tokio::select! {
            status = child.wait() => {
                let status = status?.to_string();
                // Launchers (Update.exe, flatpak) hand off and exit at once: keep serving then.
                if started.elapsed() < Duration::from_secs(15) {
                    tracing::info!("{}", tf(l10n, "cli-launcher-exited", &[("status", &status)]));
                    tokio::select! {
                        r = &mut server => r??,
                        _ = interrupted() => {}
                        () = watch_dir(dir) => {
                            tracing::info!("no Discord of the launched folder is left; stopping");
                            serve_others(&proxy, &mut server, None).await?;
                        }
                    }
                } else {
                    tracing::info!("{}", tf(l10n, "cli-client-exited", &[("status", &status)]));
                    serve_others(&proxy, &mut server, None).await?;
                }
            }
            _ = interrupted() => {}
        }
        return Ok(());
    }
    tokio::select! {
        r = server => r??,
        _ = interrupted() => {}
    }
    Ok(())
}

/// The client of this launch is gone: serves on while another Discord that a later launch started
/// through this proxy ([`reuse_proxy`]) is connected. `true` when nobody is left (at once with no
/// other client), `false` when it was interrupted before. `own` is the client's process, where that
/// is surely the one the loader is in (on Linux it may be a wrapper's).
async fn serve_others(
    proxy: &Proxy,
    server: &mut tokio::task::JoinHandle<Result<()>>,
    own: Option<u32>,
) -> Result<bool> {
    use phoecord_proxy::ipc;
    let loaders = || own.map_or_else(ipc::loader_connections, ipc::loader_connections_beside);
    tokio::select! {
        r = server => r?.map(|()| false),
        _ = interrupted() => Ok(false),
        () = client_watch::others_gone(|| proxy.gateways_open(), loaders, own.is_some()) => Ok(true),
    }
}

/// Whether `start` hands the client PhoeCord's CA in a file ([`linux_trust`]), so no store of the
/// system has to hold it.
fn trusts_by_file(start: &phoecord_installer::phoenix::Injected) -> bool {
    cfg!(target_os = "linux") && start.env.iter().any(|(name, _)| name == "SSL_CERT_FILE")
}

/// Resolves when no process of the launched client folder is left (see [`client_watch`]); never
/// when the folder is unknown or the process list cannot be read.
async fn watch_dir(dir: Option<std::path::PathBuf>) {
    match dir {
        Some(d) => client_watch::gone(d).await,
        None => std::future::pending::<()>().await,
    }
}

/// `--after-exit`: returns once the client that asked for the restart is gone. One that is
/// already gone cannot be waited for, which is the same thing. Then it waits, at most
/// [`AFTER_EXIT_GRACE`], for the proxy of the old launch to stop (it ends with its client): a
/// restart that probed it too early would reuse a proxy that is about to exit. It used to sleep
/// 2 s here whatever happened; now it goes on the moment the port is free.
fn wait_for_old_client(pid: u32, listen: &str) {
    if let Err(e) = wait_exit(pid) {
        tracing::debug!("not waiting for process {pid}: {e:#}");
    }
    timing::step("restart: old client gone");
    let waited = poll_until(AFTER_EXIT_GRACE, Duration::from_millis(50), || {
        phoecord_installer::launch::probe_proxy(listen) == Occupant::Nobody
    });
    tracing::info!(
        "restart: {} after {} ms",
        if waited.0 {
            "the old proxy is gone"
        } else {
            "a proxy still answers (a persistent one), the restart goes on"
        },
        waited.1.as_millis()
    );
}

/// Portable (M9): notes whether the PC's `%LOCALAPPDATA%\DiscordPhoenix` exists before the client
/// starts; `Some` only when it does not and the client may create it.
fn begin_phoenix_dir(portable: bool, paths: &Paths) -> Option<portable_phoenix_dir::Guard> {
    let real = portable_phoenix_dir::real_dir()?;
    match portable_phoenix_dir::Guard::begin(portable, &real, &paths.data) {
        Ok(g) => g,
        Err(e) => {
            tracing::warn!("portable: cannot watch {}: {e:#}", real.display());
            None
        }
    }
}

/// The client is gone: delete the folder it made (M9).
fn end_phoenix_dir(guard: portable_phoenix_dir::Guard) {
    match guard.end() {
        Ok(true) => {
            tracing::info!("portable: removed %LOCALAPPDATA%\\DiscordPhoenix the client created")
        }
        Ok(false) => {}
        Err(e) => tracing::warn!("portable: could not remove DiscordPhoenix: {e:#}"),
    }
}

/// The longest a restart waits for the proxy of the old launch.
const AFTER_EXIT_GRACE: Duration = Duration::from_millis(1500);

/// Calls `done` every `step` until it is true or `limit` has passed. Returns whether it became
/// true, and how long this took. Checks once before waiting at all.
fn poll_until(limit: Duration, step: Duration, mut done: impl FnMut() -> bool) -> (bool, Duration) {
    let start = Instant::now();
    loop {
        if done() {
            return (true, start.elapsed());
        }
        if start.elapsed() >= limit {
            return (false, start.elapsed());
        }
        std::thread::sleep(step);
    }
}

/// Blocks until the Phoenix process `pid` ends: through its handle on Windows, as our child or
/// through `/proc` on Linux.
fn wait_exit(pid: u32) -> Result<u32> {
    #[cfg(unix)]
    return linux_launch::wait_exit(pid);
    #[cfg(not(unix))]
    phoecord_installer::phoenix::wait_exit(pid)
}

/// Ctrl+C. Without a console (started by the installer window) there is no Ctrl+C to wait for and
/// `ctrl_c()` may fail at once: then this never resolves, so the proxy keeps serving instead of
/// exiting the moment it started.
async fn interrupted() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// A PhoeCord proxy already serves `listen` (autostart, another `launch`): only start the client.
/// Returns the client's process id when it runs the loader.
fn reuse_proxy(
    start: ClientStart,
    listen: &str,
    version: &str,
    l10n: &Localizer,
) -> Result<Option<u32>> {
    println!(
        "{}",
        tf(
            l10n,
            "cli-proxy-reused",
            &[("listen", listen), ("version", version)]
        )
    );
    match start {
        ClientStart::Command(mut cmd) => {
            cmd.spawn()
                .with_context(|| l10n.t("cli-err-start-discord"))?;
            Ok(None)
        }
        ClientStart::Injected(s) | ClientStart::InProcess(s) => start_injected(&s, l10n).map(Some),
    }
}

/// Watches the client `pid` for safe mode, and the thread that waits for its end.
fn follow(
    plan: Option<&safe_start::Plan>,
    pid: u32,
) -> (
    Option<safe_start::Watch>,
    std::thread::JoinHandle<Result<u32>>,
) {
    let watch = plan.map(|p| p.watch(pid));
    let ended = watch.as_ref().map(safe_start::Watch::sender);
    let exited = std::thread::spawn(move || {
        let exit = wait_exit(pid);
        if let (Ok(code), Some(ended)) = (&exit, ended) {
            let _ = ended.send(*code);
        }
        exit
    });
    (watch, exited)
}

/// How safe mode sees the start of `client`, for a start with every hook. Said in the launch's
/// output, and kept in `l`.
fn plan_start(
    l: &Launch,
    cfg: &Config,
    client: &phoecord_installer::discover::Client,
    paths: &Paths,
    l10n: &Localizer,
) -> Result<safe_start::Plan> {
    use phoecord_loader::safe_mode::Why;
    let plan = safe_start::Plan::make(paths, cfg, client, l.safe)?;
    match plan.why {
        Some(Why::Asked) => println!("{}", l10n.t("cli-safe-asked")),
        Some(Why::Failed) => println!("{}", l10n.t("cli-safe-failed")),
        None => {}
    }
    Ok(l.start.get_or_init(|| plan).clone())
}

/// How `launch` starts the client. On macOS every start is a `Command` until the loader goes in
/// (P.89).
#[cfg_attr(target_os = "macos", allow(dead_code))]
enum ClientStart {
    /// A plain process (Electron clients, an explicit command, Phoenix without the loader).
    Command(std::process::Command),
    /// Phoenix on the proxy transport, with the loader injected for the UI.
    Injected(phoecord_installer::phoenix::Injected),
    /// Phoenix in-process: the loader runs the plugin chain and no proxy is started.
    InProcess(phoecord_installer::phoenix::Injected),
}

/// The client `launch` starts and, for Desktop Phoenix, the transport it gets (2.2.8). In portable
/// mode (`phoecord_core::portable`) every start also gets the portable folders in its environment.
fn client_start(
    l: &Launch,
    cfg: &Config,
    paths: &Paths,
    listen: &str,
    l10n: &Localizer,
) -> Result<ClientStart> {
    let mut start = client_start_for(l, cfg, paths, listen, l10n)?;
    if let Some(portable) = phoecord_core::portable::current() {
        add_env(&mut start, portable_env(portable, paths));
    }
    Ok(start)
}

/// The variables a portable start gets (`Portable::child_env`, and the PC's own values of what it
/// replaces, `Portable::pc_env`), and the folders they name, made.
fn portable_env(
    portable: &phoecord_core::portable::Portable,
    paths: &Paths,
) -> Vec<(String, String)> {
    if let Err(e) = portable.create_dirs() {
        tracing::warn!("portable: cannot create the data folders: {e}");
    }
    let mut vars = portable.child_env(&paths.config, &paths.data);
    vars.extend(portable.pc_env(|name| std::env::var(name).ok()));
    for (name, value) in &vars {
        println!("portable: client gets {name}={value}");
    }
    vars
}

/// Sets `vars` over the environment `start` runs with.
fn add_env(start: &mut ClientStart, vars: Vec<(String, String)>) {
    match start {
        ClientStart::Injected(s) | ClientStart::InProcess(s) => s.env.extend(vars),
        ClientStart::Command(cmd) => {
            cmd.envs(vars);
        }
    }
}

fn client_start_for(
    l: &Launch,
    cfg: &Config,
    paths: &Paths,
    listen: &str,
    l10n: &Localizer,
) -> Result<ClientStart> {
    use phoecord_installer::Channel;
    use phoecord_installer::discover::is_early_access;
    use phoecord_installer::launch::choose_in;
    let clients = phoecord_installer::discover::discover_with(&cfg.clients);
    // `--client` and `--build` are Phoenix's: without a channel they still mean Phoenix, not
    // the Phoenix ordinary Discord was switched to (which runs only its own build).
    let is_phoenix = l.command.is_empty()
        && (l.channel == Some(Channel::Phoenix)
            || (l.channel.is_none() && (l.client.is_some() || l.build.is_some())));
    // Ordinary Discord switched to Phoenix in its settings: its own shortcut starts Phoenix, and
    // so does PhoeCord, never Electron behind the user's back.
    let switched = (!is_phoenix && l.command.is_empty())
        .then(|| phoecord_installer::launch::choose(&clients, l.channel).ok())
        .flatten()
        .and_then(|c| early_access::stable_runs_phoenix(&c, l10n));
    if !is_phoenix && switched.is_none() {
        // Only Phoenix has another transport; `auto` and `proxy` are what every other client gets.
        if l.transport == Some(PhoenixTransport::InProcess) {
            anyhow::bail!(l10n.t("cli-err-transport-phoenix-only"));
        }
        if let Some(release) = l.release.filter(|_| l.command.is_empty()) {
            let name = release.name();
            eprintln!(
                "{}",
                tf(
                    l10n,
                    "cli-phoenix-release-phoenix-only",
                    &[("release", name)]
                )
            );
        }
        return Ok(ClientStart::Command(phoecord_installer::launch::command(
            &l.command, l.channel, &clients, listen,
        )?));
    }
    let want = Some(Channel::Phoenix);
    // An explicit folder or build is started exactly, or not at all (2.4.32: `--build` of a
    // Canary kept beside PhoeCord's install started the early-access Stable instead).
    let requested = if is_phoenix {
        phoecord_installer::launch::phoenix_requested(
            &clients,
            l.client.as_deref(),
            l.build.as_deref(),
        )?
    } else {
        None
    };
    let build = requested
        .as_ref()
        .map_or(l.build.clone(), |r| r.build.clone());
    let mut client = match (switched, requested) {
        (Some(c), _) => c,
        (None, Some(r)) => r.client,
        (None, None) => choose_in(&clients, want, l.restart_client.as_deref())?,
    };
    if is_early_access(&client) {
        let start = early_access_start(l, cfg, &client, listen, paths, l10n)?;
        return Ok(keep_picked(start, l, &client.root));
    }
    if apply_staged_build(&paths.data, &client.root, l10n) {
        // The executable may have a new name or version: find it again.
        let clients = phoecord_installer::discover::discover_with(&cfg.clients);
        client = choose_in(&clients, want, Some(&client.root))?;
    }
    let migrated = phoenix_release::migrate(cfg, &client, paths, l10n);
    let cfg = migrated.as_ref().unwrap_or(cfg);
    let installed = client.clone();
    let picked = phoenix_release::pick_build(l, build.as_deref(), cfg, &mut client, paths, l10n);
    restore_moved_data(&client, l10n);
    let asked = l.gate_only.or(picked.gate_only.then_some(true));
    let start = phoenix_start(l, asked, cfg, &client, listen, paths, l10n)?;
    let start = with_build_env(start, &picked.build, cfg, &installed, &client);
    Ok(keep_picked(start, l, &installed.root))
}

/// Tells a client picked by its folder which folder that was ([`ENV_CLIENT`]), so its restart
/// starts it again.
fn keep_picked(mut start: ClientStart, l: &Launch, root: &Path) -> ClientStart {
    if l.client.is_some() || l.restart_client.is_some() {
        let var = (ENV_CLIENT.to_string(), root.display().to_string());
        add_env(&mut start, vec![var]);
    }
    start
}

/// The early-access Phoenix that ordinary Discord installs (`Discord\phoenix-x.y.z`), started in
/// place: Discord, not PhoeCord, decides which build is there, so nothing is applied, downloaded
/// or kept beside it, and its data stays Discord's own (`Discord\phoenix`). The loader is always
/// injected at start (a `version.dll` beside the exe is never loaded by Phoenix); the build gets
/// the access gate only when it does not pass `phoecord check` (`[phoenix] gate_only = auto`).
fn early_access_start(
    l: &Launch,
    cfg: &Config,
    client: &phoecord_installer::discover::Client,
    listen: &str,
    paths: &Paths,
    l10n: &Localizer,
) -> Result<ClientStart> {
    // Phoenix's own boot guard would hand a start over to Electron after a few killed runs
    // (`early_access::reset_boot_attempts`): a start through PhoeCord resets it first.
    if let Some(discord_dir) = client.root.parent() {
        let data = phoecord_installer::discover::early_access_data(discord_dir);
        if let Some(was) = phoecord_installer::early_access::reset_boot_attempts(&data) {
            tracing::info!(
                "Discord Phoenix: its boot count was {was} (runs that did not end cleanly); reset so it does not fall back to the ordinary Discord"
            );
        }
    }
    phoenix_release::say_not_followed(l, client, l10n);
    phoenix_start(l, l.gate_only, cfg, client, listen, paths, l10n)
}

/// Tells the started client which build it is, so Phoenix's restart starts it again, and gives a
/// build kept beside the installed one its own data folder unless `[phoenix] share_data` is on.
fn with_build_env(
    mut start: ClientStart,
    build: &Option<String>,
    cfg: &Config,
    installed: &phoecord_installer::discover::Client,
    client: &phoecord_installer::discover::Client,
) -> ClientStart {
    let kept = build
        .as_ref()
        .and_then(|_| phoenix_release::data_dir(cfg, installed, client));
    // Portable mode: a build that shares the installed one's data (every build, in the usual
    // case) keeps it in `<root>\data\phoenix`, never in the PC's `%APPDATA%` / `%LOCALAPPDATA%`.
    let portable_data = phoecord_core::portable::current().map(|p| p.phoenix_data());
    let data = kept.or(portable_data);
    let vars = build_env(build.as_deref(), data.as_deref());
    // Said in the launch log, so a run shows what the client was given and why.
    if data.is_some() {
        for (var, value) in vars.iter().filter(|(v, _)| v.starts_with("LIBDISCORD_")) {
            println!("Discord Phoenix: {var}={value}");
        }
    } else if let Some(build) = build {
        println!("Discord Phoenix: build {build} uses the installed build's data");
    }
    add_env(&mut start, vars);
    start
}

/// The variables a Phoenix start gets for its build (2.4.30): which build it is, and for a build
/// kept beside the installed one with its own `data` folder, where that is.
fn build_env(build: Option<&str>, data: Option<&Path>) -> Vec<(String, String)> {
    let mut vars = vec![(
        phoecord_loader::choice::ENV_BUILD.to_string(),
        build.unwrap_or("installed").to_string(),
    )];
    if let Some(data) = data {
        for (var, dir) in [
            ("LIBDISCORD_DATA_DIR", "local"),
            ("LIBDISCORD_ROAMING_DIR", "roaming"),
        ] {
            vars.push((var.to_string(), data.join(dir).display().to_string()));
        }
    }
    vars
}

/// The transport asked for; the bypass (`docs/BYPASS.md`) lives in the proxy, so with it on `auto`
/// is the proxy, and a forced in-process says what is missing.
fn launch_transport(l: &Launch, cfg: &Config) -> PhoenixTransport {
    let transport = cfg.launch_transport(l.transport);
    if cfg.bypass.may_go_light() {
        match transport {
            PhoenixTransport::InProcess => tracing::warn!(
                "[bypass] is on but does nothing on this start: the in-process transport was asked for, and the bypass needs the proxy"
            ),
            _ => tracing::info!("[bypass] is on: Discord goes through the proxy"),
        }
    }
    transport
}

/// `phoecord warm-client` ([`phoecord_installer::warm`]).
fn warm_client(paths: &Paths, exes: Vec<std::path::PathBuf>) -> phoecord_installer::warm::Outcome {
    use phoecord_installer::{update, warm};
    if !exes.is_empty() {
        return warm::warm(&exes);
    }
    let outcome = warm::warm(&warmable(paths));
    warm::finish(&paths.data.join(update::DIR), outcome);
    outcome
}

/// The client exes the next start may open; none on a system where nothing is read ahead.
fn warmable(paths: &Paths) -> Vec<std::path::PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let clients = Config::load(&paths.config).map_or_else(|_| Vec::new(), |c| c.clients);
    phoecord_installer::warm::clients(
        &phoecord_installer::discover::discover_with(&clients),
        &phoecord_loader::check::recent_exes(),
    )
}

/// The start of the Phoenix in `client`: gate-only, or the transport [`phoenix::choose`] picks.
#[cfg(not(unix))]
fn phoenix_start(
    l: &Launch,
    asked: Option<bool>,
    cfg: &Config,
    client: &phoecord_installer::discover::Client,
    listen: &str,
    paths: &Paths,
    l10n: &Localizer,
) -> Result<ClientStart> {
    use phoecord_installer::phoenix;
    // The first start after a Discord update reads the exe for seconds (the gate-only check, the
    // structural read, the transport plan): if getting the client ready takes long, the splash
    // says so. Disarmed once the transport is chosen.
    let slow_start = SlowStartSplash::arm(paths, l10n);
    let env = phoecord_installer::system::Env::system()?;
    let loader = phoecord_installer::loader::default_source(&env);
    let signatures = cfg!(windows)
        .then(phoecord_core::portable::local_app_data)
        .and_then(phoecord_loader::signatures::default_dir);
    if let Some(start) =
        gate_only_start(l, asked, cfg, client, &loader, signatures.as_deref(), l10n)?
    {
        if l.safe {
            println!("{}", l10n.t("cli-safe-gate-only"));
        }
        return Ok(start);
    }
    // A build without a signature table (Discord 2.0.x): locate now, so the loader's early hooks
    // find the cached result on this start.
    if let Some(ready) = phoenix::gate_only::warm_structural(&client.exe, signatures.as_deref()) {
        println!(
            "{}",
            l10n.t(if ready {
                "cli-phoenix-structural-ready"
            } else {
                "cli-phoenix-structural-partial"
            })
        );
    }
    let cache = paths.data.join(phoenix::CACHE_FILE);
    let inputs = phoenix::Inputs {
        os: env.os,
        requested: launch_transport(l, cfg),
        exe: &client.exe,
        loader: &loader,
        signatures: signatures.as_deref(),
        cache: &cache,
    };
    let choice = phoenix::choose(&inputs, &mut phoenix::DiskProbe::default())
        .map_err(|e| anyhow::anyhow!(unavailable_line(l10n, &e)))?;
    drop(slow_start);
    println!("{}", choice_line(l10n, &choice));
    if let Some(e) = &choice.cache_error {
        eprintln!("{}", tf(l10n, "cli-phoenix-cache-failed", &[("why", e)]));
    }
    let in_process = choice.mode == phoecord_loader::choice::Mode::InProcess;
    // Without the loader there are no client patches to turn off and nobody to tell the user.
    let plan = match &choice.loader {
        Some(_) => Some(plan_start(l, cfg, client, paths, l10n)?),
        None => None,
    };
    let listen = plan
        .as_ref()
        .and_then(|p| p.listen.as_deref())
        .unwrap_or(listen);
    let proxy = (!in_process).then_some(listen);
    let also = if l.also_inject.is_empty() {
        &cfg.phoenix.also_inject
    } else {
        &l.also_inject
    };
    // A wrong path must stop the launch, not start Phoenix without the mod the user counts on.
    if let Some(missing) = also.iter().find(|p| !p.is_file()) {
        anyhow::bail!(tf(
            l10n,
            "cli-err-also-inject-missing",
            &[("path", &missing.display().to_string())]
        ));
    }
    let mut start = phoenix::injected(client, &choice, proxy, &cache, also);
    if let (Some(start), Some(plan)) = (&mut start, &plan) {
        start.env.push(plan.env());
    }
    Ok(match (start, in_process) {
        (Some(s), true) => ClientStart::InProcess(s),
        (Some(s), false) => ClientStart::Injected(s),
        (None, _) => {
            ClientStart::Command(phoecord_installer::launch::client_command(client, listen))
        }
    })
}

/// The start of the Phoenix in `client` on Linux (3.4.3): the loader preloaded with the transport
/// [`linux_launch::mode`] picks, gate-only when asked, a plain proxy start without the loader.
#[cfg(unix)]
fn phoenix_start(
    l: &Launch,
    asked: Option<bool>,
    cfg: &Config,
    client: &phoecord_installer::discover::Client,
    listen: &str,
    paths: &Paths,
    l10n: &Localizer,
) -> Result<ClientStart> {
    use phoecord_proxy::config::GateOnly;
    // macOS: with PhoeCord's CA not trusted in the keychain every connection would fail, so nothing
    // starts (no CA yet: the proxy would make one now, and macOS would not trust it either).
    #[cfg(target_os = "macos")]
    {
        let ca_pem = paths.data.join("ca.pem");
        if !ca_pem.is_file()
            || phoecord_installer::ca::is_untrusted(
                &phoecord_installer::system::RealSystem,
                &ca_pem,
            )
        {
            anyhow::bail!(tf(
                l10n,
                "cli-err-phoenix-mac-ca-untrusted",
                &[("path", &ca_pem.display().to_string())],
            ));
        }
    }
    let env = phoecord_installer::system::Env::system()?;
    let loader = phoecord_installer::loader::default_source(&env);
    let has_loader = loader.is_file();
    let also = if l.also_inject.is_empty() {
        &cfg.phoenix.also_inject
    } else {
        &l.also_inject
    };
    if let Some(missing) = also.iter().find(|p| !p.is_file()) {
        anyhow::bail!(tf(
            l10n,
            "cli-err-also-inject-missing",
            &[("path", &missing.display().to_string())]
        ));
    }
    // Linux Phoenix has no access screen to pass: gate-only does not apply, every start is full.
    let gate_only = asked == Some(true)
        || phoecord_loader::choice::gate_only_from_env()
        || cfg.phoenix.gate_only == GateOnly::On;
    if gate_only {
        println!("{}", l10n.t(unix_key("no-gate")));
    }
    let requested = launch_transport(l, cfg);
    let Some(mode) = linux_launch::mode(requested, has_loader) else {
        anyhow::bail!(tf(
            l10n,
            "cli-err-in-process-no-loader",
            &[("path", &loader.display().to_string())]
        ));
    };
    if !has_loader {
        println!(
            "{}",
            tf(
                l10n,
                unix_key("no-loader"),
                &[("path", &loader.display().to_string())]
            )
        );
        #[allow(unused_mut)]
        let mut cmd = phoecord_installer::launch::client_command(client, listen);
        // A Flatpak's sandbox does not see the file.
        #[cfg(target_os = "linux")]
        if client.source == phoecord_installer::discover::Source::Native
            && let Some((name, file)) = linux_trust(paths)
        {
            cmd.env(name, file);
        }
        return Ok(ClientStart::Command(cmd));
    }
    let plan = plan_start(l, cfg, client, paths, l10n)?;
    let listen = plan.listen.as_deref().unwrap_or(listen);
    #[cfg(target_os = "linux")]
    warm_linux_locators(client, paths, l10n);
    // macOS (P.89): Discord's own Phoenix keeps the hardened runtime, which ignores
    // `DYLD_INSERT_LIBRARIES`; the loader goes into PhoeCord's re-signed copy of it.
    #[cfg(target_os = "macos")]
    let copied;
    #[cfg(target_os = "macos")]
    let client = {
        match phoecord_installer::mac_copy::ensure(&paths.data, &client.exe) {
            Ok(exe) => {
                println!(
                    "{}",
                    tf(
                        l10n,
                        "cli-phoenix-mac-copy",
                        &[("path", &exe.display().to_string())]
                    )
                );
                copied = phoecord_installer::discover::Client {
                    exe,
                    ..client.clone()
                };
                &copied
            }
            Err(e) => {
                eprintln!(
                    "{}",
                    tf(
                        l10n,
                        "cli-phoenix-mac-copy-failed",
                        &[("why", &format!("{e:#}"))]
                    )
                );
                return Ok(ClientStart::Command(
                    phoecord_installer::launch::client_command(client, listen),
                ));
            }
        }
    };
    // The copy's locators run here, before it starts, when this build has no cached result: the
    // loader would otherwise take seconds after Discord's window is up, and Discord's "No Access"
    // screen shows until then.
    #[cfg(target_os = "macos")]
    warm_mac_locators(client, paths, l10n);
    let in_process = mode == phoecord_loader::choice::Mode::InProcess;
    println!(
        "{}",
        l10n.t(unix_key(if in_process { "in-process" } else { "proxy" }))
    );
    let cache = paths.data.join(phoecord_installer::phoenix::CACHE_FILE);
    let proxy = (!in_process).then_some(listen);
    #[cfg(target_os = "linux")]
    let loader = linux_launch::preloadable(&loader, &paths.data);
    let mut start = linux_launch::full(client, mode, &loader, proxy, &cache, also)
        .context("no loader to preload")?;
    start.env.push(plan.env());
    #[cfg(target_os = "linux")]
    if !in_process {
        start.env.extend(linux_trust(paths));
    }
    Ok(if in_process {
        ClientStart::InProcess(start)
    } else {
        ClientStart::Injected(start)
    })
}

/// The variable that makes a Linux Phoenix trust PhoeCord's CA
/// ([`phoecord_proxy::trust::client_bundle`]); `None`, with a line about it, when the file cannot
/// be made: then the CA has to be in the system's store.
#[cfg(target_os = "linux")]
fn linux_trust(paths: &Paths) -> Option<(String, String)> {
    use phoecord_proxy::trust;
    let made = ca::Authority::load_or_create(&paths.data).and_then(|ca| {
        let current = std::env::var_os(linux_launch::CERT_FILE_VAR).map(std::path::PathBuf::from);
        trust::client_bundle(
            &ca.ca_pem_path,
            &paths.data,
            current.as_deref(),
            &trust::SYSTEM_BUNDLES.map(Path::new),
        )
    });
    match made {
        Ok(file) => Some((
            linux_launch::CERT_FILE_VAR.to_string(),
            file.display().to_string(),
        )),
        Err(e) => {
            tracing::warn!("Discord Phoenix trusts the system's certificates only: {e:#}");
            None
        }
    }
}

/// The message id of a Linux or macOS Phoenix start: `cli-phoenix-linux-<what>` or
/// `cli-phoenix-mac-<what>`.
#[cfg(unix)]
fn unix_key(what: &str) -> &'static str {
    let mac = cfg!(target_os = "macos");
    match (what, mac) {
        ("no-gate", false) => "cli-phoenix-linux-no-gate",
        ("no-gate", true) => "cli-phoenix-mac-no-gate",
        ("no-loader", false) => "cli-phoenix-linux-no-loader",
        ("no-loader", true) => "cli-phoenix-mac-no-loader",
        ("in-process", false) => "cli-phoenix-linux-in-process",
        ("in-process", true) => "cli-phoenix-mac-in-process",
        (_, false) => "cli-phoenix-linux-proxy",
        (_, true) => "cli-phoenix-mac-proxy",
    }
}

/// Runs the structural locators on the client's ELF before it starts, when this build has no
/// cached result yet, so the loader's constructor finds its targets (as `warm_structural` does on
/// Windows). Seconds the first time; a failure is a line and the start goes on.
#[cfg(target_os = "linux")]
fn warm_linux_locators(
    client: &phoecord_installer::discover::Client,
    paths: &Paths,
    l10n: &Localizer,
) {
    #[cfg(target_arch = "x86_64")]
    {
        use phoecord_loader::linux::locate;
        let Some(elf) = locate::elf_exe(&client.exe, &client.root) else {
            return;
        };
        let cache = locate::cache_path(&paths.data);
        match locate::cached_or_located(Some(&cache), &elf) {
            Ok((_, targets, _)) => println!(
                "{}",
                l10n.t(if targets.core_found() {
                    "cli-phoenix-structural-ready"
                } else {
                    "cli-phoenix-structural-partial"
                })
            ),
            Err(why) => eprintln!(
                "{}",
                tf(l10n, "cli-phoenix-linux-locate-failed", &[("why", &why)])
            ),
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (client, paths, l10n);
}

/// Runs the structural locators on the macOS Phoenix copy before it starts, when this build has no
/// cached result yet, so the loader's worker finds its targets at once (as `warm_linux_locators`
/// does on Linux). About ten seconds the first time after an update; a failure is a line and the
/// start goes on.
#[cfg(target_os = "macos")]
fn warm_mac_locators(
    client: &phoecord_installer::discover::Client,
    paths: &Paths,
    l10n: &Localizer,
) {
    use phoecord_loader::macos::locate;
    let cache = paths.data.join(locate::CACHE_FILE);
    // A wait of seconds starts: a small window says so, and closes when the client has started.
    let slow = || first_start_splash(paths, l10n);
    match locate::cached_or_located_with(Some(&cache), &client.exe, slow) {
        Ok((_, targets, _)) => println!(
            "{}",
            l10n.t(if targets.core_found() {
                "cli-phoenix-structural-ready"
            } else {
                "cli-phoenix-structural-partial"
            })
        ),
        Err(why) => eprintln!(
            "{}",
            tf(l10n, "cli-phoenix-mac-locate-failed", &[("why", &why)])
        ),
    }
}

/// The first start after a Discord update: the locators read the client for seconds before it
/// starts, so PhoeCord's splash says it is preparing; it closes when the client has started
/// ([`upgrade::splash_done`]). One window only: an open PhoeCord window shows the splash itself,
/// else a small one opens. A failure is only logged and the start goes on.
#[cfg(target_os = "macos")]
fn first_start_splash(paths: &Paths, l10n: &Localizer) {
    first_start_splash_at(&paths.data, l10n.language());
}

/// [`first_start_splash`] with what it needs owned, for the timer thread of [`SlowStartSplash`].
#[cfg(any(windows, target_os = "macos"))]
fn first_start_splash_at(data: &std::path::Path, lang: &str) {
    use phoecord_installer::update_splash as splash;
    let now = phoecord_installer::update::now();
    let shown = if splash::window_open(data, now) {
        splash::mark_started(data, splash::PREPARING, now)
    } else {
        splash::start(data, &upgrade::window_exe(), splash::PREPARING, lang, now)
    };
    match shown {
        Ok(()) => tracing::info!("first-start splash shown: the client takes a while to prepare"),
        Err(e) => tracing::warn!("no first-start splash: {e:#}"),
    }
}

/// The splash for a slow start, whatever makes it slow (Windows): armed before the client and
/// the transport are chosen, it shows the splash if that takes longer than [`Self::AFTER`] (the
/// structural read, the transport plan or the `.text` hash of a build seen for the first time),
/// and nothing when the caches answer at once. Dropping it disarms the timer; a splash that was
/// shown closes when the client starts ([`upgrade::splash_done`]).
#[cfg(windows)]
struct SlowStartSplash(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(windows)]
impl SlowStartSplash {
    const AFTER: std::time::Duration = std::time::Duration::from_millis(1500);

    fn arm(paths: &Paths, l10n: &Localizer) -> Self {
        use std::sync::atomic::Ordering;
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (flag, data, lang) = (done.clone(), paths.data.clone(), l10n.language().to_owned());
        let spawned = std::thread::Builder::new()
            .name("phoecord-slow-start".into())
            .spawn(move || {
                std::thread::sleep(Self::AFTER);
                if !flag.load(Ordering::Acquire) {
                    first_start_splash_at(&data, &lang);
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("no first-start splash timer: {e}");
        }
        Self(done)
    }
}

#[cfg(windows)]
impl Drop for SlowStartSplash {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Before a Phoenix 0.x build starts, puts back the account files a Discord 2.0.x build moved
/// from `%LOCALAPPDATA%\DiscordPhoenix` to `%APPDATA%\DiscordPhoenix` (2.4.30): without them
/// 0.1.0.2498 starts signed out. A failure is printed and the launch goes on.
fn restore_moved_data(client: &phoecord_installer::discover::Client, l10n: &Localizer) {
    use phoecord_installer::discord_build::{keeps_local_data, restore_moved_data};
    // Portable mode runs only the current Stable and Canary builds, which keep their data where
    // `LIBDISCORD_*` says, so there is nothing of the PC's to put back.
    if !cfg!(windows)
        || phoecord_core::portable::current().is_some()
        || !client.version.as_deref().is_some_and(keeps_local_data)
    {
        return;
    }
    let (Some(local), Some(roaming)) = (
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("APPDATA"),
    ) else {
        return;
    };
    let local = Path::new(&local).join("DiscordPhoenix");
    let roaming = Path::new(&roaming).join("DiscordPhoenix");
    match restore_moved_data(&local, &roaming) {
        Ok(files) if files.is_empty() => {}
        Ok(files) => println!(
            "{}",
            tf(
                l10n,
                "cli-phoenix-data-restored",
                &[("files", &files.join(", "))]
            )
        ),
        Err(e) => eprintln!(
            "{}",
            tf(
                l10n,
                "cli-phoenix-data-restore-failed",
                &[("why", &e.to_string())]
            )
        ),
    }
}

/// Gate-only (2.4.30): the start of a Phoenix that gets the access gate's bypass and nothing
/// else, when `--gate-only`, a gate-only start before this one (Phoenix's own restart passes
/// [`phoecord_loader::choice::ENV_GATE_ONLY`] on), `[phoenix] gate_only = "on"`, or `"auto"` on a
/// build no signature table names. `None`: a full start. `--full` and `"off"` never go gate-only.
#[cfg(not(unix))]
fn gate_only_start(
    l: &Launch,
    asked: Option<bool>,
    cfg: &Config,
    client: &phoecord_installer::discover::Client,
    loader: &Path,
    signatures: Option<&Path>,
    l10n: &Localizer,
) -> Result<Option<ClientStart>> {
    use phoecord_installer::phoenix::{GateOnlyWhy, gate_only};
    use phoecord_proxy::config::GateOnly;
    let why = match (asked, cfg.phoenix.gate_only) {
        (Some(false), _) | (None, GateOnly::Off) => None,
        (Some(true), _) => Some(GateOnlyWhy::Asked),
        _ if phoecord_loader::choice::gate_only_from_env() => Some(GateOnlyWhy::Asked),
        (None, GateOnly::On) => Some(GateOnlyWhy::Asked),
        (None, GateOnly::Auto) => gate_only::unchecked_build(&client.exe, signatures),
    };
    let Some(why) = why else { return Ok(None) };
    let line = match &why {
        GateOnlyWhy::Asked => l10n.t("cli-phoenix-gate-only"),
        GateOnlyWhy::Unchecked(version) => tf(
            l10n,
            "cli-phoenix-gate-only-unchecked",
            &[("version", version)],
        ),
    };
    println!("{line}");
    if !loader.is_file() {
        anyhow::bail!(tf(
            l10n,
            "cli-err-in-process-no-loader",
            &[("path", &loader.display().to_string())]
        ));
    }
    let also = if l.also_inject.is_empty() {
        &cfg.phoenix.also_inject
    } else {
        &l.also_inject
    };
    Ok(Some(ClientStart::InProcess(gate_only::injected(
        client,
        loader.to_path_buf(),
        also,
    ))))
}

/// Installs the supported Discord build the PhoeCord app downloaded (2.4.22) before Phoenix
/// starts; `true` when it went in. A failure is printed and the installed build starts as it is.
fn apply_staged_build(data: &Path, app: &Path, l10n: &Localizer) -> bool {
    use phoecord_installer::discord_build::{Applied, apply};
    match apply(data, app) {
        Ok(Applied::Installed(v)) => {
            println!(
                "{}",
                tf(l10n, "cli-discord-build-installed", &[("version", &v)])
            );
            true
        }
        Ok(Applied::Running(v)) => {
            eprintln!(
                "{}",
                tf(l10n, "cli-discord-build-running", &[("version", &v)])
            );
            false
        }
        Ok(Applied::Nothing | Applied::Kept(_)) => false,
        Err(e) => {
            eprintln!(
                "{}",
                tf(
                    l10n,
                    "cli-discord-build-failed",
                    &[("why", &format!("{e:#}"))]
                )
            );
            false
        }
    }
}

/// The line `launch` prints about Phoenix's transport.
#[cfg_attr(unix, allow(dead_code))]
fn choice_line(l10n: &Localizer, c: &phoecord_installer::phoenix::Choice) -> String {
    use phoecord_installer::phoenix::Why;
    let why = match &c.why {
        Why::Forced => l10n.t("cli-phoenix-why-forced"),
        Why::NotWindows => l10n.t("cli-phoenix-why-not-windows"),
        Why::NoLoader(p) => tf(
            l10n,
            "cli-phoenix-why-no-loader",
            &[("path", &p.display().to_string())],
        ),
        Why::NoSignatures => l10n.t("cli-phoenix-why-no-signatures"),
        Why::CheckFailed(e) => tf(l10n, "cli-phoenix-why-check-failed", &[("why", e)]),
        Why::MarkedFailed => l10n.t("cli-phoenix-why-marked-failed"),
        Why::Cached => l10n.t("cli-phoenix-why-cached"),
        Why::Checked => l10n.t("cli-phoenix-why-checked"),
    };
    let key = match c.mode {
        phoecord_loader::choice::Mode::InProcess => "cli-phoenix-in-process",
        phoecord_loader::choice::Mode::Proxy => "cli-phoenix-proxy",
    };
    let mut line = tf(l10n, key, &[("why", &why)]);
    if !c.missing.is_empty() {
        line.push_str(&tf(
            l10n,
            "cli-phoenix-missing",
            &[("list", &c.missing.join("; "))],
        ));
    }
    line
}

/// Why `--transport in-process` cannot run here, in words.
#[cfg(not(unix))]
fn unavailable_line(l10n: &Localizer, e: &phoecord_installer::phoenix::Unavailable) -> String {
    use phoecord_installer::phoenix::Why;
    match &e.0 {
        Why::NoLoader(p) => tf(
            l10n,
            "cli-err-in-process-no-loader",
            &[("path", &p.display().to_string())],
        ),
        _ => l10n.t("cli-err-in-process-windows-only"),
    }
}

/// Start Phoenix with the loader injected (`phoecord_loader::inject`, 2.1.7).
/// Starts Phoenix with the loader injected; returns its process id.
fn start_injected(s: &phoecord_installer::phoenix::Injected, l10n: &Localizer) -> Result<u32> {
    // Linux (3.4.3): the loader is preloaded, not injected.
    #[cfg(unix)]
    let spawned = linux_launch::spawn(s);
    #[cfg(not(unix))]
    let spawned = phoecord_installer::phoenix::spawn(s);
    let pid = spawned.with_context(|| l10n.t("cli-err-start-discord"))?;
    println!(
        "{}",
        tf(
            l10n,
            "cli-phoenix-started",
            &[
                ("pid", &pid.to_string()),
                ("dll", &s.dll.display().to_string())
            ]
        )
    );
    Ok(pid)
}

fn config_line(l10n: &Localizer, paths: &Paths) -> String {
    tf(
        l10n,
        "cli-config-line",
        &[("path", &paths.config.display().to_string())],
    )
}

/// Show the terms and ask for `yes` (also `да` in Russian) unless this version was accepted already.
fn ask_terms(l10n: &Localizer, lang: &str, flag: bool) -> Result<()> {
    use phoecord_installer::terms;
    let env = phoecord_installer::system::Env::system()?;
    if !terms::needs_acceptance(&env) {
        return Ok(());
    }
    if !flag {
        println!("{}\n", terms::text(lang));
        print!("{} ", l10n.t("terms-prompt"));
        std::io::Write::flush(&mut std::io::stdout())?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        let a = answer.trim().to_lowercase();
        if !(a == "yes"
            || (lang == "ru" && a == "да")
            || (lang == "pl" && a == "tak")
            || (lang == "es" && matches!(a.as_str(), "sí" | "si" | "s"))
            || (lang == "tr" && matches!(a.as_str(), "evet" | "e"))
            || (lang == "id" && matches!(a.as_str(), "ya" | "y")))
        {
            anyhow::bail!(l10n.t("terms-declined"));
        }
    }
    terms::accept(&env, terms::TERMS_VERSION)
}

fn setup(
    paths: &Paths,
    l10n: &Localizer,
    lang: &str,
    accept_terms: bool,
    want: Option<phoecord_installer::Channel>,
    loader: bool,
    no_discord_autostart: bool,
) -> Result<()> {
    // Same rules as `launch`: `--channel` must be installed (checked before anything changes); with
    // no flag the only installed client gets the shortcut, and with none or several setup goes on
    // without one and says so, instead of refusing to install the proxy.
    let extra = Config::load(&paths.config)
        .map(|c| c.clients)
        .unwrap_or_default();
    let clients = phoecord_installer::discover::discover_with(&extra);
    let chosen = match phoecord_installer::launch::choose(&clients, want) {
        Ok(c) => Some(c),
        Err(e) if want.is_some() => return Err(e),
        Err(e) => {
            let why = describe_error(&e, l10n);
            println!("{}", tf(l10n, "cli-shortcut-skipped", &[("why", &why)]));
            if loader {
                println!("{}", tf(l10n, "cli-loader-skipped", &[("why", &why)]));
            }
            None
        }
    };
    // The early-access Phoenix (ordinary Discord's own) is started by the "Discord Phoenix
    // (PhoeCord)" shortcut like any Phoenix; a loader DLL beside it would never be loaded.
    let early = chosen
        .as_ref()
        .is_some_and(phoecord_installer::discover::is_early_access);
    let channel = chosen.as_ref().map(|c| c.channel);
    ask_terms(l10n, lang, accept_terms)?;
    let cfg = Config::load_or_init(&paths.config)?;
    println!("{}", config_line(l10n, paths));
    // CA, trust and autostart, each step recorded in `install.log` so `uninstall` can undo it.
    let env = phoecord_installer::system::Env::system()?;
    if no_discord_autostart {
        // The user's choice sticks: a later setup or repair leaves it off.
        phoecord_installer::discord_autostart::disable(
            &env,
            &phoecord_installer::system::RealSystem,
            &phoecord_installer::log::InstallLog::in_dir(&env.data_dir),
        )?;
    }
    let target = chosen
        .as_ref()
        .map(|c| phoecord_installer::shortcut::Target::of(&clients, c));
    let report = phoecord_installer::install::install_target_with_progress(
        &env,
        &phoecord_installer::system::RealSystem,
        target.as_ref(),
        &mut |_, _| {},
    )?;
    if let Some(line) = discord_autostart_line(l10n, report.discord_autostart.as_ref()) {
        println!("{line}");
    }
    println!(
        "{}",
        tf(
            l10n,
            "cli-ca-line",
            &[
                ("path", &report.ca_pem.display().to_string()),
                ("hosts", &ca::CONSTRAINED_TO.join(", "))
            ]
        )
    );
    match &report.shortcut {
        Outcome::Created { name, path } => println!(
            "{}",
            tf(
                l10n,
                "cli-shortcut-created",
                &[("name", name), ("path", &path.display().to_string())]
            )
        ),
        Outcome::Unsupported(_) => println!(
            "{}",
            tf(
                l10n,
                "cli-shortcut-unsupported",
                &[("channel", channel.map_or("", |c| c.name()))]
            )
        ),
        Outcome::NotRequested => {}
    }
    // Early-access Phoenix: the shortcut is made (or made again) now.
    early_access::startup(paths, &cfg, l10n);
    if clients
        .iter()
        .any(phoecord_installer::discover::is_early_access)
    {
        println!("{}", l10n.t("cli-early-access-setup"));
    }
    // The loader DLL (opt-in): recorded in install.log, so every later start keeps it in place.
    if loader && let Some(client) = chosen.as_ref().filter(|_| !early) {
        use phoecord_installer::loader;
        let o = loader::install_loader(
            &env,
            &phoecord_installer::log::InstallLog::in_dir(&env.data_dir),
            client,
            &loader::default_source(&env),
        )?;
        println!("{}", loader_line(l10n, client.channel.name(), &o));
    }
    let entries = phoecord_installer::log::InstallLog::in_dir(&env.data_dir).read()?;
    let added = report.added + entries.len().saturating_sub(report.log.len());
    let mut a = Args::new();
    a.set("count", added);
    println!("{}", l10n.t_args("cli-setup-steps", &a));
    println!("\n{}", l10n.t("cli-setup-done"));
    Ok(())
}

/// What "open Discord with PhoeCord at sign-in" did, in words (`None`: nothing to say).
fn discord_autostart_line(
    l10n: &Localizer,
    o: Option<&phoecord_installer::discord_autostart::Outcome>,
) -> Option<String> {
    use phoecord_installer::discord_autostart::Outcome;
    Some(match o? {
        Outcome::Unsupported(_) => l10n.t("cli-discord-autostart-unsupported"),
        Outcome::OptedOut => l10n.t("cli-discord-autostart-opted-out"),
        Outcome::Portable => l10n.t("cli-autostart-portable"),
        Outcome::Enabled { removed } if removed.is_empty() => {
            l10n.t("cli-discord-autostart-enabled")
        }
        Outcome::Enabled { removed } => tf(
            l10n,
            "cli-discord-autostart-enabled-removed",
            &[("removed", &removed.join(", "))],
        ),
    })
}

/// `phoecord autostart discord on|off`.
fn autostart_discord(
    paths: &Paths,
    l10n: &Localizer,
    on: bool,
    want: Option<phoecord_installer::Channel>,
) -> Result<()> {
    use phoecord_installer::discord_autostart as da;
    let env = phoecord_installer::system::Env::system()?;
    let sys = phoecord_installer::system::RealSystem;
    if env.skip_host_write("`phoecord autostart` (Run key, Discord's settings)") {
        println!("{}", l10n.t("cli-autostart-portable"));
        return Ok(());
    }
    if env.os != phoecord_installer::system::Os::Windows {
        println!("{}", l10n.t("cli-discord-autostart-unsupported"));
        return Ok(());
    }
    std::fs::create_dir_all(&env.data_dir)?;
    let log = phoecord_installer::log::InstallLog::in_dir(&env.data_dir);
    if !on {
        da::disable(&env, &sys, &log)?;
        println!("{}", l10n.t("cli-discord-autostart-off"));
        return Ok(());
    }
    let extra = Config::load(&paths.config)
        .map(|c| c.clients)
        .unwrap_or_default();
    let clients = phoecord_installer::discover::discover_with(&extra);
    let chosen = phoecord_installer::launch::choose(&clients, want)
        .map_err(|e| anyhow::anyhow!(describe_error(&e, l10n)))?;
    let target = phoecord_installer::shortcut::Target::of(&clients, &chosen);
    da::set_opted_out(&env, false)?;
    let outcome = da::enable_explicit(&env, &sys, &log, &target)?;
    if let Some(line) = discord_autostart_line(l10n, Some(&outcome)) {
        println!("{line}");
    }
    Ok(())
}

/// What an install step was, in words.
fn describe_step(l10n: &Localizer, step: &Step) -> String {
    match step {
        Step::Dir { path } => tf(
            l10n,
            "cli-step-dir",
            &[("path", &path.display().to_string())],
        ),
        Step::File { path } => tf(
            l10n,
            "cli-step-file",
            &[("path", &path.display().to_string())],
        ),
        Step::CaTrusted { ca_pem, .. } => tf(
            l10n,
            "cli-step-ca-trusted",
            &[("path", &ca_pem.display().to_string())],
        ),
        Step::RunKey { name, .. } => tf(l10n, "cli-step-run-key", &[("name", name)]),
        Step::LaunchAgent { label, .. } => tf(l10n, "cli-step-launch-agent", &[("label", label)]),
        Step::SystemdUnit { unit } => tf(l10n, "cli-step-systemd-unit", &[("unit", unit)]),
        Step::LoaderWanted { channel, .. } => {
            tf(l10n, "cli-step-loader-wanted", &[("channel", channel)])
        }
        Step::LoaderCopy { path, .. } => tf(
            l10n,
            "cli-step-loader-copy",
            &[("path", &path.display().to_string())],
        ),
        Step::DiscordRunKey { name, .. } => tf(l10n, "cli-step-discord-run-key", &[("name", name)]),
        Step::DiscordRunKeyRemoved { name, .. } => {
            tf(l10n, "cli-step-discord-run-key-removed", &[("name", name)])
        }
        Step::DiscordRunKeyDisabledKept { .. } => step.describe(),
        Step::DiscordOpenOnStartup { path } => tf(
            l10n,
            "cli-step-discord-open-on-startup",
            &[("path", &path.display().to_string())],
        ),
    }
}

fn describe_kept(l10n: &Localizer, why: Kept) -> String {
    l10n.t(match why {
        Kept::AlreadyGone => "cli-kept-already-gone",
        Kept::NotEmpty => "cli-kept-not-empty",
        Kept::HoldsLog => "cli-kept-holds-log",
        Kept::NotOurs => "cli-kept-not-ours",
    })
}

fn uninstall(l10n: &Localizer) -> Result<()> {
    let env = phoecord_installer::system::Env::system()?;
    if env.skip_host_write("`phoecord uninstall` (nothing was installed on this PC)") {
        println!("{}", l10n.t("cli-uninstall-portable"));
        return Ok(());
    }
    let r = phoecord_installer::uninstall::uninstall_all(
        &env,
        &phoecord_installer::system::RealSystem,
    )?;
    for pid in &r.stopped {
        println!(
            "{}",
            tf(l10n, "cli-uninstall-stopped", &[("pid", &pid.to_string())])
        );
    }
    if let Some(why) = &r.stop_failed {
        eprintln!("{}", tf(l10n, "cli-uninstall-stop-failed", &[("why", why)]));
    }
    for step in &r.removed {
        let what = describe_step(l10n, step);
        println!("{}", tf(l10n, "cli-uninstall-removed", &[("what", &what)]));
    }
    for (step, why) in &r.kept {
        let what = describe_step(l10n, step);
        let why = describe_kept(l10n, *why);
        println!(
            "{}",
            tf(l10n, "cli-kept-line", &[("what", &what), ("why", &why)])
        );
    }
    for (step, why) in &r.failed {
        let what = describe_step(l10n, step);
        eprintln!(
            "{}",
            tf(
                l10n,
                "cli-uninstall-failed",
                &[("what", &what), ("why", why)]
            )
        );
    }
    if !r.is_clean() {
        anyhow::bail!(l10n.t("cli-uninstall-incomplete"));
    }
    println!("\n{}", l10n.t("cli-uninstall-done"));
    Ok(())
}

/// The description of a plugin: translated when the bundles have `plugin-desc-<id>`, else the
/// manifest's own text (plugins from packages bring their own).
fn plugin_description(l10n: &Localizer, id: &str, fallback: &str) -> String {
    l10n.try_t(&format!("plugin-desc-{id}"))
        .unwrap_or_else(|| fallback.to_string())
}

/// "inactive on 2.0.101989: member list" / "partly: video player off".
fn parts_note(l10n: &Localizer, state: &phoecord_transport::parts::State) -> String {
    use phoecord_transport::parts::State;
    let labels = state
        .labels()
        .iter()
        .map(|l| l10n.t(&format!("phoenix-parts-{l}")))
        .collect::<Vec<_>>()
        .join(", ");
    match state {
        State::Inactive { build, .. } => tf(
            l10n,
            "cli-plugin-inactive",
            &[("build", build), ("parts", &labels)],
        ),
        State::Partly { .. } => tf(l10n, "cli-plugin-partly", &[("parts", &labels)]),
    }
}

/// `phoecord safe-mode on|off`.
fn safe_mode(paths: &Paths, l10n: &Localizer, on: bool) -> Result<()> {
    let mut cfg = Config::load_or_init(&paths.config)?;
    cfg.phoenix.safe_mode = on;
    cfg.save(&paths.config)?;
    println!(
        "{}",
        l10n.t(if on { "cli-safe-on" } else { "cli-safe-off" })
    );
    Ok(())
}

fn plugins(paths: &Paths, l10n: &Localizer) -> Result<()> {
    let cfg = Config::load_or_init(&paths.config)?;
    let (on_text, off_text) = (l10n.t("cli-plugin-on"), l10n.t("cli-plugin-off"));
    let width = on_text.chars().count().max(off_text.chars().count());
    // What the loader could not put on the Discord build it last started on (#1154).
    let parts = phoecord_transport::parts::read(&paths.data);
    for m in chain().manifests() {
        let enabled = cfg.is_enabled(&m.id);
        let state = if enabled { &on_text } else { &off_text };
        let note = parts
            .as_ref()
            .filter(|_| enabled)
            .and_then(|s| phoecord_transport::parts::state(&m.id, s))
            .map(|st| format!(" ({})", parts_note(l10n, &st)))
            .unwrap_or_default();
        let state = format!("{:<width$}{note}", state);
        let vencord = m
            .vencord
            .as_deref()
            .map(|v| format!("  {}", tf(l10n, "cli-plugins-vencord", &[("name", v)])))
            .unwrap_or_default();
        println!(
            "{state}  {:<22} {}{vencord}",
            m.id,
            plugin_description(l10n, &m.id, &m.description)
        );
    }
    println!("\n{}", config_line(l10n, paths));
    Ok(())
}

fn import_vencord(paths: &Paths, path: Option<std::path::PathBuf>, l10n: &Localizer) -> Result<()> {
    use phoecord_installer::vencord;
    let file = match path {
        Some(p) => p,
        None => {
            let config = dirs::config_dir().unwrap_or_default();
            let home = dirs::home_dir();
            let found = vencord::find(&config, home.as_deref());
            let Some((name, p)) = found.into_iter().next() else {
                anyhow::bail!(l10n.t("cli-import-none"));
            };
            println!(
                "{}",
                tf(
                    l10n,
                    "cli-import-found",
                    &[("name", name), ("path", &p.display().to_string())]
                )
            );
            p
        }
    };
    let text = std::fs::read_to_string(&file).with_context(|| {
        tf(
            l10n,
            "cli-import-read",
            &[("path", &file.display().to_string())],
        )
    })?;
    let mut cfg = Config::load_or_init(&paths.config)?;
    let known: Vec<_> = chain()
        .manifests()
        .iter()
        .map(|m| vencord::Known {
            id: m.id.clone(),
            name: m.name.clone(),
            vencord: m.vencord.clone(),
            on: cfg.is_enabled(&m.id),
            settings: m.settings.clone(),
        })
        .collect();
    let plan = vencord::import(&text, &known)?;
    vencord::apply(&mut cfg, &plan)?;
    for (id, _) in &plan.enable {
        println!("{}", tf(l10n, "cli-plugin-state-on", &[("name", id)]));
    }
    if !plan.enable.is_empty() || !plan.settings.is_empty() {
        cfg.save(&paths.config)?;
    }
    println!(
        "\n{}",
        tf(
            l10n,
            "cli-import-summary",
            &[
                ("enabled", &plan.enable.len().to_string()),
                ("already", &plan.already_on.len().to_string()),
                ("unmatched", &plan.unmatched.len().to_string()),
            ]
        )
    );
    if plan.skipped_text_replace_rules > 0 {
        println!(
            "{}",
            tf(
                l10n,
                "cli-import-text-replace-skipped",
                &[("count", &plan.skipped_text_replace_rules.to_string())]
            )
        );
    }
    Ok(())
}

fn switch(paths: &Paths, name: &str, to: Option<bool>, l10n: &Localizer) -> Result<()> {
    let chain = chain();
    if !chain.ids().iter().any(|id| id == name) {
        anyhow::bail!(tf(l10n, "cli-no-such-plugin", &[("name", name)]));
    }
    let mut cfg = Config::load_or_init(&paths.config)?;
    let was = cfg.is_enabled(name);
    let on = to.unwrap_or(!was);
    cfg.set_enabled(name, on)?;
    cfg.save(&paths.config)?;
    let key = if on {
        "cli-plugin-state-on"
    } else {
        "cli-plugin-state-off"
    };
    println!("{}", tf(l10n, key, &[("name", name)]));
    if on && !was && chain.uses_gateway(name) {
        // Gateway plugins only see a connection that started after they were switched on.
        println!("{}", l10n.t("cli-gateway-note"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_goes_on_the_moment_the_old_proxy_is_gone() {
        // Already free: no wait at all.
        let (ok, took) = poll_until(Duration::from_secs(5), Duration::from_millis(10), || true);
        assert!(ok && took < Duration::from_millis(100));
        // Free on the third look.
        let mut looks = 0;
        let (ok, took) = poll_until(Duration::from_secs(5), Duration::from_millis(10), || {
            looks += 1;
            looks == 3
        });
        assert!(ok && looks == 3 && took < Duration::from_secs(1));
        // Never free: gives up at the limit, it does not hang.
        let (ok, took) = poll_until(Duration::from_millis(60), Duration::from_millis(10), || {
            false
        });
        assert!(!ok && took >= Duration::from_millis(60) && took < Duration::from_secs(2));
    }

    #[test]
    fn a_kept_build_gets_its_own_data_folders_and_the_installed_one_none() {
        let data = Path::new("C:/L/DiscordPhoenix/phoecord-builds/data/stable");
        let kept = build_env(Some("2.0.101321"), Some(data));
        assert_eq!(kept[0], ("PHOECORD_BUILD".into(), "2.0.101321".into()));
        let get = |vars: &[(String, String)], k: &str| {
            vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
        };
        assert_eq!(
            get(&kept, "LIBDISCORD_DATA_DIR"),
            Some(data.join("local").display().to_string())
        );
        assert_eq!(
            get(&kept, "LIBDISCORD_ROAMING_DIR"),
            Some(data.join("roaming").display().to_string())
        );
        assert_eq!(build_env(Some("2.0.101321"), None).len(), 1);
        assert_eq!(
            build_env(None, None),
            vec![("PHOECORD_BUILD".into(), "installed".into())]
        );
    }

    #[test]
    fn the_installed_build_of_a_portable_run_gets_the_portable_phoenix_folders() {
        let p = phoecord_core::portable::Portable::at("R");
        let vars = build_env(None, Some(&p.phoenix_data()));
        let get = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("PHOECORD_BUILD").as_deref(), Some("installed"));
        assert_eq!(
            get("LIBDISCORD_DATA_DIR"),
            Some(p.phoenix_data().join("local").display().to_string())
        );
        assert_eq!(
            get("LIBDISCORD_ROAMING_DIR"),
            Some(p.phoenix_data().join("roaming").display().to_string())
        );
    }

    #[test]
    fn a_portable_start_gets_its_folders_made_and_its_variables_set() {
        let root =
            std::env::temp_dir().join(format!("phoecord-cli-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = phoecord_core::portable::Portable::at(&root);
        let paths = Paths {
            config: p.config_file(),
            data: p.phoecord_data(),
        };
        let vars = portable_env(&p, &paths);
        assert!(p.temp().is_dir() && p.local().is_dir() && p.roaming().is_dir());
        let mut cmd = std::process::Command::new("x");
        let mut start = ClientStart::Command(std::process::Command::new("x"));
        add_env(&mut start, vars.clone());
        cmd.envs(vars);
        let ClientStart::Command(started) = start else {
            unreachable!()
        };
        let envs = |c: &std::process::Command| {
            c.get_envs()
                .map(|(k, v)| (k.to_os_string(), v.map(|v| v.to_os_string())))
                .collect::<Vec<_>>()
        };
        assert_eq!(envs(&started), envs(&cmd));
        assert!(
            envs(&started).contains(&("LOCALAPPDATA".into(), Some(p.local().into_os_string())))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every `"cli-…"`, `"cmd-…"` and `"plugin-desc-…"` literal in the CLI sources.
    fn requested_keys() -> Vec<String> {
        let mut keys = Vec::new();
        for src in [
            include_str!("main.rs"),
            include_str!("log.rs"),
            include_str!("selftest.rs"),
            include_str!("help.rs"),
            include_str!("check.rs"),
            include_str!("signatures.rs"),
            include_str!("phoenix_release.rs"),
            include_str!("early_access.rs"),
        ] {
            for part in src.split('"').skip(1).step_by(2) {
                let ok = part.starts_with("cli-")
                    && !part.ends_with('-')
                    && part
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if ok {
                    keys.push(part.to_string());
                }
            }
        }
        keys
    }

    #[test]
    fn every_requested_key_exists_in_english_and_russian() {
        let keys = requested_keys();
        assert!(keys.len() > 40, "scan found only {}", keys.len());
        let (en, ru) = (Localizer::new("en"), Localizer::new("ru"));
        for k in keys {
            assert!(en.try_t(&k).is_some(), "key {k} is missing in en");
            assert!(ru.try_t(&k).is_some(), "key {k} is missing in ru");
        }
        for id in ["fake_nitro", "message_logger", "commands"] {
            assert!(en.try_t(&format!("plugin-desc-{id}")).is_some());
        }
        for source in ["flag", "config", "os", "default"] {
            assert!(en.try_t(&format!("lang-source-{source}")).is_some());
        }
    }

    /// Every language: a space after the longest label, and the values in one column.
    #[test]
    fn paths_values_stand_in_one_column() {
        for lang in phoecord_i18n::SUPPORTED {
            let l = Localizer::new(lang);
            let mut columns = std::collections::BTreeSet::new();
            for key in PATHS_LABELS {
                let line = paths_line(&l, key, "@value");
                let (label, _) = line.split_once("@value").unwrap();
                assert!(label.ends_with(' '), "{lang}: {line}");
                columns.insert(label.chars().count());
            }
            assert_eq!(columns.len(), 1, "{lang}: {columns:?}");
        }
        assert_eq!(
            paths_line(&Localizer::new("en"), "cli-paths-ca", "x"),
            "CA        x"
        );
    }

    #[test]
    fn paths_shows_the_phoenix_folder_or_says_it_is_missing() {
        use phoecord_installer::Channel;
        use phoecord_installer::discover::{Client, Source};
        let phoenix = |version: Option<&str>| Client {
            channel: Channel::Phoenix,
            source: Source::Native,
            root: "/home/u/DiscordPhoenix/app".into(),
            exe: "/home/u/DiscordPhoenix/app/Discord.exe".into(),
            version: version.map(str::to_string),
        };
        let other = Client {
            channel: Channel::Stable,
            ..phoenix(None)
        };
        let en = Localizer::new("en");
        let line = phoenix_line(&en, &[other.clone(), phoenix(Some("0.1.0.2208"))]);
        assert!(line.starts_with("Phoenix"), "{line}");
        assert!(line.contains("DiscordPhoenix"), "{line}");
        assert!(line.ends_with("(0.1.0.2208)"), "{line}");
        // No version: the folder alone. Not installed: a message, in both languages.
        assert!(!phoenix_line(&en, &[phoenix(None)]).contains('('));
        for lang in ["en", "ru"] {
            let l = Localizer::new(lang);
            let line = phoenix_line(&l, std::slice::from_ref(&other));
            assert!(line.contains("%LOCALAPPDATA%"), "{line}");
            assert!(!line.contains("cli-paths"), "{line}");
        }
        assert!(phoenix_line(&Localizer::new("ru"), &[]).contains("не найден"));
    }

    #[test]
    fn a_missing_phoenix_has_its_own_message_not_the_generic_one() {
        use phoecord_installer::launch::ChooseError;
        let en = Localizer::new("en");
        let e = anyhow::Error::new(ChooseError::NotInstalled(
            phoecord_installer::Channel::Phoenix,
        ));
        let said = describe_error(&e, &en);
        assert!(said.contains("DiscordPhoenix"), "{said}");
        let e = anyhow::Error::new(ChooseError::NotInstalled(
            phoecord_installer::Channel::Canary,
        ));
        assert!(describe_error(&e, &en).contains("canary"));
    }

    #[test]
    fn transport_is_a_launch_flag_and_not_for_an_explicit_command() {
        let parsed = |args: &[&str]| {
            Cli::try_parse_from(args).map(|c| match c.cmd {
                Some(Cmd::Launch { transport, .. }) => transport.map(PhoenixTransport::from),
                _ => panic!("not launch"),
            })
        };
        assert_eq!(
            parsed(&[
                "phoecord",
                "launch",
                "--channel",
                "phoenix",
                "--transport",
                "in-process"
            ])
            .unwrap(),
            Some(PhoenixTransport::InProcess)
        );
        assert_eq!(
            parsed(&["phoecord", "launch", "--transport", "proxy"]).unwrap(),
            Some(PhoenixTransport::Proxy)
        );
        assert_eq!(parsed(&["phoecord", "launch"]).unwrap(), None);
        assert!(parsed(&["phoecord", "launch", "--transport", "fast"]).is_err());
        assert!(parsed(&["phoecord", "launch", "--transport", "proxy", "C:\\x.exe"]).is_err());
    }

    #[test]
    fn in_process_is_refused_for_every_client_but_phoenix() {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: t.path().join("config.toml"),
            data: t.path().to_path_buf(),
        };
        let l10n = Localizer::new("en");
        let launch = Launch {
            command: Vec::new(),
            channel: Some(phoecord_installer::Channel::Canary),
            transport: Some(PhoenixTransport::InProcess),
            also_inject: Vec::new(),
            gate_only: None,
            safe: false,
            start: Default::default(),
            build: None,
            release: None,
            client: None,
            restart_client: None,
            dry_run: false,
        };
        let e = match client_start(&launch, &Config::default(), &paths, "127.0.0.1:1", &l10n) {
            Err(e) => e,
            Ok(_) => panic!("in-process accepted for Canary"),
        };
        assert_eq!(e.to_string(), l10n.t("cli-err-transport-phoenix-only"));
    }

    /// Discord names Canary's early-access folders `phoenix-<version>` too, and a copy of one is
    /// picked with `--client`: the restart has to be told about it (only the environment is looked
    /// at here, nothing starts).
    #[cfg(windows)]
    #[test]
    fn a_restart_comes_back_to_the_early_access_folder_picked_by_hand() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Copy").join("phoenix-2.0.1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("DiscordCanary.exe"), b"").unwrap();
        let paths = Paths {
            config: t.path().join("config.toml"),
            data: t.path().to_path_buf(),
        };
        let l10n = Localizer::new("en");
        let mut launch = Launch {
            command: Vec::new(),
            channel: Some(phoecord_installer::Channel::Phoenix),
            transport: Some(PhoenixTransport::Proxy),
            also_inject: Vec::new(),
            gate_only: Some(false),
            safe: false,
            start: Default::default(),
            build: None,
            release: None,
            client: Some(root.clone()),
            restart_client: None,
            dry_run: true,
        };
        // The first launch, and the one "Restart Discord" makes from its environment.
        for which in ["--client", "restart"] {
            let start = client_start_for(&launch, &Config::default(), &paths, "127.0.0.1:1", &l10n)
                .unwrap_or_else(|e| panic!("{which}: {e:#}"));
            let kept = match &start {
                ClientStart::Injected(s) | ClientStart::InProcess(s) => s
                    .env
                    .iter()
                    .find(|(k, _)| k == ENV_CLIENT)
                    .map(|(_, v)| v.into()),
                ClientStart::Command(cmd) => cmd
                    .get_envs()
                    .find(|(k, _)| *k == ENV_CLIENT)
                    .and_then(|(_, v)| v.map(std::path::PathBuf::from)),
            };
            assert_eq!(kept.as_deref(), Some(root.as_path()), "{which}");
            launch.client = None;
            launch.restart_client = kept;
        }
    }

    #[test]
    fn a_missing_phoenix_build_says_which_builds_are_here() {
        use phoecord_installer::launch::BuildError;
        let l10n = Localizer::new("en");
        let e = anyhow::Error::new(BuildError::Missing {
            version: "2.0.1".into(),
            kept: vec!["2.0.101321".into(), "2.0.101441".into()],
        });
        let said = describe_error(&e, &l10n);
        assert!(
            said.contains("2.0.1 ") && said.contains("2.0.101321, 2.0.101441"),
            "{said}"
        );
        let e = anyhow::Error::new(BuildError::NoClient("C:/nowhere".into()));
        assert!(describe_error(&e, &l10n).contains("C:/nowhere"));
    }

    #[test]
    fn the_choice_line_says_the_mode_why_and_what_is_missing() {
        use phoecord_installer::phoenix::{Choice, Why};
        use phoecord_loader::choice::Mode;
        let choice = Choice {
            mode: Mode::Proxy,
            why: Why::Checked,
            missing: vec!["send: no outgoing send locator".into()],
            loader: None,
            signatures_hash: None,
            cache_error: None,
        };
        let en = choice_line(&Localizer::new("en"), &choice);
        assert!(en.contains("through the PhoeCord proxy"), "{en}");
        assert!(en.contains("checked this build now"), "{en}");
        assert!(
            en.ends_with("not found: send: no outgoing send locator"),
            "{en}"
        );
        let ru = choice_line(
            &Localizer::new("ru"),
            &Choice {
                mode: Mode::InProcess,
                why: Why::Cached,
                missing: Vec::new(),
                ..choice
            },
        );
        assert!(
            ru.contains("без прокси") && !ru.contains("не найдено"),
            "{ru}"
        );
    }

    #[test]
    fn every_builtin_plugin_has_a_description_key() {
        let en = Localizer::new("en");
        for m in chain().manifests() {
            assert!(
                en.try_t(&format!("plugin-desc-{}", m.id)).is_some(),
                "plugin-desc-{} is missing",
                m.id
            );
        }
    }
}
