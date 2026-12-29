//! Settings (language, motion, upstream proxy, folders), About, and the terms screen.

use crate::app::{App, button_row};
use crate::motion;
use crate::onboarding::LIST_W;
use crate::sound::Sfx;
use crate::text::{self, Tr};
use crate::theme::{self, color};
use crate::widgets::{self, Button, Kind, Tone};
use eframe::egui::{self, Id, Rect, Sense, vec2};
use egui_phosphor::regular as icon;
use phoecord_proxy::config::Config;

const REPO: &str = "https://github.com/Nanda070/phoecord";
/// PDSTheme, whose theme core the setup carries (3.1.1, 3.1.5).
const PDSTHEME: &str = "https://github.com/PrikolProvider/PDSTheme";
/// Midnight, whose palette is a built-in theme.
const MIDNIGHT: &str = "https://github.com/refact0r/midnight-discord";
/// Catppuccin for Discord, whose four flavours are built-in themes.
const CATPPUCCIN: &str = "https://github.com/catppuccin/discord";
/// ClearVision v7, a built-in theme.
const CLEARVISION: &str = "https://github.com/ClearVision/ClearVision-v7";
/// Dark Matter, a built-in theme.
const DARK_MATTER: &str = "https://github.com/DiscordStyles/DarkMatter";
/// Discord+, a built-in theme.
const DISCORD_PLUS: &str = "https://github.com/PlusInsta/discord-plus";
/// NotAnotherAnimeTheme, a built-in theme.
const ANIME: &str = "https://github.com/puckzxz/NotAnotherAnimeTheme";
const SIMPLE_ICONS: &str = "https://github.com/simple-icons/simple-icons";

impl App {
    /// A settings group: title and hint on the left, the control below on narrow windows.
    pub(super) fn setting(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        hint: &str,
        control: impl FnOnce(&mut App, &mut egui::Ui),
    ) {
        // Groups come in one after another when the tab opens.
        let n = ui.ctx().data_mut(|d| {
            let k = d.get_temp_mut_or_default::<usize>(Id::new("setting-n"));
            *k += 1;
            *k - 1
        });
        let s = motion::stagger_in(ui.ctx(), Id::new(crate::app::TAB_AGE), n);
        ui.scope(|ui| {
            ui.set_opacity(s);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(r, 0.0, color::LINE);
            ui.add_space(theme::S4);
            let wide = ui.available_width() >= 620.0;
            if wide {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(260.0);
                        widgets::text(ui, title, theme::semibold(theme::T_BODY), color::TEXT);
                        widgets::caption(ui, hint);
                    });
                    ui.add_space(theme::S5);
                    ui.vertical(|ui| control(self, ui));
                });
            } else {
                widgets::text(ui, title, theme::semibold(theme::T_BODY), color::TEXT);
                widgets::caption(ui, hint);
                ui.add_space(theme::S2);
                control(self, ui);
            }
            ui.add_space(theme::S5);
        });
    }

    pub(crate) fn settings_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ctx.data_mut(|d| d.insert_temp(Id::new("setting-n"), 0usize));
        widgets::h1(ui, self.tr.t("gui-settings-title"));
        ui.add_space(theme::S6);

        // Language.
        let t = self.tr.t("gui-settings-lang");
        let h = self.tr.t("gui-settings-lang-hint");
        self.setting(ui, &t, &h, |app, ui| {
            let width = ui.available_width().min(260.0);
            app.language_list(ui, "lang-pick", width);
        });

        // Motion.
        let t = self.tr.t("gui-settings-motion");
        let h = self.tr.t("gui-settings-motion-hint");
        self.setting(ui, &t, &h, |app, ui| {
            ui.horizontal(|ui| {
                let label = app.tr.t("gui-settings-motion-switch");
                if widgets::switch(ui, app.reduce_motion, &label).clicked() {
                    app.reduce_motion = !app.reduce_motion;
                    motion::set_reduced(ui.ctx(), app.reduce_motion);
                }
                ui.add_space(theme::S2);
                widgets::body(ui, label);
            });
        });

        // Safe mode: after two starts that crashed or froze, one with every plugin off.
        let t = self.tr.t("phoenix-pc-safe-mode");
        let h = self.tr.t("phoenix-pc-safe-mode-hint");
        self.setting(ui, &t, &h, |app, ui| {
            ui.horizontal(|ui| {
                let label = app.tr.t("phoenix-pc-safe-mode");
                let on = app.config.phoenix.safe_mode;
                if widgets::switch(ui, on, &label).clicked()
                    && let Err(e) = app.save_config(|c| c.phoenix.safe_mode = !on)
                {
                    let t = app.tr.f("gui-pkg-err-io", &[("why", &e)]);
                    app.toast(ui.ctx(), t, Tone::Danger);
                }
                ui.add_space(theme::S2);
                widgets::body(ui, label);
            });
        });

        // Gate-only (2.4.30): Discord Phoenix with the access gate's bypass and nothing else.
        let t = self.tr.t("gui-settings-gate-only");
        let h = self.tr.t("gui-settings-gate-only-hint");
        self.setting(ui, &t, &h, |app, ui| {
            use phoecord_proxy::config::GateOnly;
            let opts = [
                (GateOnly::Auto, app.tr.t("gui-settings-gate-only-auto")),
                (GateOnly::On, app.tr.t("gui-settings-gate-only-on")),
                (GateOnly::Off, app.tr.t("gui-settings-gate-only-off")),
            ];
            let cur = app.config.phoenix.gate_only;
            let idx = opts.iter().position(|(v, _)| *v == cur).unwrap_or(0);
            let labels: Vec<String> = opts.iter().map(|o| o.1.clone()).collect();
            if let Some(i) = widgets::tabs(ui, Id::new("gate-only-seg"), &labels, idx, 16.0) {
                let v = opts[i].0;
                if let Err(e) = app.save_config(|c| c.phoenix.gate_only = v) {
                    let t = app.tr.f("gui-pkg-err-io", &[("why", &e)]);
                    app.toast(ui.ctx(), t, Tone::Danger);
                }
            }
        });

        // PDSTheme's UI sounds in the themes tab (3.1.2).
        let t = self.tr.t("gui-settings-sounds");
        let h = self.tr.t("gui-settings-sounds-hint");
        self.setting(ui, &t, &h, |app, ui| {
            ui.horizontal(|ui| {
                let label = app.tr.t("gui-settings-sounds-switch");
                let on = app.sounds.enabled();
                if widgets::switch(ui, on, &label).clicked() {
                    // PDSTheme: the "on" sound after turning them on, the "off" one before
                    // turning them off.
                    if on {
                        app.sounds.play(Sfx::ToggleOff);
                        app.sounds.set_enabled(false);
                    } else {
                        app.sounds.set_enabled(true);
                        app.sounds.play(Sfx::ToggleOn);
                    }
                }
                ui.add_space(theme::S2);
                widgets::body(ui, label);
            });
        });

        // PhoeCord's own updates (2.4.5).
        let t = self.tr.t("gui-settings-update");
        let h = self.tr.t("gui-settings-update-hint");
        self.setting(ui, &t, &h, |app, ui| {
            if !app.actions.self_update {
                // Portable mode: the launcher updates PhoeCord; no switch, no button.
                widgets::caption(ui, app.tr.t("gui-settings-update-portable"));
                return;
            }
            ui.horizontal(|ui| {
                let label = app.tr.t("gui-settings-update-switch");
                let on = phoecord_installer::update::auto_enabled(&app.config.extra);
                if widgets::switch(ui, on, &label).clicked()
                    && let Err(e) =
                        app.save_config(|c| phoecord_installer::update::set_auto(&mut c.extra, !on))
                {
                    let t = app.tr.f("gui-pkg-err-io", &[("why", &e)]);
                    app.toast(ui.ctx(), t, Tone::Danger);
                }
                ui.add_space(theme::S2);
                widgets::body(ui, label);
            });
            ui.add_space(theme::S1);
            let version = phoecord_installer::update::current_version().to_string();
            let mut line = app
                .tr
                .f("gui-settings-update-version", &[("version", &version)]);
            match &app.update_note {
                Some(crate::update::Note::Ready(v)) => {
                    line = app.tr.f("gui-update-ready", &[("version", v)]);
                }
                Some(crate::update::Note::Waiting(v)) => {
                    line = app.tr.f("gui-update-waiting", &[("version", v)]);
                }
                Some(crate::update::Note::Manual { version, page }) => {
                    line = app.tr.f(
                        "gui-settings-update-manual",
                        &[("version", version), ("page", page)],
                    );
                }
                _ => {}
            }
            let checked = match &app.update_check {
                crate::update::CheckState::Checking => {
                    Some(app.tr.t("gui-settings-update-checking"))
                }
                crate::update::CheckState::UpToDate(v) => {
                    Some(app.tr.f("gui-settings-update-uptodate", &[("version", v)]))
                }
                crate::update::CheckState::Available(v) => {
                    Some(app.tr.f("gui-settings-update-available", &[("version", v)]))
                }
                crate::update::CheckState::Portable => {
                    Some(app.tr.t("gui-settings-update-portable"))
                }
                crate::update::CheckState::Failed(why) => Some(
                    app.tr
                        .f("gui-settings-update-check-failed", &[("why", why)]),
                ),
                _ => None,
            };
            widgets::caption(ui, checked.as_deref().unwrap_or(&line));
            ui.add_space(theme::S1);
            let label = app.tr.t("gui-settings-update-check");
            if Button::new(&label, Kind::Secondary)
                .enabled(!app.update_check.is_checking())
                .show(ui)
                .clicked()
            {
                app.update_check = crate::update::CheckState::Checking;
                crate::update::check_now(&app.backend);
            }
            if app
                .update_note
                .as_ref()
                .is_some_and(|n| n.installable().is_some())
            {
                // A newer release is downloaded and checked: install it now.
                let label = app.tr.t("gui-settings-update-now");
                ui.add_space(theme::S1);
                if Button::new(&label, Kind::Primary).show(ui).clicked() {
                    app.update_now(&ui.ctx().clone());
                }
            }
            if let Some(e) = &app.update_error {
                let col = Tone::Danger.colors().0;
                let msg = app.tr.f("gui-update-failed", &[("why", e)]);
                widgets::text(ui, msg, theme::regular(theme::T_CAPTION), col);
            }
        });

        // Open Discord with PhoeCord at sign-in (Windows).
        if phoecord_installer::system::Os::current() == phoecord_installer::system::Os::Windows {
            let t = self.tr.t("gui-settings-discord-autostart");
            let h = self.tr.t("gui-settings-discord-autostart-hint");
            self.setting(ui, &t, &h, |app, ui| {
                if !app.actions.discord_autostart {
                    widgets::caption(ui, app.tr.t("gui-portable-note"));
                    return;
                }
                ui.horizontal(|ui| {
                    let label = app.tr.t("gui-settings-discord-autostart-switch");
                    let on = app.status.as_ref().is_some_and(|s| s.discord_autostart);
                    if widgets::switch(ui, on, &label).clicked() {
                        // The install the Run value starts: the picked one, else the first.
                        let target = app.status.as_ref().and_then(|s| {
                            app.selected
                                .as_ref()
                                .and_then(|p| s.target_of(p))
                                .or_else(|| {
                                    let listed: Vec<_> =
                                        s.clients.iter().map(|c| c.client.clone()).collect();
                                    phoecord_installer::discord_autostart::default_target(&listed)
                                })
                        });
                        app.backend.set_discord_autostart(!on, target);
                    }
                    ui.add_space(theme::S2);
                    widgets::body(ui, label);
                });
            });
        }

        // Desktop shortcut for "Discord Phoenix (PhoeCord)" (Windows; #845).
        if phoecord_installer::system::Os::current() == phoecord_installer::system::Os::Windows {
            let t = self.tr.t("gui-settings-desktop-shortcut");
            let h = self.tr.t("gui-settings-desktop-shortcut-hint");
            self.setting(ui, &t, &h, |app, ui| {
                ui.horizontal(|ui| {
                    let label = app.tr.t("gui-settings-desktop-shortcut-switch");
                    let on = phoecord_installer::early_access::desktop_shortcut_enabled(
                        &app.config.extra,
                    );
                    if widgets::switch(ui, on, &label).clicked()
                        && let Err(e) = app.save_config(|c| {
                            phoecord_installer::early_access::set_desktop_shortcut_enabled(
                                &mut c.extra,
                                !on,
                            )
                        })
                    {
                        let t = app.tr.f("gui-pkg-err-io", &[("why", &e)]);
                        app.toast(ui.ctx(), t, Tone::Danger);
                    }
                    ui.add_space(theme::S2);
                    widgets::body(ui, label);
                });
            });
        }

        // Upstream proxy.
        let t = self.tr.t("gui-settings-upstream");
        let h = self.tr.t("gui-settings-upstream-hint");
        self.setting(ui, &t, &h, |app, ui| {
            let label = app.tr.t("gui-settings-upstream-label");
            let mut v = std::mem::take(&mut app.upstream);
            widgets::field(ui, &label, &mut v, "socks5://127.0.0.1:1080");
            app.upstream = v;
            if let Some((tone, msg)) = &app.upstream_msg {
                ui.add_space(theme::S1);
                let col = tone.colors().0;
                widgets::text(ui, msg.clone(), theme::regular(theme::T_CAPTION), col);
            }
            ui.add_space(theme::S2);
            let save = app.tr.t("gui-save");
            if button_row(ui, vec![Button::new(&save, Kind::Secondary)]) == Some(0) {
                let raw = app.upstream.trim().to_string();
                let parsed = if raw.is_empty() {
                    Ok(None)
                } else {
                    phoecord_proxy::egress::Upstream::parse(&raw).map(|_| Some(raw.clone()))
                };
                app.upstream_msg = Some(match parsed {
                    Ok(v) => match app.save_config(|c| c.upstream = v.clone()) {
                        Ok(()) => (Tone::Ok, app.tr.t("gui-settings-upstream-saved")),
                        Err(e) => (Tone::Danger, app.tr.f("gui-pkg-err-io", &[("why", &e)])),
                    },
                    Err(_) => (Tone::Danger, app.tr.t("gui-settings-upstream-bad")),
                });
            }
        });

        // Folders.
        let t = self.tr.t("gui-settings-files");
        let h = self.tr.t("gui-settings-files-hint");
        self.setting(ui, &t, &h, |app, ui| {
            let data = app.backend.mode.paths().data;
            let cfg = app.store.config.clone();
            let a = app.tr.t("gui-settings-open-data");
            let b = app.tr.t("gui-settings-open-config");
            let hit = button_row(
                ui,
                vec![
                    Button::new(&a, Kind::Secondary).icon(icon::FOLDER_OPEN),
                    Button::new(&b, Kind::Secondary).icon(icon::FILE_TEXT),
                ],
            );
            let target = match hit {
                Some(0) => Some(data),
                Some(1) => cfg.parent().map(|p| p.to_path_buf()),
                _ => None,
            };
            if let Some(p) = target {
                let _ = std::fs::create_dir_all(&p);
                if let Err(e) = crate::backend::open_path(&p) {
                    let t = app.tr.f("gui-pkg-err-io", &[("why", &format!("{e:#}"))]);
                    app.toast(ui.ctx(), t, Tone::Danger);
                }
            }
        });
        let _ = ctx;
    }

    /// Change and save `config.toml` (the proxy picks it up live).
    pub(crate) fn save_config(&mut self, f: impl FnOnce(&mut Config)) -> Result<(), String> {
        let mut c = Config::load_or_init(&self.store.config).map_err(|e| format!("{e:#}"))?;
        f(&mut c);
        c.save(&self.store.config).map_err(|e| format!("{e:#}"))?;
        self.config = c;
        Ok(())
    }

    /// The language list: "System", then every language, with the current choice shown. Settings,
    /// the welcome screen and the terms screen use the same one. `true`: the language changed.
    pub(crate) fn language_list(&mut self, ui: &mut egui::Ui, id: &str, width: f32) -> bool {
        let opts = text::language_options(&self.tr);
        let idx = text::language_index(self.config.language.as_deref());
        let name = self.tr.t("gui-settings-lang");
        let mut picked = None;
        // As tall as the buttons, so that it stands in line with them on the bottom bar.
        ui.spacing_mut().interact_size.y = 36.0;
        let list = egui::ComboBox::from_id_salt(id)
            .selected_text(&opts[idx].1)
            .width(width)
            // Every language in view: the scroll bar shows only while scrolling.
            .height(320.0)
            .show_ui(ui, |ui| {
                for (i, (_, label)) in opts.iter().enumerate() {
                    if ui.selectable_label(i == idx, label.as_str()).clicked() {
                        picked = Some(i);
                    }
                }
            });
        list.response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, &name);
            info.current_text_value = Some(opts[idx].1.clone());
            info
        });
        let Some(i) = picked else {
            return false;
        };
        let v = opts[i].0.map(str::to_string);
        if v == self.config.language {
            return false;
        }
        match self.save_config(|c| c.language = v.clone()) {
            Ok(()) => {
                self.tr = Tr::new(v.as_deref());
                true
            }
            Err(e) => {
                let t = self.tr.f("gui-pkg-err-io", &[("why", &e)]);
                self.toast(ui.ctx(), t, Tone::Danger);
                false
            }
        }
    }

    pub(crate) fn about_tab(&mut self, ui: &mut egui::Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
        theme::paint_mark(ui.painter(), r);
        ui.add_space(theme::S4);
        widgets::h1(ui, "PhoeCord");
        widgets::muted(
            ui,
            self.tr.f(
                "gui-about-version",
                &[("version", env!("CARGO_PKG_VERSION"))],
            ),
        );
        ui.add_space(theme::S3);
        ui.scope(|ui| {
            ui.set_max_width(560.0f32.min(ui.available_width()));
            widgets::body(ui, self.tr.t("gui-about-body"));
        });
        ui.add_space(theme::S5);
        let source = self.tr.t("gui-about-source");
        let issue = self.tr.t("gui-about-report");
        let terms = self.tr.t("gui-about-terms");
        match button_row(
            ui,
            vec![
                Button::new(&source, Kind::Secondary).icon(icon::GITHUB_LOGO),
                Button::new(&issue, Kind::Secondary).icon(icon::BUG),
                Button::new(&terms, Kind::Secondary).icon(icon::FILE_TEXT),
            ],
        ) {
            Some(0) => ui.ctx().open_url(egui::OpenUrl::new_tab(REPO)),
            Some(1) => ui
                .ctx()
                .open_url(egui::OpenUrl::new_tab(format!("{REPO}/issues"))),
            Some(2) => {
                self.terms_viewing = true;
                self.terms_at_end = false;
            }
            _ => {}
        }
        ui.add_space(theme::S6);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, color::LINE);
        ui.add_space(theme::S5);
        self.credits(ui);
    }

    /// Credits: the repository link, PDSTheme (whose theme core the setup carries, 3.1.5) and Midnight. The
    /// licences ship as files in the installers instead of being listed here.
    fn credits(&mut self, ui: &mut egui::Ui) {
        widgets::title(ui, self.tr.t("gui-credits"));
        ui.add_space(theme::S2);
        let repo = REPO.trim_start_matches("https://");
        if Button::new(repo, Kind::Ghost)
            .icon(icon::GITHUB_LOGO)
            .show(ui)
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(REPO));
        }
        ui.add_space(theme::S1);
        if Button::new(&self.tr.t("gui-credits-pdstheme"), Kind::Ghost)
            .icon(icon::GITHUB_LOGO)
            .show(ui)
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(PDSTHEME));
        }
        ui.add_space(theme::S1);
        if Button::new(&self.tr.t("gui-credits-midnight"), Kind::Ghost)
            .icon(icon::GITHUB_LOGO)
            .show(ui)
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(MIDNIGHT));
        }
        ui.add_space(theme::S1);
        if Button::new(&self.tr.t("gui-credits-catppuccin"), Kind::Ghost)
            .icon(icon::GITHUB_LOGO)
            .show(ui)
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(CATPPUCCIN));
        }
        ui.add_space(theme::S1);
        if Button::new(&self.tr.t("gui-credits-clearvision"), Kind::Ghost)
            .icon(icon::GITHUB_LOGO)
            .show(ui)
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(CLEARVISION));
        }
        for (line, url) in [
            ("gui-credits-dark-matter", DARK_MATTER),
            ("gui-credits-discord-plus", DISCORD_PLUS),
            ("gui-credits-anime", ANIME),
        ] {
            ui.add_space(theme::S1);
            if Button::new(&self.tr.t(line), Kind::Ghost)
                .icon(icon::GITHUB_LOGO)
                .show(ui)
                .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        ui.add_space(theme::S1);
        if Button::new(&self.tr.t("gui-credits-simple-icons"), Kind::Ghost)
            .icon(icon::GITHUB_LOGO)
            .show(ui)
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(SIMPLE_ICONS));
        }
    }

    /// The terms of use, before anything else on first start (and from About later).
    pub(crate) fn terms_screen(&mut self, ui: &mut egui::Ui, full: Rect) {
        let ctx = ui.ctx().clone();
        let lang = self.tr.lang().to_string();
        let md = phoecord_installer::terms::text(&lang);
        let w = 640.0f32.min(full.width() - 48.0);
        let left = full.center().x - w / 2.0;
        let bar_h = 84.0;
        let top = Rect::from_min_max(
            egui::pos2(left, full.top() + 36.0),
            egui::pos2(left + w, full.bottom()),
        );
        // Title block; its height decides where the text starts.
        let mut head = ui.new_child(egui::UiBuilder::new().max_rect(top));
        // In the onboarding the mark is on its top bar already.
        if self.onboarding.is_none() {
            let (mark, _) = head.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
            theme::paint_mark(head.painter(), mark);
            head.add_space(theme::S3);
        }
        widgets::h1(
            &mut head,
            self.tr.t(if self.terms_viewing {
                "gui-terms-title-view"
            } else {
                "gui-terms-title"
            }),
        );
        head.add_space(2.0);
        widgets::muted(
            &mut head,
            self.tr.f(
                "gui-terms-sub",
                &[(
                    "version",
                    &phoecord_installer::terms::TERMS_VERSION.to_string(),
                )],
            ),
        );
        let top = head.min_rect();
        let text_rect = Rect::from_min_max(
            egui::pos2(left, top.bottom() + 18.0),
            egui::pos2(left + w, full.bottom() - bar_h),
        );
        ui.painter().line_segment(
            [
                text_rect.left_top() - vec2(0.0, 1.0),
                text_rect.right_top() - vec2(0.0, 1.0),
            ],
            theme::stroke(1.0, color::LINE),
        );
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
        body.set_clip_rect(text_rect.expand2(vec2(12.0, 0.0)));
        let out = egui::ScrollArea::vertical()
            .id_salt(("terms", &lang))
            .auto_shrink([false, false])
            .max_width(text_rect.width())
            .max_height(text_rect.height())
            .show(&mut body, |ui| {
                ui.set_width(text_rect.width() - 14.0);
                ui.add_space(theme::S3);
                crate::terms::show(ui, md, text_rect.width() - 14.0);
                ui.add_space(theme::S5);
            });
        let at_end = out.state.offset.y + out.inner_rect.height() >= out.content_size.y - 8.0;
        if at_end {
            self.terms_at_end = true;
        }
        // Fade the bottom edge of the text while there is more to read.
        if !at_end {
            let fade = Rect::from_min_max(
                egui::pos2(text_rect.left(), text_rect.bottom() - 36.0),
                text_rect.max,
            );
            let mut mesh = egui::epaint::Mesh::default();
            mesh.colored_vertex(fade.left_top(), egui::Color32::TRANSPARENT);
            mesh.colored_vertex(fade.right_top(), egui::Color32::TRANSPARENT);
            mesh.colored_vertex(fade.right_bottom(), color::BG);
            mesh.colored_vertex(fade.left_bottom(), color::BG);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            ui.painter().add(mesh);
        }
        // Bottom bar.
        let bar = Rect::from_min_max(
            egui::pos2(left, full.bottom() - bar_h),
            egui::pos2(left + w, full.bottom()),
        );
        ui.painter().line_segment(
            [bar.left_top(), bar.right_top()],
            theme::stroke(1.0, color::LINE),
        );
        let mut b = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(vec2(0.0, 18.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if self.terms_viewing {
            let close = self.tr.t("gui-close");
            if Button::new(&close, Kind::Primary).show(&mut b).clicked() {
                self.terms_viewing = false;
            }
            return;
        }
        let accept = self.tr.t("gui-terms-accept");
        let quit = self.tr.t("gui-terms-quit");
        let ready = self.terms_at_end;
        b.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if Button::new(&accept, Kind::Primary)
                .icon(icon::CHECK)
                .enabled(ready)
                .show(ui)
                .clicked()
            {
                match self.backend.mode.env().and_then(|env| {
                    phoecord_installer::terms::accept(
                        &env,
                        phoecord_installer::terms::TERMS_VERSION,
                    )
                }) {
                    Ok(()) => {
                        self.terms_needed = false;
                        motion::forget(&ctx, Id::new("tab-enter"));
                    }
                    Err(e) => {
                        let t = self.tr.f("gui-pkg-err-io", &[("why", &format!("{e:#}"))]);
                        self.toast(&ctx, t, Tone::Danger);
                    }
                }
            }
            if Button::new(&quit, Kind::Ghost).show(ui).clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            // On narrow windows the hint would run into the language list; the dimmed
            // Accept and the fading text say the same there.
            if !ready && bar.width() >= 600.0 {
                widgets::caption(ui, self.tr.t("gui-terms-scroll"));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let width = ui.available_width().min(LIST_W);
                if self.language_list(ui, "terms-lang", width) {
                    self.terms_at_end = false;
                }
            });
        });
    }
}
