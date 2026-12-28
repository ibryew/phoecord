//! Every desktop locator on real Phoenix executables, offline. Runs only when
//! `PHOECORD_PHOENIX_EXE` names one or more local `Discord.exe` files (separated like `PATH`), and
//! the core targets on Linux builds when `PHOECORD_PHOENIX_ELF` names `bin/discord-phoenix` files:
//! client binaries never go into the repository, so without them the tests pass without reading
//! anything.

#![cfg(all(feature = "file", desktop_locators))]

use phoecord_sigs::{
    check,
    file::BinaryFile,
    index::{Index, Isa},
};

#[test]
fn every_desktop_locator_finds_its_target_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let image = parsed.image();
        let ix = Index::new(image, Isa::X86_64 { win64: true });
        let (lines, targets) = check::desktop(image, &ix);
        let missed: Vec<_> = lines
            .iter()
            .filter_map(|(n, r)| r.as_ref().err().map(|why| format!("{n}: {why}")))
            .collect();
        assert!(missed.is_empty(), "{name}: {missed:#?}");
        assert!(targets.http.is_ok() && targets.frames.is_ok(), "{name}");
    }
}

/// Linux Phoenix (task 3.4.2): the targets a full start rests on ([`Targets::core_found`]) are
/// found; some plugin locators still miss there (`docs/research/phoenix-linux.md`).
#[test]
fn the_core_targets_are_found_on_the_given_linux_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ELF") else {
        eprintln!("PHOECORD_PHOENIX_ELF is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa();
        assert_eq!(isa, Some(Isa::X86_64 { win64: false }), "{name}");
        let image = parsed.image();
        let ix = Index::new(image, Isa::X86_64 { win64: false });
        let targets = phoecord_sigs::targets::Targets::locate(&ix);
        assert!(targets.core_found(), "{name}: {:#?}", targets.report());
        // Translate's toolbar button (P.96) is optional: only say whether this build has it.
        let toolbar = targets
            .hover_bar
            .as_ref()
            .map(|h| h.mount.is_some() && h.node_component.is_some());
        eprintln!("{name}: message toolbar node ABI {toolbar:?}");
    }
}

/// MessageClickActions (#1183): where the `App` keeps its reference counts is found on each given
/// build that has the reply and edit commands (`+0x68` on every one read, Windows and Linux).
#[test]
fn the_apps_reference_counts_are_found_on_the_given_builds() {
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        let found = match phoecord_sigs::locate::chat::pane_commands(&ix) {
            Ok(found) => found,
            Err(e) => {
                eprintln!("{name}: no commands ({e})");
                continue;
            }
        };
        eprintln!("{name}: reference counts at {:x?}", found.ref_counts);
        // Any other value is another map of the `App`: the focus handles were taken once.
        assert_eq!(found.ref_counts, Some(0x68), "{name}");
    }
}

/// RadialStatus (P.85): the avatar's status byte is found next to its size byte on each given
/// build (`+0x178` before `+0x179` on 0.1.0.2498).
#[test]
fn the_avatars_status_byte_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let layout = phoecord_sigs::table::elements::avatar_layout(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!(
            "{name}: size byte {:#x}, status byte {:x?}",
            layout.size_at, layout.status_at
        );
        assert_eq!(layout.status_at, Some(layout.size_at - 1), "{name}");
    }
}

/// MentionAvatars (P.36): the markup walk, its run push with a user link (two calls on
/// 2.0.101321), its inline item push and the custom emoji URL are found, each with the arguments
/// the hooks take. Read on Stable 2.0.101321 and 2.0.101652, where all of them must be found; on another build
/// (0.1.0.2498 has the walk but no inline push it calls) a miss is printed and skipped.
#[test]
fn the_mention_avatars_targets_are_found_on_the_given_builds() {
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        let stable = name.contains("phoenix-2.0.");
        let found = match phoecord_sigs::locate::mention_avatars::mention_avatars(&ix) {
            Ok(found) => found,
            Err(why) if !stable => {
                eprintln!("{name}: no mention avatars ({why})");
                continue;
            }
            Err(why) => panic!("{name}: {why}"),
        };
        eprintln!("{name}: mention avatars {found:x?}");
        assert!(found.user_runs >= 1, "{name}");
        let distinct = [
            found.walk,
            found.run_push,
            found.inline_push,
            found.emoji_url,
        ];
        for (i, a) in distinct.iter().enumerate() {
            assert!(!distinct[i + 1..].contains(a), "{name}: {found:x?}");
        }
    }
}

/// PlainFolderIcon (P.67): the server folder grid and what its hook calls are found with the
/// Win64 arguments the hook takes (ten, or twelve with the badge's name), a mask buffer size it
/// knows and an image layer kind, its drop of a layer's picture, its icon resolver, and the
/// folder renderer's call of the open folder's glyph (a closed folder is drawn with it). Read on
/// Stable 2.0.101321 and 2.0.101652 and on 0.1.0.2498 (it found all three; give the exes that are on
/// disk, `PHOECORD_PHOENIX_EXE` takes several). 0.1.0.2208's GPUI layouts are not found, so it is
/// skipped there.
#[test]
fn the_server_folder_grid_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let gpui = phoecord_sigs::locate::gpui::gpui(&ix);
        if let Err(why) =
            gpui.and_then(|g| phoecord_sigs::locate::gpui_layout::gpui_layouts(&ix, &g))
        {
            eprintln!("{name}: no GPUI layouts ({why}), no folder grid");
            continue;
        }
        let found = phoecord_sigs::locate::folder_icon::checked(&ix)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        eprintln!("{name}: folder grid {found:x?}");
        let args = if found.takes_name { 12 } else { 10 };
        assert_eq!(found.args, Some(args), "{name}");
        assert_eq!(found.layout.source, 0x20, "{name}");
        assert!(found.layout.image != 0, "{name}");
        // The detour takes over the grid's `layer` call and drops the layer it replaces.
        assert!(
            found.drop_source.is_some_and(|at| at != found.layer),
            "{name}"
        );
        // The resolver the detour answers with the picture, so every server pushes a layer.
        assert!(found.icon_source.is_some(), "{name}");
        eprintln!("{name}: glyph {:x?}", found.glyph);
        // The renderer draws an open folder with the glyph builder, which a hook draws a closed
        // folder with, into the slot the grid's result goes to.
        let glyph = found
            .glyph
            .unwrap_or_else(|| panic!("{name}: no glyph call"));
        assert!(glyph.glyph != found.grid, "{name}");
        // The renderer is the grid's caller, not the grid.
        assert!(
            !(glyph.caller.0..glyph.caller.1).contains(&found.grid),
            "{name}"
        );
        assert!(
            glyph.out != glyph.props && glyph.props != glyph.cx_ref,
            "{name}"
        );
    }
}

/// NoSystemBadge (P.64): the `ITaskbarList3::SetOverlayIcon` wrapper and the tray picture picker
/// with its unread state are found on Discord 2.0.x (read on Stable 2.0.101652). 0.1.0.2498 has the
/// wrapper but picks the tray picture inline in its tray update, so its miss there is printed; a
/// picker found without the wrapper fails.
#[test]
fn the_system_badge_hooks_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let overlay = phoecord_sigs::locate::system_badge::taskbar_overlay(&ix);
        let tray = phoecord_sigs::locate::system_badge::tray_icon(&ix);
        eprintln!("{name}: taskbar overlay {overlay:x?}, tray icon {tray:x?}");
        if let Ok(t) = &tray {
            assert!(
                overlay.is_ok(),
                "{name}: a tray picker without the overlay wrapper"
            );
            assert_ne!(t.unread, t.plain, "{name}");
        }
    }
}

/// The animated background: the drawing of a frame, whose background argument the loader changes, is
/// found on Discord 2.0.102170 and later for Windows.
#[test]
fn the_frame_drawing_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let draw = phoecord_sigs::locate::frame_draw::frame_draw(&ix);
        eprintln!("{name}: frame drawing {draw:x?}");
        assert!(draw.is_ok(), "{name}: {draw:?}");
    }
}

/// NoMosaic (2.4.15): the mosaic's item stride covers every field it reads of an item. On Stable
/// 2.0.101652 the stride of another list (0x238) was taken for the items' (0x2d8), and Discord
/// aborted when a message with several pictures was drawn. The values are printed
/// (`--nocapture`).
#[test]
fn the_mosaic_item_stride_covers_the_item_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = phoecord_sigs::locate::mosaic::mosaic(&ix);
        eprintln!("{name}: mosaic {found:x?}");
        let mosaic = found.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(mosaic.stride >= 0x100, "{name}: {mosaic:x?}");
    }
}

/// VoiceChatDoubleClick (P.74): one join function with the channel id at argument 1 on Phoenix
/// 2.0.x. The RVAs are printed (`--nocapture`) for the live check.
#[test]
fn the_voice_join_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = phoecord_sigs::locate::voice_join::voice_join(&ix)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        eprintln!("{name}: voice join {found:x?}");
        assert_eq!(found.channel_arg, 1, "{name}");
        assert!(
            !found.joins.is_empty() && found.joins.len() <= 4,
            "{name}: {found:x?}"
        );
    }
}

/// PlatformIndicators' phone in every status: the avatar picks the kind of its mark once on each
/// given build, and the patch rewrites the test of the status there with one store.
#[test]
fn the_phone_mark_patch_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let patch = phoecord_sigs::locate::phone_mark::any_status(&ix)
            .unwrap_or_else(|e| panic!("{name}: phone_mark: {e}"));
        eprintln!("{name}: phone_mark at {:#x}: {patch:02x?}", patch.site);
        assert!(patch.site % 64 + 4 <= 64, "{name}");
        // The second avatar was read on 2.0.102170 only: older builds may not have it.
        match phoecord_sigs::locate::phone_mark::any_status_view(&ix) {
            Ok(view) => {
                eprintln!("{name}: phone_mark_view at {:#x}: {view:02x?}", view.site);
                assert!(view.site % 64 + 4 <= 64, "{name}");
            }
            Err(e) => eprintln!("{name}: phone_mark_view: {e}"),
        }
        match phoecord_sigs::locate::phone_mark::mark_shape(&ix) {
            Ok(shape) => eprintln!("{name}: mark_shape at {shape:#x}"),
            Err(e) => eprintln!("{name}: mark_shape: {e}"),
        }
        let rest = phoecord_sigs::locate::phone_mark::mark_at_rest(&ix)
            .unwrap_or_else(|e| panic!("{name}: mark_at_rest: {e}"));
        eprintln!("{name}: mark_at_rest at {rest:#x}");
    }
}

/// ColorSighted (P.59): the function that cuts a status mark at rest and the geometry function of
/// its animation are found exactly once on each given build; the patches rewrite the first one's
/// `movzx eax, dl` and the second one's `mov ebx, r8d` and `test r8b, r8b`.
#[test]
fn the_status_shape_patches_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let image = parsed.image();
        let ix = Index::new(image, Isa::X86_64 { win64: true });
        let (_, targets) = check::desktop(image, &ix);
        let found = targets
            .tweaks
            .status_shape
            .unwrap_or_else(|e| panic!("{name}: status_shape: {e}"));
        let [hole, kept, tested] = found[..] else {
            panic!("{name}: {} patches, not 3", found.len());
        };
        eprintln!(
            "{name}: status_shape at {:#x}, {:#x} and {:#x}",
            hole.site, kept.site, tested.site
        );
        assert_eq!(hole.shipped(), [0x0F, 0xB6, 0xC2, 0x48], "{name}");
        assert_eq!(hole.patched(), [0x31, 0xC0, 0x90, 0x48], "{name}");
        assert_eq!(kept.shipped(), [0x44, 0x89, 0xC3, 0x48], "{name}");
        assert_eq!(kept.patched(), [0x31, 0xDB, 0x90, 0x48], "{name}");
        assert_eq!(tested.shipped(), [0x45, 0x84, 0xC0, 0x40], "{name}");
        assert_eq!(tested.patched(), [0x45, 0x31, 0xC0, 0x40], "{name}");
        assert_eq!(tested.site, kept.site + 6, "{name}");
        // One store has to write each of them (the loader's `one_line`).
        for patch in [hole, kept, tested] {
            assert!(
                patch.site % 64 + patch.len <= 64,
                "{name}: {:#x}",
                patch.site
            );
        }
    }
}

/// ShowAllMessageButtons: the `and` with the row's Shift mark is found exactly once on each given
/// build, with the register and offsets of 2.0.101989 or others, and one store can write its patch.
#[test]
fn the_message_buttons_patch_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let patch = phoecord_sigs::locate::message_buttons::expanded_patch(&ix)
            .unwrap_or_else(|e| panic!("{name}: message_buttons: {e}"));
        eprintln!(
            "{name}: message_buttons at {:#x}: {:02x?} -> {:02x?}",
            patch.site,
            &patch.shipped[..patch.len],
            &patch.patched[..patch.len]
        );
        assert_eq!(patch.len, 4, "{name}");
        assert_eq!(patch.patched[..2], [0x0F, 0x1F], "{name}");
        assert!(patch.site % 64 + patch.len <= 64, "{name}");
    }
}

/// The roles section's builder (P.58) is found on every given build, once: the one function
/// loading "Collapse Roles" on a build whose toggle is whole, the toggle's caller's caller on a
/// build that splits it off (Stable 2.0.101321, whose builder reads 13 arguments), and never the
/// toggle itself. It never reads more arguments than the view wrap passes on.
#[test]
fn the_profile_roles_builder_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = phoecord_sigs::locate::profile_roles::roles_section(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let builder = ix.func(found).unwrap();
        assert!(
            phoecord_sigs::locate::stack_arity(&ix, &builder)
                .is_none_or(|args| args <= phoecord_sigs::locate::profile_roles::VIEW_WRAP_ARGS),
            "{name}: {found:#x} reads more arguments than the view wrap passes on"
        );
        let toggle = ix.literal(b"Collapse Roles").one("toggle").unwrap();
        assert_ne!(found, toggle.start, "{name}: the toggle is not the builder");
        // The builder is a whole function that reaches the toggle through its callees.
        assert!(
            ix.func(found).is_ok_and(|f| f.size() >= 0x400),
            "{name}: {found:#x} is too small to be the builder"
        );
    }
}

/// The profile's roles section names its member (P.1, P.58): the server at the view's start and the
/// viewed user's id, which the builder of every 2.0.x build reads from the view (`+0x22e0` on
/// Stable 2.0.101321, `+0x2660` on 2.0.101989 for Windows, `+0x2630` for Linux).
#[test]
fn the_profile_roles_member_is_found_on_the_given_builds() {
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        let found = phoecord_sigs::locate::profile_roles::roles_member(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("{name}: {found:x?}");
        assert_eq!(found.guild, 0, "{name}");
        let win64 = isa == Isa::X86_64 { win64: true };
        for (build, on, user) in [
            ("2.0.101321", true, 0x22e0),
            ("2.0.101989", true, 0x2660),
            ("2.0.101989", false, 0x2630),
        ] {
            let same = on == win64 && name.contains(build);
            assert!(!same || found.user == user, "{name}");
        }
    }
}

/// The member list's platform icons on Discord 2.0.x: wherever a build's rows are UI nodes, the
/// node SVG leaf is found with them (0.1.0.2498's rows are GPUI views and are skipped).
#[test]
fn the_member_nodes_have_their_icon_leaf_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let Ok(nodes) = phoecord_sigs::table::views::member_nodes(&ix, &|at| at) else {
            eprintln!("{name}: the member rows are not UI nodes");
            continue;
        };
        let svg = nodes
            .svg
            .unwrap_or_else(|| panic!("{name}: no node SVG leaf"));
        eprintln!("{name}: {svg:x?}");
        assert!(svg.color + 8 <= svg.size && svg.size <= 0x100, "{name}");
        eprintln!("{name}: {:x?}", nodes.phones);
    }
}

/// IrcColors and the header marks on Discord 2.0.x: wherever a build's message headers are UI
/// nodes, each name call is a `call rel32` (what the hook points elsewhere), and the text
/// functions and a name colour producer are found with them.
#[test]
fn the_header_nodes_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let image = parsed.image();
        let ix = Index::new(image, Isa::X86_64 { win64: true });
        let Ok(nodes) = phoecord_sigs::table::views::header_nodes(&ix, &|at| at) else {
            eprintln!("{name}: the message headers are not UI nodes");
            continue;
        };
        eprintln!("{name}: {nodes:x?}");
        assert!(!nodes.sites.is_empty(), "{name}: no name call");
        for &site in &nodes.sites {
            let code = image
                .read(site, 5)
                .unwrap_or_else(|| panic!("{name}: {site:#x}"));
            assert_eq!(code[0], 0xE8, "{name}: {site:#x} is not a call rel32");
            let rel = i32::from_le_bytes(code[1..5].try_into().unwrap());
            let target = (site + 5).wrapping_add_signed(rel as isize);
            assert_eq!(
                target, nodes.child_node,
                "{name}: {site:#x} calls {target:#x}"
            );
        }
        assert!(nodes.text.is_some(), "{name}: no text functions");
        assert!(
            !nodes.name_color.is_empty(),
            "{name}: no name colour producer"
        );
    }
}

/// IrcColors on Discord 2.0.x: the message serializer names where a message keeps its id and its
/// author, and the author's `User` its id (Stable 2.0.101321 and 2.0.101652: `id` +0x1e8,
/// `guild_id` +0, `author` +0x1d0, the user +0x10 into it, its id +0x28).
#[test]
fn the_message_author_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = phoecord_sigs::locate::message_author::message_author(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("{name}: {found:x?}");
        assert!(found.user <= 0x40, "{name}");
        assert_ne!(found.author, found.message_id, "{name}");
    }
}

/// Every view's render is found from its type on each given 2.0.x build, but for three no build
/// has in that shape; the video view's is the function drawing it, not the helper its closures call
/// the same way; and the media viewer's zoom and pan are read (Windows Canary from 2.0.101722
/// animates both in one function).
#[test]
fn the_view_renders_are_found_on_the_given_builds() {
    const ELSEWHERE: [&str; 3] = [
        "member_row_render",
        "video_player_render",
        "voice_message_render",
    ];
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let gpui = phoecord_sigs::locate::gpui::gpui(&ix).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (render, view) in phoecord_sigs::locate::views::VIEW_TYPES {
            let found =
                phoecord_sigs::locate::views::view_render(&ix, view.as_bytes(), gpui.div_into_any);
            eprintln!("{name}: {render} {found:x?}");
            assert!(
                found.is_ok() || ELSEWHERE.contains(render),
                "{name}: {render}: {found:?}"
            );
            if *render == "video_view_render" {
                let drawn = ix
                    .text(b"video-view-drawn")
                    .into_iter()
                    .flat_map(|hit| {
                        ix.loaders(hit..hit + 1)
                            .iter()
                            .map(|f| f.start)
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                assert_eq!(found.map(|at| vec![at]), Ok(drawn), "{name}");
            }
        }
        let viewer = phoecord_sigs::table::views::viewer_layout(&ix);
        eprintln!("{name}: {viewer:x?}");
        assert!(viewer.is_ok(), "{name}: {viewer:?}");
    }
}

/// HideNitroClutter: each row above the DM list has one slot, and both quest card views one
/// render, on each given Linux build.
#[test]
fn the_home_rows_and_the_quest_card_are_found_on_the_given_linux_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ELF") else {
        eprintln!("PHOECORD_PHOENIX_ELF is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: false });
        let targets = phoecord_sigs::targets::Targets::locate(&ix);
        let t = &targets.tweaks;
        for (row, found) in [
            ("nitro", &t.nav_nitro),
            ("shop", &t.nav_shop),
            ("quests", &t.nav_quests),
            ("icymi", &t.nav_icymi),
        ] {
            eprintln!("{name}: {row} {found:x?}");
            assert!(found.is_ok(), "{name}: {row}: {found:?}");
        }
        for view in ["quest_bar_render", "quest_bar_bounty_render"] {
            let found = targets
                .view_renders
                .iter()
                .find(|(n, _)| n == view)
                .map(|(_, f)| f.clone());
            eprintln!("{name}: {view} {found:x?}");
            assert!(matches!(found, Some(Ok(_))), "{name}: {view}: {found:?}");
        }
    }
}

/// The element ID recorder (`hooks::element_ids`, from the reference mod's element rules): GPUI's container
/// layout and the window's ID stack are found on each given Windows build, with an ID stack of
/// `ElementId`-sized entries, both `ElementId` name variants, and the `ElementId` inside the
/// `Div`'s `Interactivity`. Read on Stable 2.0.101321; on another build a miss is printed and
/// skipped unless it is a 2.0.x one.
#[test]
fn the_element_layout_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        element_ids_on(&name, &ix, name.contains("phoenix-2.0."));
    }
}

/// [`the_element_layout_is_found_on_the_given_builds`] on Linux builds (System V).
#[test]
fn the_element_layout_is_found_on_the_given_linux_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ELF") else {
        eprintln!("PHOECORD_PHOENIX_ELF is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: false });
        element_ids_on(&name, &ix, true);
    }
}

fn element_ids_on(name: &str, ix: &Index<'_>, must: bool) {
    let found = match phoecord_sigs::locate::elements::element_ids(ix) {
        Ok(found) => found,
        Err(why) if !must => {
            eprintln!("{name}: no element layout ({why})");
            return;
        }
        Err(why) => panic!("{name}: {why}"),
    };
    eprintln!("{name}: element ids {found:x?}");
    let layout = found.layout;
    let stack = layout.id_stack;
    assert!(
        stack.inline > 1 && stack.entry % 8 == 0,
        "{name}: {stack:x?}"
    );
    assert_eq!(
        stack.capacity,
        stack.data + stack.inline * stack.entry,
        "{name}"
    );
    let [(name_tag, name_at), (named_tag, named_at)] = layout.names;
    assert_ne!(name_tag, named_tag, "{name}");
    for at in [name_at, named_at] {
        assert!(at + 24 <= stack.entry, "{name}: a name at {at:#x}");
    }
    assert_ne!(layout.div_layout, layout.children_layout, "{name}");
}

/// Element rules (from the reference mod's): everything they hook and write is found on each given Windows
/// build, the optional parts too, `add_fonts` and `name_font`. Read on Stable 2.0.101321; on another build a
/// miss is printed and skipped unless it is a 2.0.x one.
#[test]
fn the_element_rules_targets_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        element_rules_on(&name, &ix, name.contains("phoenix-2.0."));
    }
}

/// [`the_element_rules_targets_are_found_on_the_given_builds`] on Linux builds (System V).
#[test]
fn the_element_rules_targets_are_found_on_the_given_linux_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ELF") else {
        eprintln!("PHOECORD_PHOENIX_ELF is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: false });
        element_rules_on(&name, &ix, true);
    }
}

/// The element rules' redraw of cached views: GPUI's inlined `Window::refresh` (its
/// `refreshing` flag, the invalidator and `set_dirty`) is found on each given Windows build. Read
/// on Stable 2.0.101321 (`set_dirty` `0x149b74780` at its image base, invalidator `+0x37a8`,
/// refreshing `+0x4146`); on another build a miss is printed and skipped unless it is a 2.0.x one.
#[test]
fn the_window_refresh_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = match phoecord_sigs::locate::frames::window_refresh(&ix) {
            Ok(found) => found,
            Err(why) if !name.contains("phoenix-2.0.") => {
                eprintln!("{name}: no window refresh ({why})");
                continue;
            }
            Err(why) => panic!("{name}: {why}"),
        };
        eprintln!("{name}: window refresh {found:x?}");
        assert!(ix.image.is_code(found.set_dirty), "{name}");
        assert_ne!(found.invalidator, found.refreshing, "{name}");
        if name.contains("phoenix-2.0.101321") {
            assert_eq!(
                (found.invalidator, found.refreshing),
                (0x37a8, 0x4146),
                "{name}"
            );
        }
    }
}

/// The panel's height the sidebar's lists leave room for (`locate::panel_height`) is found on each
/// given Windows build. Read on Stable 2.0.101989: the fourth argument after the return slot, the
/// extra at `+0x68`, the shared height at `+0x60` and `+0x78` of the first argument's struct. On
/// another build a miss is printed and skipped: only the lists' room for the card goes with it.
#[test]
fn the_panel_height_is_found_on_the_given_builds() {
    use phoecord_sigs::locate::{panel_height::panel_height, user_panel::user_panels};
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = match user_panels(&ix).and_then(|p| panel_height(&ix, p.render)) {
            Ok(found) => found,
            Err(why) if !name.contains("phoenix-2.0.101989") => {
                eprintln!("{name}: no panel height ({why})");
                continue;
            }
            Err(why) => panic!("{name}: {why}"),
        };
        eprintln!("{name}: panel height {found:x?}");
        assert!(ix.image.is_code(found.scale), "{name}");
        if name.contains("phoenix-2.0.101989") {
            assert_eq!(
                (found.state_arg, found.extra, found.height, found.shared),
                (4, 0x68, 0x60, 0x78),
                "{name}"
            );
        }
    }
}

fn element_rules_on(name: &str, ix: &Index<'_>, must: bool) {
    use phoecord_sigs::locate::{add_fonts, elements::element_rules, name_font};
    let found = match element_rules(ix) {
        Ok(found) => found,
        Err(why) if !must => {
            eprintln!("{name}: no element rules ({why})");
            return;
        }
        Err(why) => panic!("{name}: {why}"),
    };
    eprintln!("{name}: element rules {found:#x?}");
    let fonts = add_fonts(ix);
    eprintln!("{name}: add_fonts {fonts:x?}");
    let named = name_font(ix);
    eprintln!("{name}: name_font {named:x?}");
    if !must {
        return;
    }
    assert!(fonts.is_ok(), "{name}: {fonts:?}");
    assert!(named.is_ok(), "{name}: {named:?}");
    let styles = found.styles;
    assert_ne!(styles.style, styles.hover, "{name}");
    assert!(
        styles.style.max(styles.hover) + 8 <= found.div.interactivity_size,
        "{name}"
    );
    assert_eq!(found.div.base_style, styles.style, "{name}");
    for (part, ok) in [
        ("svg", found.svg.as_ref().err()),
        ("nodes", found.nodes.as_ref().err()),
        ("paints", found.paints.as_ref().err()),
    ] {
        assert!(ok.is_none(), "{name}: {part}: {ok:?}");
    }
    let code = found.code();
    let mut starts = code.iter().map(|&(_, at)| at).collect::<Vec<_>>();
    starts.sort_unstable();
    starts.dedup();
    assert_eq!(starts.len(), code.len(), "{name}: {code:x?}");
}

/// The element ID recorder's bounds (layout bounds): GPUI's `TaffyLayoutEngine::layout_bounds`
/// is the one function that can panic in GPUI's `taffy.rs` and calls itself (`0x149d83c50` on
/// Stable 2.0.101321, image base `0x140000000`).
#[test]
fn the_layout_bounds_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let found = phoecord_sigs::locate::elements::layout_bounds(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("{name}: layout bounds {found:#x}");
    }
}

/// Task 2.4.34: the context menus' hook sites on each given build. Where the builders inline
/// `Vec<MenuItem>::push` (Stable 2.0.101652) the message menu still decodes, with its push the
/// grow of a full Vec, and the user and channel menus' rows passes and the channel menu's anchor
/// are found; 2.0.101321 finds them too.
#[test]
fn the_context_menus_hook_sites_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let menu = phoecord_sigs::locate::menu::message_context_menu(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!(
            "{name}: records {:#x}, push {:#x} (grows: {})",
            menu.layout.size, menu.vec_push, menu.push_grows
        );
        phoecord_sigs::table::menus::build_call(&ix, menu.build_fn)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let names = phoecord_sigs::table::menus::target_names(&ix, &|a| a);
        for wanted in ["user_menu_rows", "channel_menu_rows", "channel_menu_anchor"] {
            let (_, found) = names
                .iter()
                .find(|(n, _)| n == wanted)
                .unwrap_or_else(|| panic!("{name}: {wanted} not reported"));
            assert!(found.is_ok(), "{name}: {wanted}: {found:?}");
        }
        // A DM row's own menu builder (2.0.101989, #1136): found once the records are 0x220
        // bytes (older builds build DM rows' menus with the user builder), or, since Canary
        // 2.0.102037, the row's own function that builds it in place.
        let [dm, inline] = ["dm_menu_builder", "dm_menu_inline"].map(|wanted| {
            let (_, found) = names
                .iter()
                .find(|(n, _)| n == wanted)
                .unwrap_or_else(|| panic!("{name}: {wanted} not reported"));
            eprintln!("{name}: {wanted} {found:x?}");
            found
        });
        if menu.layout.size >= 0x220 {
            assert!(
                dm.is_ok() != inline.is_ok(),
                "{name}: not one DM menu: {dm:?}, {inline:?}"
            );
        }
    }
}

/// PinDMs' group chats (#1584): a group chat's menu builder and its "Edit Group" handler are
/// found on each given Windows and Linux build whose menu records are 0x220 bytes or more.
#[test]
fn the_group_chat_menu_is_found_on_the_given_builds() {
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed
            .desktop_isa()
            .unwrap_or_else(|| panic!("{name}: not a desktop client"));
        let ix = Index::new(parsed.image(), isa);
        let menu = phoecord_sigs::locate::menu::message_context_menu(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        if menu.layout.size < 0x220 {
            continue;
        }
        let group = phoecord_sigs::table::menus::group_menu(&ix, &menu)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("{name}: {group:x?}");
    }
}

/// RoleColorEverywhere's `memberList` (P.57): the member list's role group header builder is found
/// through the item builder's `member-group-host-{}-{}` and the members label it formats, and it
/// reads the header's colour at `channels-default`'s palette slot. Stable 2.0.x only; builds
/// whose member list is not a node tree are skipped with a printed reason.
#[test]
fn the_member_list_header_builder_is_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed
            .desktop_isa()
            .unwrap_or_else(|| panic!("{name}: not a desktop client"));
        let ix = Index::new(parsed.image(), isa);
        let stable = name.contains("phoenix-2.0.") || name.contains("2.0.");
        let found = match phoecord_sigs::locate::member_header::member_header(&ix) {
            Ok(found) => found,
            Err(why) if !stable => {
                eprintln!("{name}: no member list header ({why})");
                continue;
            }
            Err(why) => panic!("{name}: {why}"),
        };
        eprintln!("{name}: member list header {found:x?}");
        assert_ne!(found.items, found.builder, "{name}");
        assert_eq!(found.args, 12, "{name}: {found:x?}");
        assert_ne!(found.theme, found.builder, "{name}");
    }
}

/// Element rules' `::icon`: `paint_svg` is found and its color told on each given build, by the
/// eighth argument on Stable 2.0.101989, which has nine, and the seventh on the builds of
/// eight. The paints are printed (`--nocapture`).
#[test]
fn the_icon_paint_and_its_color_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let paints =
            phoecord_sigs::locate::paint::paints(&ix).unwrap_or_else(|why| panic!("{name}: {why}"));
        eprintln!("{name}: {paints:x?}");
        assert!(paints.svg.is_some(), "{name}: {paints:x?}");
        assert!(matches!(paints.subject[2], 6 | 7), "{name}: {paints:x?}");
    }
}

/// NotificationVolume (P.103): the sound commands' sender and layout are found on each given
/// build, Windows or Linux, and every field lies inside a command.
#[test]
fn the_sound_commands_are_found_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().unwrap_or_else(|| panic!("{name}"));
        let ix = Index::new(parsed.image(), isa);
        let found = phoecord_sigs::locate::sounds::sound_commands(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("{name}: {found:x?}");
        assert!(found.play.name + 24 <= 0x80 && found.play.volume + 4 <= 0x80);
        assert!(found.ring.name + 16 <= 0x80 && found.ring.volume + 4 <= 0x80);
        assert_ne!(found.play.tag, found.ring.tag);
        assert!(found.secret_tones, "{name}");
    }
}

/// InstantScreenshare (P.94): the client's Go Live start and stop, and its mute and deafen. Prints what each given build
/// has; a build without it keeps the feature off, so a miss is no failure.
#[test]
fn go_live_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let go = phoecord_sigs::locate::go_live::go_live(&ix);
        eprintln!("{name}: {go:x?}");
        if let Ok(go) = &go {
            let cameras = phoecord_sigs::locate::go_live::cameras(&ix, go);
            eprintln!("{name}: {cameras:x?}");
        }
        let mute = phoecord_sigs::locate::self_mute::self_mute(&ix);
        eprintln!("{name}: {mute:x?}");
        if let (Ok(go), Ok(mute)) = (&go, &mute) {
            assert_eq!(go.connection, mute.connection, "{name}");
        }
    }
}

/// WebScreenShare (P.104): what a stream's quality and sound go through is found on each given build.
#[test]
fn the_stream_policy_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().unwrap_or_else(|| panic!("{name}"));
        if isa != (Isa::X86_64 { win64: true }) {
            continue;
        }
        let ix = Index::new(parsed.image(), isa);
        let found = phoecord_sigs::locate::stream_policy::stream_policy(&ix);
        eprintln!("{name}: {found:x?}");
        assert!(
            found.as_ref().is_ok_and(|found| found.sound.is_ok()),
            "{name}: {found:?}"
        );
    }
}

/// Message alerts (#1096): the access module's hold is found on each given build. Prints it; a
/// build without it keeps the client's own answer.
#[test]
fn the_alert_hold_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let hold = phoecord_sigs::locate::alert_hold::alert_hold(&ix);
        eprintln!("{name}: {hold:x?}");
        assert!(hold.is_ok(), "{name}: {hold:?}");
    }
}

/// The client page PhoeCord's settings pages are shown on is found on each given build (28 on
/// Stable 2.0.101989 and 2.0.102170, 25 on Canary 2.0.102020 to 2.0.102196).
#[test]
fn the_settings_carrier_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let ix = Index::new(parsed.image(), Isa::X86_64 { win64: true });
        let section = phoecord_sigs::locate::settings::settings_section(&ix)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let carrier = phoecord_sigs::locate::settings::settings_carrier(&ix, &section);
        eprintln!("{name}: {carrier:?}");
        assert!(carrier.is_ok(), "{name}: {carrier:?}");
    }
}

/// The message box (CtrlEnterSend, P.87) read from the field's render alone, as on Canary
/// 2.0.102201, which has no mention action any more: on every build that still has the action,
/// both ways name the same render and editor.
#[test]
fn the_message_box_is_read_from_its_render_on_the_given_builds() {
    use phoecord_sigs::locate::gpui::composer_input::{message_box, message_box_drawn};
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        let found = message_box(&ix).unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("{name}: {found:x?}");
        if !found.bar {
            assert_eq!(message_box_drawn(&ix), Ok(found), "{name}");
        }
    }
}

/// A server folder's drawing function read from its menu's id, as on Canary 2.0.102209, where no
/// code loads `rail-folder` any more: on every build that still loads it, both ids name the same
/// one function.
#[test]
fn the_folder_menu_id_names_the_folder_renderer_on_the_given_builds() {
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        let loaders = |id: &[u8]| {
            let sites = ix
                .text(id)
                .into_iter()
                .flat_map(|at| ix.loads_of(at..at + 1))
                .map(|(site, _)| site)
                .collect::<Vec<_>>();
            ix.funcs(sites)
                .iter()
                .map(|func| func.start)
                .collect::<Vec<_>>()
        };
        let (folder, menu) = (loaders(b"rail-folder"), loaders(b"folder-menu"));
        eprintln!("{name}: rail-folder {folder:x?}, folder-menu {menu:x?}");
        assert_eq!(menu.len(), 1, "{name}");
        if !folder.is_empty() {
            assert_eq!(folder, menu, "{name}");
        }
        let item = phoecord_sigs::locate::rail::item(&ix).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            ix.func(menu[0]).is_ok_and(|func| func.start == item
                || func.callers().iter().all(|caller| caller.start == item)),
            "{name}"
        );
    }
}

/// The open server's word pair and the VA scaler lookup's skip, as on Linux Canary 2.0.102216,
/// where the rail is loaded again before a call and a failed lookup goes on through its own copy
/// of the skip's way: one of each on every build given, the skip a `jne` made a jump.
#[test]
fn the_open_server_and_the_va_scaler_skip_are_one_place_on_the_given_builds() {
    let Some(builds) = std::env::var_os("PHOECORD_PHOENIX_ELF") else {
        return;
    };
    for path in std::env::split_paths(&builds) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        let open =
            phoecord_sigs::locate::rail::open_server(&ix).unwrap_or_else(|e| panic!("{name}: {e}"));
        let skip =
            phoecord_sigs::locate::video::va_scaler(&ix).unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!(
            "{name}: open server {:#x} +{:#x}, VA scaler skip {:#x}",
            open.item, open.field, skip.site
        );
        assert_eq!(open.field % 8, 0, "{name}");
        assert!(
            matches!(skip.shipped[..skip.len], [0x75] | [0x0F, 0x85]),
            "{name}: {:x?}",
            skip.shipped
        );
    }
}

/// MediaPlaybackSpeed: the video slider's and the voice message button's patches are found, none
/// overlaps another, and each is a store the loader can write whole.
#[test]
fn the_playback_speed_controls_are_found_on_the_given_builds() {
    use phoecord_sigs::locate::playback_speed::{ALLOWED_LEN, video, voice};
    let builds = ["PHOECORD_PHOENIX_EXE", "PHOECORD_PHOENIX_ELF"].map(std::env::var_os);
    for path in builds.iter().flatten().flat_map(std::env::split_paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa().expect("desktop Phoenix build");
        let ix = Index::new(parsed.image(), isa);
        for (what, found) in [("video", video(&ix)), ("voice", voice(&ix))] {
            let mut patches = found.unwrap_or_else(|why| panic!("{name}: {what}: {why}"));
            patches.sort_by_key(|p| p.site);
            for p in &patches {
                eprintln!(
                    "{name}: {what} {:#x} {:02x?} -> {:02x?}",
                    p.site,
                    &p.shipped[..p.len],
                    &p.patched[..p.len]
                );
                assert!(matches!(p.len, 1 | 2 | 4) && p.site % p.len == 0, "{name}");
            }
            for pair in patches.windows(2) {
                assert!(pair[0].site + pair[0].len <= pair[1].site, "{name}");
            }
            if what == "voice" {
                let (first, last) = (patches[0].site, patches[patches.len() - 1].site);
                assert!(last - first < 2 * ALLOWED_LEN + 0x18, "{name}");
            }
        }
    }
}
