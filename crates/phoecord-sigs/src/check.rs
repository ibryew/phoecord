//! Every desktop locator on one x86-64 image, as `phoecord sigs` prints them: the structural
//! locators' own checks, then the in-process transport's targets ([`crate::targets::Targets`]).

use crate::{
    Found,
    image::Image,
    index::Index,
    locate::{self, Family, LOCATORS},
    targets::Targets,
    x86,
};

/// One locator's name and what it found, or why it missed.
pub type Line = (String, Found<String>);

/// Runs every desktop locator on `ix`, an x86-64 image, and the transport targets.
#[allow(clippy::too_many_lines)]
pub fn desktop(image: &Image<'_>, ix: &Index<'_>) -> (Vec<Line>, Targets) {
    let mut lines: Vec<Line> = Vec::new();
    let mut report = |name: &str, found: Found<String>| lines.push((name.to_owned(), found));
    let at = |addr: usize| format!("{addr:#x}");
    let macho = false;
    let registry = ix.registry();
    let gateway_send = locate::gateway::send(ix);
    let ok_hint = gateway_send.as_ref().ok().map(|gw| gw.ok_tag);
    report(
        "gateway registry",
        registry
            .as_ref()
            .map(|registry| format!("{} events", registry.iter().count()))
            .map_err(Clone::clone),
    );
    report(
        "handler ok word",
        registry
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|registry| registry.ok_word_or(image, ix.isa, ok_hint))
            .map(|word| format!("{word:#x}")),
    );
    let abi = x86::Abi::of(image);
    if abi == x86::Abi::Win64 {
        report(
            "Windows restart",
            locate::windows_restart_script(image).map(at),
        );
    }
    let http = locate::http::http_transport(ix);
    report(
        "http transport",
        http.as_ref().map_err(Clone::clone).and_then(|http| {
            locate::entry_moved(image, http.send_fn)
                .map(|_| format!("{} request {:x?}", at(http.send_fn), http.request))
        }),
    );
    report(
        "http responses",
        http.as_ref().map_err(Clone::clone).and_then(|http| {
            http.response
                .clone()
                .map(|layout| format!("{} {layout:x?}", at(http.poll_fn)))
                .map_err(|err| format!("{} {err}", at(http.poll_fn)))
        }),
    );
    report(
        "gateway send",
        gateway_send.as_ref().map_err(Clone::clone).map(|gw| {
            format!(
                "{} ({} slots, ok {:#x})",
                at(gw.start_send_fn),
                gw.start_send_slots.len(),
                gw.ok_tag
            )
        }),
    );
    report(
        "gateway receive",
        locate::gateway::recv(ix).map(|recv| {
            recv.streams
                .iter()
                .map(|stream| format!("{} ({} slots)", at(stream.poll_next), stream.slots.len()))
                .collect::<Vec<_>>()
                .join(", ")
        }),
    );
    report(
        "dispatch observers",
        locate::gateway::dispatch_observers(ix)
            .map(|obs| format!("register {}, lock {:#x}", at(obs.register), obs.lock)),
    );
    report(
        "host allocator",
        match http
            .as_ref()
            .ok()
            .map(|http| (http.host_alloc, http.host_dealloc))
        {
            Some((Some(alloc), Some(dealloc))) => {
                Ok(format!("alloc {}, dealloc {}", at(alloc), at(dealloc)))
            }
            Some((alloc, dealloc)) => Err(format!(
                "alloc {}, dealloc {}",
                alloc.map_or_else(|| "missing".to_owned(), at),
                dealloc.map_or_else(|| "missing".to_owned(), at)
            )),
            None => Err("no http transport".to_owned()),
        },
    );
    report(
        "access enforced",
        locate::access_enforced(ix)
            .map(|func| at(func.start))
            .or_else(|e| {
                locate::access_enforced_inlined(ix)
                    .map(|sites| format!("{} inlined copies", sites.len()))
                    .map_err(|_| e)
            }),
    );
    if abi == x86::Abi::SysV && !macho {
        report(
            "va scaler lookup",
            locate::video::va_scaler(ix).map(|skip| at(skip.site)),
        );
    }
    let gpui = locate::gpui::gpui(ix);
    let layouts = gpui
        .as_ref()
        .map_err(|_| "needs the builders".to_owned())
        .and_then(|gpui| locate::gpui_layout::gpui_layouts(ix, gpui));
    report(
        "gpui layouts",
        layouts
            .as_ref()
            .map(|l| format!("{:x?} {:x?} {:x?}", l.div, l.switch, l.button))
            .map_err(Clone::clone),
    );
    report(
        "style offsets",
        layouts
            .as_ref()
            .map(|l| format!("{:x?}", l.style))
            .map_err(|_| "needs the layouts".to_owned()),
    );
    report(
        "hover style",
        gpui.as_ref()
            .ok()
            .zip(layouts.as_ref().ok())
            .ok_or_else(|| "needs the GPUI builders and layouts".to_owned())
            .and_then(|(gpui, layout)| locate::gpui::hover_style(ix, gpui, layout))
            .map(|hover| {
                let init = hover.default.map_or_else(|| "inlined".to_owned(), at);
                format!("slot +{:#x}, initializer {init}", hover.slot)
            }),
    );
    report(
        "img builders",
        layouts
            .as_ref()
            .map_err(|_| "needs the layouts".to_owned())
            .and_then(|l| locate::image::img_builders(ix, l.div.interactivity_size))
            .map(|img| format!("{img:x?}")),
    );
    report(
        "icon names",
        locate::menu::icon_names(image).map(|names| format!("{} names", names.len())),
    );
    report(
        "native modal",
        gpui.as_ref()
            .map_err(|_| "needs the builders".to_owned())
            .and_then(|gpui| {
                let layouts = layouts
                    .as_ref()
                    .map_err(|_| "needs the layouts".to_owned())?;
                locate::modal::modal(ix, gpui.div_into_any, &layouts.div)
            })
            .map(|found| modal_line(&found)),
    );
    let header = locate::header::message_header(ix);
    report(
        "header text",
        header
            .as_ref()
            .map_err(|_| "needs the message header".to_owned())
            .and_then(|header| locate::header::node_text(ix, header))
            .map(|text| {
                format!(
                    "node_new {}, text_color {}, push_text {}",
                    at(text.new),
                    at(text.color),
                    at(text.push)
                )
            }),
    );
    report(
        "header name style",
        header
            .as_ref()
            .map_err(|_| "needs the message header".to_owned())
            .and_then(|header| locate::header::name_style(ix, header))
            .map(|style| {
                format!(
                    "typography {} style {:#x}, scale {}, line_height {} {}px",
                    at(style.typography),
                    style.style,
                    at(style.scale),
                    at(style.line_height),
                    style.height
                )
            }),
    );

    for locator in LOCATORS
        .iter()
        .filter(|locator| locator.families.contains(&Family::Desktop))
    {
        report(locator.name, (locator.run)(ix));
    }
    let targets = Targets::locate(ix);
    for (name, found) in targets.report() {
        report(name, found);
    }
    (lines, targets)
}

fn modal_line(found: &locate::modal::Modal) -> String {
    format!(
        "overlay {:#x} ({} args), push {:#x}, new {:#x}, into_any {:#x}, child {:#x}, footer {:#x}, \
       div_id {:#x}, {:x?}, {:x?}",
        found.overlay_render,
        found.overlay_args,
        found.vec_push_any,
        found.modal_new,
        found.modal_into_any,
        found.modal_child_div,
        found.modal_footer_button,
        found.div_id,
        found.dismiss,
        found.layout,
    )
}

/// The menu entry record sizes the loader has a layout for (`ui::context_menu::layout_of_size`):
/// 2.0.101321/2.0.101329, 2.0.101652, 2.0.101989, 2.0.102222. A build with another size has no
/// user, channel or message menu entries, so `phoecord sigs` fails on it.
pub const MENU_ITEM_SIZES: &[usize] = &[0x210, 0x218, 0x220, 0x270];

/// The 2.0.x server menu record sizes the loader has a shape for
/// (`ui::context_menu::RecordShape::server`): 2.0.101321, 2.0.101441, 2.0.101989, 2.0.102222.
pub const SERVER_RECORD_SIZES: &[usize] = &[0x488, 0x498, 0x4b0, 0x500];

/// Signature-table names that a build has or does without: alternatives to another name or
/// layout (a menu push helper or the grow of an inlined push, a member row builder or the member
/// nodes), and the extra copies some builds have of one render. Their misses are listed apart and
/// fail nothing; the pick between alternatives is checked by [`runtime`]'s own lines.
pub const OPTIONAL_TABLE: &[&str] = &[
    "member_row_build",
    "message_menu_push",
    "message_menu_after_anchor",
    "message_menu_build_call",
    "user_menu_push",
    "user_menu_after_anchor",
    "channel_menu_push",
    "channel_menu_after_anchor",
    "server_menu_push",
    "server_menu_after_anchor",
    "server_menu_records",
    "user_menu_rows",
    "channel_menu_rows",
    "channel_menu_anchor",
    "dm_menu_builder",
    "dm_menu_inline",
    "group_menu_builder",
    "group_menu_anchor",
    "user_panel_wrap",
    "settings_sidebar_clone_context",
    "avatar_render_2",
    "avatar_render_3",
    "avatar_render_4",
    "status_bubble_render_2",
    "banner_render_2",
    "banner_render_3",
    "banner_render_4",
    "edit_field_render",
    "message_body_render_2",
    "message_body_render_3",
    "reaction_command_step_twin",
];

/// View renders a build may not have: 2.0.x draws member rows as UI nodes (the `member nodes`
/// layout) instead of `MemberRowView`.
pub const OPTIONAL_VIEWS: &[&str] = &["member_row_render"];

/// Targets of one platform only, a miss of which is listed apart elsewhere: the access screen's
/// patches (macOS), and what only the Windows loader has a use for (task 2.4.34): the taskbar and
/// the tray, Go Live's sources with the self mute it alone calls, the chat box's "+", whose hook
/// presses Windows keys, the reading of `GetKeyState`, WebScreenShare's stream, CallTimer's
/// card in the new channel list and PlatformIndicators' phone in every status. By the names of the
/// locators, the layouts, the plugin targets and the signature table.
const WINDOWS_ONLY: &[&str] = &[
    // GlobalBadges' animated badges (`hooks::badge_play`).
    "media picture",
    "taskbar_overlay",
    "tray_icon",
    "go live",
    "go live cameras",
    "self mute",
    "go_live",
    "go_live_cameras",
    "self_mute",
    "attach button",
    "modifier state",
    "modifier_update",
    "stream policy",
    "voice row over",
    "phone_mark",
    "phone_mark_view",
    "mark_shape",
    "mark_at_rest",
    "on_mobile",
    // PinDMs' header line above a category's first DM (`hooks::lists`).
    "dm_list_row_height",
    "dm_list_row",
    "dm_list_scroll_to",
    "window_view_stack",
];
const MACOS_ONLY: &[&str] = &["access_gate", "access_enforced"];
/// Plugin targets of Linux only (NoMiddleClickPaste's primary selection): elsewhere, and on a
/// System V image that is not an ELF, their misses are listed apart.
const LINUX_ONLY: &[&str] = &["read_from_primary", "middle_press"];

/// What the loader needs at runtime beyond the locators [`desktop`] reports: every plugin
/// target ([`Targets::tweaks`] and the others apart from [`Targets::report`]), the
/// signature-table names and view renders a build cannot do without, and the checks the loader
/// makes at startup (a menu record size with a layout, the server menu's records or push helper,
/// the text field's whole set). `required` fails the build check; `optional` is only listed.
pub struct Runtime {
    pub required: Vec<Line>,
    pub optional: Vec<Line>,
}

/// [`Runtime`] for `targets`, located on `image`.
pub fn runtime(image: &Image<'_>, targets: &Targets) -> Runtime {
    let abi = x86::Abi::of(image);
    let mut required: Vec<Line> = Vec::new();
    let mut optional: Vec<Line> = Vec::new();
    let elf = image.format == crate::image::Format::Elf;
    for (name, found) in targets
        .tweaks
        .report()
        .into_iter()
        .chain(targets.calls_report())
    {
        let elsewhere = elsewhere(name, abi, elf);
        // A build from before the new channel list has no voice name view.
        let older = matches!(&found, Err(e) if e == crate::locate::voice_name_view::NO_VIEW);
        let line = (format!("plugin {name}"), found);
        if elsewhere || older {
            optional.push(line);
        } else {
            required.push(line);
        }
    }
    let hex = |r: &Found<usize>| r.as_ref().map(|v| format!("{v:#x}")).map_err(Clone::clone);
    for (name, found) in &targets.table {
        let line = (format!("table {name}"), hex(found));
        // Where the render has no list function and makes the list's `dyn` call itself, the loader
        // redirects that call.
        let inlined = name == "settings_sidebar_list"
            && found.is_err()
            && targets.layouts.sidebar_list_call.is_ok();
        if OPTIONAL_TABLE.contains(&name.as_str())
            || inlined
            || elsewhere(name, abi, elf)
            || other_bubble(name, &targets.table)
        {
            optional.push(line);
        } else {
            required.push(line);
        }
    }
    for (name, found) in &targets.view_renders {
        let line = (format!("view {name}"), hex(found));
        if OPTIONAL_VIEWS.contains(&name.as_str()) {
            optional.push(line);
        } else {
            required.push(line);
        }
    }
    let table = |name: &str| -> Found<usize> {
        targets
            .table
            .iter()
            .find(|(n, _)| n == name)
            .map_or_else(|| Err(format!("{name} not located")), |(_, r)| r.clone())
    };
    let layouts = &targets.layouts;
    required.push((
        "check menu record layout".into(),
        menu_record_layout(&layouts.menu_item_size),
    ));
    required.push((
        "check menus".into(),
        menus(&table, layouts.menu_push_grows.as_ref().ok() == Some(&true)),
    ));
    required.push(("check server menu".into(), server_menu(image, abi, &table)));
    required.push(("check text field".into(), text_field(&table, targets)));
    required.push(("check member list".into(), member_list(targets, &table)));
    // PhoeCord's settings pages stay off without it on the builds that need one of its own.
    optional.push((
        "check settings carrier".into(),
        layouts
            .settings_carrier
            .as_ref()
            .map(|page| format!("page {page}"))
            .map_err(Clone::clone),
    ));
    Runtime { required, optional }
}

/// Whether `name` is the way to the status bubble that this build does without. RadialStatus hides
/// the bubble's small circles on the render of its component (`status_bubble_render`), or, where
/// Discord has no such component any more (Canary 2.0.102250), on the function that makes its box
/// (`status_bubble_box`). A build needs one of the two: with neither found the render is the one
/// counted as missed.
fn other_bubble(name: &str, table: &[(String, Found<usize>)]) -> bool {
    let found = |name: &str| table.iter().any(|(n, r)| n == name && r.is_ok());
    let by_box = !found("status_bubble_render") && found("status_bubble_box");
    match name {
        "status_bubble_render" => by_box,
        "status_bubble_box" => !by_box,
        _ => false,
    }
}

/// Takes the lines of another platform's targets out of `lines`, which count as needed: they are
/// only listed on `image`.
pub fn take_elsewhere(image: &Image<'_>, lines: &mut Vec<Line>) -> Vec<Line> {
    let abi = x86::Abi::of(image);
    let elf = image.format == crate::image::Format::Elf;
    lines
        .extract_if(.., |(name, _)| elsewhere(name, abi, elf))
        .collect()
}

/// Whether the target `name` belongs to another platform than this image's, so its miss is
/// only listed.
fn elsewhere(name: &str, abi: x86::Abi, elf: bool) -> bool {
    (LINUX_ONLY.contains(&name) && !(elf && abi == x86::Abi::SysV))
        || match abi {
            x86::Abi::Win64 => MACOS_ONLY.contains(&name),
            x86::Abi::SysV => MACOS_ONLY.contains(&name) || WINDOWS_ONLY.contains(&name),
        }
}

/// The menu record size decoded from the menu builder, when the loader has a layout for it.
fn menu_record_layout(size: &Found<usize>) -> Found<String> {
    let size = *size.as_ref().map_err(Clone::clone)?;
    if MENU_ITEM_SIZES.contains(&size) {
        Ok(format!("{size:#x}"))
    } else {
        Err(format!(
            "menu records of {size:#x} bytes, a size with no menu layout (known: {MENU_ITEM_SIZES:#x?})"
        ))
    }
}

/// The message, user and channel menus: each by its push helper and anchor, or (a build that
/// inlines `Vec<MenuItem>::push`) by its rows pass and grow; the message menu's build call either
/// way.
fn menus(table: &dyn Fn(&str) -> Found<usize>, grows: bool) -> Found<String> {
    let mut need = vec!["message_menu_push", "message_menu_build_call"];
    if grows {
        need.extend([
            "user_menu_push",
            "user_menu_rows",
            "channel_menu_push",
            "channel_menu_rows",
            "channel_menu_anchor",
        ]);
        // A DM row's menu: its own builder (Stable 2.0.101989), or inlined into the user
        // builder's caller (Canary 2.0.102037).
        if table("dm_menu_builder").is_err() && table("dm_menu_inline").is_ok() {
            need.push("dm_menu_inline");
        } else {
            need.push("dm_menu_builder");
        }
    } else {
        need.extend([
            "message_menu_after_anchor",
            "user_menu_push",
            "user_menu_after_anchor",
            "channel_menu_push",
            "channel_menu_after_anchor",
        ]);
    }
    all_of(table, &need).map(|()| {
        if grows {
            "push inlined: rows passes, grows and the DM row builder".to_owned()
        } else {
            "push helpers and anchors".to_owned()
        }
    })
}

/// The 2.0.x server menu: its dispatcher and submenu, and either a push helper with its anchor or
/// a record pass whose record size has a shape in the loader (`worker::server_records`).
fn server_menu(
    image: &Image<'_>,
    abi: x86::Abi,
    table: &dyn Fn(&str) -> Found<usize>,
) -> Found<String> {
    all_of(table, &["server_menu_dispatch", "server_menu_submenu"])?;
    if all_of(table, &["server_menu_push", "server_menu_after_anchor"]).is_ok() {
        return Ok("push helper".to_owned());
    }
    let rva = table("server_menu_records")
        .map_err(|e| format!("no push helper and no record pass ({e})"))?;
    let base = image.pdata.map_or(0, |p| p.image_base);
    let size = record_pass_size(image, abi, base.wrapping_add(rva))
        .ok_or("the record pass multiplies by no record size")?;
    if SERVER_RECORD_SIZES.contains(&size) {
        Ok(format!("records of {size:#x} bytes"))
    } else {
        Err(format!(
            "server menu records of {size:#x} bytes, a size with no shape (known: {SERVER_RECORD_SIZES:#x?})"
        ))
    }
}

/// The record size the server menu's record pass at `entry` multiplies its records' count by, from
/// its first 0x60 bytes, as the loader reads it (`hooks::context_menu::record_pass_size`).
fn record_pass_size(image: &Image<'_>, abi: x86::Abi, entry: usize) -> Option<usize> {
    const PROLOGUE: usize = 0x60;
    let records = match abi {
        x86::Abi::Win64 => x86::Register::RDX,
        x86::Abi::SysV => x86::Register::RSI,
    };
    x86::vec_stride(image.read(entry, PROLOGUE)?, records)
}

/// The text field is built whole or not at all (`hooks::found::Scan::element_input`): its
/// constructor, the state's read and value pick, the bar and `into_any`, and the allocator.
fn text_field(table: &dyn Fn(&str) -> Found<usize>, targets: &Targets) -> Found<String> {
    all_of(
        table,
        &[
            "element_input_new",
            "element_input_read",
            "element_input_value",
            "element_input_bar",
            "element_input_into_any",
        ],
    )?;
    targets
        .allocator
        .as_ref()
        .map_err(|e| format!("no allocator ({e})"))?;
    let field = targets
        .layouts
        .text_field
        .as_ref()
        .map_err(|e| format!("no text field layout ({e})"))?;
    if field.bar_len > crate::table::TEXT_FIELD_MAX {
        return Err(format!(
            "the text field takes {:#x} bytes, more than the loader's {:#x}",
            field.bar_len,
            crate::table::TEXT_FIELD_MAX
        ));
    }
    Ok("constructor, read and value, bar, into_any, allocator".to_owned())
}

/// The member list's rows: a `MemberRowView` render and row builder, or (2.0.x) the member nodes.
fn member_list(targets: &Targets, table: &dyn Fn(&str) -> Found<usize>) -> Found<String> {
    if targets.layouts.member_nodes.is_ok() {
        return Ok("member nodes".to_owned());
    }
    let view = targets
        .view_renders
        .iter()
        .find(|(n, _)| n == "member_row_render")
        .map_or_else(
            || Err("member_row_render not located".to_owned()),
            |(_, r)| r.clone(),
        );
    view.and(table("member_row_build"))
        .map(|_| "member row view".to_owned())
        .map_err(|e| format!("no member nodes and no member row view ({e})"))
}

/// `Ok` when every name of `names` was found, else the first miss.
fn all_of(table: &dyn Fn(&str) -> Found<usize>, names: &[&str]) -> Found<()> {
    for name in names {
        table(name).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod runtime_tests {
    use super::*;

    #[test]
    fn linux_targets_are_required_on_a_linux_build_only() {
        for name in LINUX_ONLY {
            assert!(!elsewhere(name, x86::Abi::SysV, true));
            assert!(elsewhere(name, x86::Abi::SysV, false));
            assert!(elsewhere(name, x86::Abi::Win64, false));
        }
        assert!(elsewhere("tray_icon", x86::Abi::SysV, true));
        // What the Linux loader hooks is needed there.
        for name in ["voice_name_view", "quick_switcher", "friends_page"] {
            assert!(!elsewhere(name, x86::Abi::SysV, true));
        }
        assert!(!elsewhere("tray_icon", x86::Abi::Win64, false));
    }

    #[test]
    fn a_build_needs_one_way_to_the_status_bubble() {
        let needed = |render: bool, by_box: bool| {
            let row = |name: &str, ok: bool| {
                let found = if ok { Ok(1) } else { Err("none".to_owned()) };
                (name.to_owned(), found)
            };
            let table = [
                row("status_bubble_render", render),
                row("status_bubble_box", by_box),
            ];
            let names = table.iter().map(|(name, _)| name.as_str());
            names
                .filter(|name| !other_bubble(name, &table))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(needed(true, false), ["status_bubble_render"]);
        assert_eq!(needed(false, true), ["status_bubble_box"]);
        // Neither: one is missed, not two.
        assert_eq!(needed(false, false), ["status_bubble_render"]);
        assert!(!other_bubble("avatar_render", &[]));
    }

    #[test]
    fn a_menu_record_size_without_a_layout_fails() {
        assert!(menu_record_layout(&Ok(0x220)).is_ok());
        let err = menu_record_layout(&Ok(0x228)).unwrap_err();
        assert!(err.contains("0x228"), "{err}");
        assert!(menu_record_layout(&Err("missed".into())).is_err());
    }

    #[test]
    fn a_missing_name_is_named() {
        let no_dispatch = |name: &str| -> Found<usize> {
            if name == "server_menu_dispatch" {
                Err("missed".into())
            } else {
                Ok(0x1000)
            }
        };
        let err = all_of(
            &no_dispatch,
            &["server_menu_submenu", "server_menu_dispatch"],
        )
        .unwrap_err();
        assert!(err.starts_with("server_menu_dispatch"), "{err}");
    }

    #[test]
    fn menus_need_their_mode_s_names() {
        let only = |have: &'static [&'static str]| {
            move |name: &str| -> Found<usize> {
                if have.contains(&name) {
                    Ok(1)
                } else {
                    Err("missed".into())
                }
            }
        };
        let grow = only(&[
            "message_menu_push",
            "message_menu_build_call",
            "user_menu_push",
            "user_menu_rows",
            "channel_menu_push",
            "channel_menu_rows",
            "channel_menu_anchor",
            "dm_menu_builder",
        ]);
        assert!(menus(&grow, true).is_ok());
        let err = menus(&grow, false).unwrap_err();
        assert!(err.contains("after_anchor"), "{err}");
        let no_dm = only(&[
            "message_menu_push",
            "message_menu_build_call",
            "user_menu_push",
            "user_menu_rows",
            "channel_menu_push",
            "channel_menu_rows",
            "channel_menu_anchor",
        ]);
        assert!(menus(&no_dm, true).unwrap_err().contains("dm_menu_builder"));
        let inline = only(&[
            "message_menu_push",
            "message_menu_build_call",
            "user_menu_push",
            "user_menu_rows",
            "channel_menu_push",
            "channel_menu_rows",
            "channel_menu_anchor",
            "dm_menu_inline",
        ]);
        assert!(menus(&inline, true).is_ok());
    }
}
