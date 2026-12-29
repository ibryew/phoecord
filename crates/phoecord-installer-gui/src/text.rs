//! Localized strings for the window: `gui-*` messages in `phoecord-i18n` (English source,
//! the other languages translated). The language follows `language` in `config.toml`, else the OS.

use phoecord_i18n::{Localizer, resolve_language};

/// The languages of the list in Settings and on the first screens, each in its own name.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("ru", "Русский"),
    ("pl", "Polski"),
    ("es", "Español"),
    ("tr", "Türkçe"),
    ("id", "Bahasa Indonesia"),
];

/// The entries of the language list: "System" (nothing saved, the OS language), then
/// [`LANGUAGES`]. "System" names the language it stands for, so that it can be told apart.
pub fn language_options(tr: &Tr) -> Vec<(Option<&'static str>, String)> {
    // Asked once: the list is drawn every frame.
    static SYSTEM: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let system = SYSTEM.get_or_init(|| {
        let os = phoecord_i18n::detect_os_language();
        resolve_language(None, None, os.as_deref()).lang
    });
    let name = LANGUAGES
        .iter()
        .find(|&&(code, _)| code == system)
        .map_or(system.as_str(), |&(_, name)| name);
    let mut out = vec![(
        None,
        format!("{} ({name})", tr.t("gui-settings-lang-system")),
    )];
    out.extend(LANGUAGES.iter().map(|&(c, n)| (Some(c), n.to_string())));
    out
}

/// The entry of [`language_options`] that `language` in the config stands for; "System" for a
/// value that is not in the list.
pub fn language_index(setting: Option<&str>) -> usize {
    setting
        .and_then(|s| LANGUAGES.iter().position(|&(code, _)| code == s))
        .map_or(0, |i| i + 1)
}

/// The window's strings in one language.
pub struct Tr {
    l: Localizer,
}

impl Tr {
    /// `setting`: `language` from the config (`None`: the OS language).
    pub fn new(setting: Option<&str>) -> Tr {
        let os = phoecord_i18n::detect_os_language();
        let r = resolve_language(None, setting, os.as_deref());
        Tr {
            l: Localizer::new(&r.lang),
        }
    }

    pub fn lang(&self) -> &str {
        self.l.language()
    }

    pub fn t(&self, key: &str) -> String {
        self.l.t(key)
    }

    /// A message with `{ $name }` variables.
    pub fn f(&self, key: &str, vars: &[(&str, &str)]) -> String {
        let mut a = phoecord_i18n::Args::new();
        for (k, v) in vars {
            a.set(*k, v.to_string());
        }
        self.l.t_args(key, &a)
    }

    pub fn try_t(&self, key: &str) -> Option<String> {
        self.l.try_t(key)
    }

    /// The translated description of a built-in plugin, else `fallback`.
    pub fn plugin_desc(&self, id: &str, fallback: &str) -> String {
        self.l
            .try_t(&format!("plugin-desc-{id}"))
            .unwrap_or_else(|| fallback.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_include_indonesian() {
        assert!(LANGUAGES.contains(&("id", "Bahasa Indonesia")));
    }

    #[test]
    fn the_list_has_system_first_and_every_language_once() {
        let opts = language_options(&Tr::new(Some("es")));
        assert_eq!(opts[0].0, None);
        assert!(opts[0].1.starts_with("Sistema ("), "{}", opts[0].1);
        let mut codes: Vec<_> = opts[1..].iter().filter_map(|o| o.0).collect();
        codes.sort();
        let mut all = phoecord_i18n::SUPPORTED.to_vec();
        all.sort();
        assert_eq!(codes, all);
        assert!(opts.iter().all(|o| !o.1.is_empty()));
    }

    #[test]
    fn the_list_shows_the_saved_choice() {
        let opts = language_options(&Tr::new(None));
        for &code in phoecord_i18n::SUPPORTED {
            assert_eq!(opts[language_index(Some(code))].0, Some(code));
        }
        assert_eq!(opts[language_index(None)].0, None);
        assert_eq!(opts[language_index(Some("xx"))].0, None);
    }

    /// Every `"gui-…"` literal in the window's sources.
    fn requested_keys() -> Vec<String> {
        let mut keys = Vec::new();
        for src in [
            include_str!("app.rs"),
            include_str!("tabs/android.rs"),
            include_str!("bypass.rs"),
            include_str!("tabs/bypass.rs"),
            include_str!("tabs/catalog.rs"),
            include_str!("tabs/discord_build.rs"),
            include_str!("tabs/install.rs"),
            include_str!("tabs/logs.rs"),
            include_str!("tabs/plugins.rs"),
            include_str!("tabs/settings.rs"),
            include_str!("update.rs"),
        ] {
            for part in src.split('"').skip(1).step_by(2) {
                if part.starts_with("gui-")
                    && !part.ends_with('-')
                    && part
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                {
                    keys.push(part.to_string());
                }
            }
        }
        for k in [
            "gui-err-cert",
            "gui-err-autostart",
            "gui-err-shortcut",
            "gui-err-generic",
        ] {
            keys.push(k.to_string());
            keys.push(format!("{k}-title"));
        }
        for r in phoecord_plugin_runtime::wasm::Right::ALL {
            keys.push(format!("gui-right-{}", r.name().replace('_', "-")));
        }
        keys.sort();
        keys.dedup();
        keys
    }

    #[test]
    fn every_key_exists_in_english_and_russian() {
        let en = Tr::new(Some("en"));
        let ru = Tr::new(Some("ru"));
        let keys = requested_keys();
        assert!(keys.len() > 100);
        for k in keys {
            assert!(en.try_t(&k).is_some(), "missing in en: {k}");
            // Russian falls back to English, so compare with the English text.
            let r = Localizer::new("ru").try_t(&k);
            assert!(r.is_some(), "missing: {k}");
            if ![
                "gui-client-stable",
                "gui-client-ptb",
                "gui-client-canary",
                "gui-client-phoenix",
                "gui-tab-android",
                "gui-android-phone",
                "gui-android-discord",
            ]
            .contains(&k.as_str())
            {
                assert_ne!(ru.t(&k), en.t(&k), "not translated: {k}");
            }
        }
    }
}
