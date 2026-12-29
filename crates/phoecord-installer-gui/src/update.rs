//! PhoeCord's own updates in the window (task 2.4.5, ruling Q4): before the window opens, a
//! downloaded and verified update is installed (the setup or the new window takes over and this
//! process exits); once it is open, a background check downloads the next one. The logic is
//! `phoecord_installer::update`; nothing here runs in `--dry-run`.

use crate::backend::{Backend, Mode, Msg};
use phoecord_installer::system::{Env, RealSystem};
use phoecord_installer::update::{self, Checked, HttpFetch, Updater, Who};
use phoecord_proxy::config::Config;

/// What the window tells the user about updates (a toast, and the Settings line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The update to `to` went in since the last start.
    Applied { from: String, to: String },
    /// An update could not be installed; the window opens anyway.
    Failed(String),
    /// Downloaded and checked; installed the next time the window opens with Discord closed.
    Ready(String),
    /// Downloaded and checked, but this start did not install it: a Discord was open.
    Waiting(String),
    /// A newer release exists but this copy is not updated automatically.
    Manual { version: String, page: String },
}

impl Note {
    /// The downloaded version that "Update now" installs.
    pub fn installable(&self) -> Option<&str> {
        match self {
            Note::Ready(v) | Note::Waiting(v) => Some(v),
            _ => None,
        }
    }

    /// `new` tells nothing that this note does not say already: the background check finds the
    /// same download this start left waiting.
    pub fn covers(&self, new: &Note) -> bool {
        matches!((self, new), (Note::Waiting(a), Note::Ready(b)) if a == b)
    }
}

/// The "Check for updates" button in Settings: where the manual check is.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum CheckState {
    /// Not asked for (or the window just opened).
    #[default]
    Idle,
    /// The worker is asking GitHub.
    Checking,
    UpToDate(String),
    /// A newer release is downloaded and verified: the "Update now" button installs it.
    Available(String),
    /// A newer release exists but this copy is not updated automatically (the note has the page).
    Manual {
        version: String,
        page: String,
    },
    /// Portable mode: the PhoeCord Portable launcher updates, not the window.
    Portable,
    Failed(String),
}

impl CheckState {
    pub fn is_checking(&self) -> bool {
        matches!(self, Self::Checking)
    }
}

/// The result of a forced [`Updater::check`] as the button shows it. `current` is this build's
/// version.
pub fn check_state(r: Result<Checked, String>, current: &str) -> CheckState {
    match r {
        Ok(Checked::Ready(p)) => CheckState::Available(p.version),
        Ok(Checked::Manual { version, page }) => CheckState::Manual { version, page },
        Ok(Checked::Portable) => CheckState::Portable,
        // `NotDue` cannot come back from a forced check; both mean nothing newer.
        Ok(Checked::UpToDate | Checked::NotDue) => CheckState::UpToDate(current.to_string()),
        Err(why) => CheckState::Failed(why),
    }
}

/// The "Check for updates" button: ask GitHub now (ignoring the hourly limit) on a worker and
/// download a newer release. The answer comes back as [`Msg::UpdateChecked`].
pub fn check_now(backend: &Backend) {
    let current = update::current_version().to_string();
    if backend.mode.is_dry() {
        // `--dry-run` never touches the network.
        backend.spawn_job("update-check-now", move || {
            Some(Msg::UpdateChecked(CheckState::UpToDate(current)))
        });
        return;
    }
    let data = backend.mode.paths().data;
    backend.spawn_job("update-check-now", move || {
        let fetch = HttpFetch;
        let u = Updater::system(&data, &proxy_exe(), &fetch);
        let r = u.check(update::now(), true).map_err(|e| format!("{e:#}"));
        Some(Msg::UpdateChecked(check_state(r, &current)))
    });
}

fn auto_enabled(mode: &Mode) -> bool {
    Config::load(&mode.paths().config).map_or(true, |c| update::auto_enabled(&c.extra))
}

fn this_exe() -> std::path::PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// The `phoecord` binary next to this window decides the install kind, like the CLI's own check.
fn proxy_exe() -> std::path::PathBuf {
    this_exe().with_file_name(format!("phoecord{}", std::env::consts::EXE_SUFFIX))
}

/// Before the window opens. Exits the process when an update takes over.
pub fn at_start(mode: &Mode) -> Vec<Note> {
    if mode.is_dry() {
        return Vec::new();
    }
    let fetch = HttpFetch;
    let data = mode.paths().data;
    let u = Updater::system(&data, &proxy_exe(), &fetch);
    let mut notes = Vec::new();
    if let Ok(Some(a)) = u.settle() {
        let _ = u.mark_shown();
        notes.push(Note::Applied {
            from: a.from,
            to: a.to,
        });
    }
    // An update another start is putting in replaces this very program: wait for it and open the
    // new window. One that takes too long does not keep the window closed.
    if u.being_applied()
        && u.wait_applied()
        && std::process::Command::new(this_exe()).spawn().is_ok()
    {
        std::process::exit(0);
    }
    if !auto_enabled(mode) {
        return notes;
    }
    match apply_ready(&u, false) {
        Ok(Some(version)) => notes.push(Note::Waiting(version)),
        Ok(None) => {}
        Err(why) => notes.push(Note::Failed(why)),
    }
    notes
}

/// Install the downloaded, verified update if there is one: the setup or the new window takes
/// over and this process exits. `Err`: why it could not be installed (the window stays open).
/// Without `by_hand` it waits while a Discord is open ([`update::apply_at_start`]): `Ok(Some)` is
/// the version left waiting for that reason.
fn apply_ready(u: &Updater<'_>, by_hand: bool) -> Result<Option<String>, String> {
    let Ok(Some((p, file))) = u.ready() else {
        return Ok(None);
    };
    if !update::apply_at_start(by_hand, update::discord_running) {
        return Ok(Some(p.version));
    }
    let autostart = Env::system()
        .as_ref()
        .is_ok_and(phoecord_installer::autostart::is_installed);
    let Some(actions) = update::plan(&u.kind, &file, Who::Window, &this_exe(), autostart) else {
        return Ok(None);
    };
    let restart = || {
        let env = Env::system()?;
        phoecord_installer::uninstall::restart_proxies(&env, &RealSystem)
    };
    // Another start is installing it: this window waits for it or opens as it is ([`at_start`]).
    let Some(lock) = u.lock(&p) else {
        return Ok(None);
    };
    let _ = u.begin_apply();
    match update::execute(&actions, lock, &restart) {
        Ok(true) => std::process::exit(0),
        Ok(false) => Ok(None),
        Err(e) => {
            let why = format!("{e:#}");
            let _ = u.record_error(&why);
            Err(why)
        }
    }
}

/// The "Update to X" button: install the download now (the window closes and opens again).
pub fn install_now(mode: &Mode) -> Result<(), String> {
    if mode.is_dry() {
        return Ok(());
    }
    let fetch = HttpFetch;
    apply_ready(
        &Updater::system(&mode.paths().data, &proxy_exe(), &fetch),
        true,
    )
    .map(|_| ())
}

/// Lets a downloaded update read the client before it is put in ([`phoecord_installer::warm`]).
fn read_ahead(u: &Updater<'_>, clients: &[std::path::PathBuf]) {
    use phoecord_installer::{discover::discover_with, warm};
    let exes = warm::clients(
        &discover_with(clients),
        &phoecord_loader::check::recent_exes(),
    );
    warm::before_update(u, &exes);
}

/// Once the window is open: check (at most once an hour) and download in the background.
pub fn check_in_background(backend: &Backend) {
    if backend.mode.is_dry() || !auto_enabled(&backend.mode) {
        return;
    }
    let data = backend.mode.paths().data;
    let clients =
        Config::load(&backend.mode.paths().config).map_or_else(|_| Vec::new(), |c| c.clients);
    backend.spawn_job("update-check", move || {
        let fetch = HttpFetch;
        let u = Updater::system(&data, &proxy_exe(), &fetch);
        match u.check(update::now(), false) {
            Ok(Checked::Ready(p)) => {
                read_ahead(&u, &clients);
                Some(Msg::Update(Note::Ready(p.version)))
            }
            Ok(Checked::Manual { version, page }) => {
                Some(Msg::Update(Note::Manual { version, page }))
            }
            // A failed check is not worth a toast: it is kept in `state.json` (`error`), which
            // the Settings line shows.
            Ok(_) | Err(_) => None,
        }
    });
}

/// The last update error kept in `state.json`, for the Settings line.
pub fn last_error(mode: &Mode) -> Option<String> {
    if mode.is_dry() {
        return None;
    }
    let fetch = HttpFetch;
    Updater::system(&mode.paths().data, &proxy_exe(), &fetch)
        .state()
        .error
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_installer::update::Pending;

    fn pending(v: &str) -> Pending {
        Pending {
            version: v.into(),
            from: String::new(),
            file: String::new(),
            sha256: String::new(),
            page: String::new(),
            attempts: 0,
        }
    }

    #[test]
    fn a_forced_check_maps_to_what_the_button_shows() {
        assert_eq!(
            check_state(Ok(Checked::UpToDate), "1.0.3"),
            CheckState::UpToDate("1.0.3".into())
        );
        assert_eq!(
            check_state(Ok(Checked::NotDue), "1.0.3"),
            CheckState::UpToDate("1.0.3".into())
        );
        assert_eq!(
            check_state(Ok(Checked::Ready(pending("1.0.4"))), "1.0.3"),
            CheckState::Available("1.0.4".into())
        );
        assert_eq!(
            check_state(Ok(Checked::Portable), "1.0.3"),
            CheckState::Portable
        );
        assert_eq!(
            check_state(
                Ok(Checked::Manual {
                    version: "1.0.4".into(),
                    page: "https://x".into()
                }),
                "1.0.3"
            ),
            CheckState::Manual {
                version: "1.0.4".into(),
                page: "https://x".into()
            }
        );
        assert_eq!(
            check_state(Err("offline".into()), "1.0.3"),
            CheckState::Failed("offline".into())
        );
    }

    #[test]
    fn a_skipped_update_stays_said_until_there_is_a_newer_one() {
        let waiting = Note::Waiting("1.0.4".into());
        assert_eq!(waiting.installable(), Some("1.0.4"));
        assert_eq!(Note::Ready("1.0.4".into()).installable(), Some("1.0.4"));
        assert_eq!(Note::Failed("x".into()).installable(), None);
        assert!(waiting.covers(&Note::Ready("1.0.4".into())));
        assert!(!waiting.covers(&Note::Ready("1.0.5".into())));
        assert!(!waiting.covers(&Note::Failed("x".into())));
        assert!(!Note::Ready("1.0.4".into()).covers(&waiting));
    }

    #[test]
    fn only_checking_blocks_the_button() {
        assert!(CheckState::Checking.is_checking());
        assert!(!CheckState::Idle.is_checking());
        assert!(!CheckState::Failed("x".into()).is_checking());
    }
}
