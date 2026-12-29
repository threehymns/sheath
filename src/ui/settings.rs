use crate::app::{App, SettingsTab};
use crate::config;
use crate::icons;
use crate::keybinds::Action;
use crate::material::Material;
use crate::settings::Setting;
use crate::settings_search::{
    FileRow, SettingsGroup, SettingsTarget, available, setting_help, setting_label,
};
use chrome::{Corner, CornerControl};
use rune::{DragAutoScroll, El, Icon, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, SegmentedControl,
    Switch, glyphs, scrim,
};

use rune_theme_opencode as theme;
use std::path::PathBuf;

use super::dialogs::error_text;

mod metrics;
pub(crate) mod search;

pub(super) use actions_ui::settings::{settings_row, settings_section, settings_section_action};
pub(super) use metrics::*;
use search::{search_field, search_results};

pub(super) fn settings_layer(
    s: &App,
    k: &Kit,
    layers: &mut Vec<El>,
    window_width: f32,
    material_supported: bool,
) {
    let Some(tab) = s.settings else {
        return;
    };
    let layout = SettingsLayout::for_window(window_width);
    let version = row().h(20.0).px(6.0).center_y().child(
        text(format!("Version {}", env!("CARGO_PKG_VERSION")))
            .key("settings-version")
            .font(k.ty.small)
            .color(k.c.text_faint),
    );
    let searching = s.settings_search.has_query();
    let hits = if searching {
        s.settings_search_hits()
    } else {
        Vec::new()
    };
    let mut sidebar = col()
        .key("settings-sidebar")
        .w(layout.rail)
        .h_full()
        .pt(10.0)
        .pb(16.0)
        .pl(10.0)
        .pr(6.0)
        .gap(8.0)
        .child(search_field(s, k, &hits));
    if searching {
        sidebar = sidebar.child(search_results(s, k, &hits));
    } else {
        let mut nav = col().key("settings-nav").w_full().gap(4.0);
        for category in SettingsTab::ALL {
            let selected = category == tab;
            let mut item = row()
                .key(format!("settings-tab-{}", category.id()))
                .role("button")
                .label(category.label())
                .focusable(true)
                .press_on_return()
                .checked(selected)
                .w_full()
                .h(28.0)
                .px(6.0)
                .gap(8.0)
                .center_y()
                .radius(k.radius.sm)
                .child(icon(tab_icon(category), 16.0).color(if selected {
                    k.c.icon_base
                } else {
                    k.c.icon_muted
                }))
                .child(
                    text(category.label())
                        .font(k.ty.ui)
                        .color(if selected {
                            k.c.text_base
                        } else {
                            k.c.text_muted
                        })
                        .grow(1.0)
                        .truncate(),
                )
                .hover(k.c.hover)
                .on_press(move |s: &mut App| s.open_tab(category));
            if selected {
                item = item.fill(k.c.layer_02);
            }
            nav = nav.child(item);
        }
        sidebar = sidebar.child(nav.grow(1.0));
    }
    let sidebar = sidebar.child(version);
    let body = match tab {
        SettingsTab::General => general_settings(s, k, material_supported),
        SettingsTab::Rules => super::rules::rules_settings(s, k, layout.card),
        SettingsTab::Keybinds => keybinds_settings(s, k),
    };
    let panel_radius = SETTINGS_RADIUS - SETTINGS_INSET;
    let scroll = s.settings_scroll();
    let panel = col()
        .key("settings-panel")
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .mt(SETTINGS_INSET)
        .mr(SETTINGS_INSET)
        .mb(SETTINGS_INSET)
        .radius(panel_radius)
        .fill(k.c.bg_base)
        .border(0.5, k.c.border_weak)
        .padding(0.5)
        .clip_rounded(panel_radius)
        .child(settings_header(k, tab, layout.gutter))
        .child(
            col()
                .key("settings-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll_edge_fade(16.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                // Rule rows drag to reorder, and their preview and drop slot add the page's
                // scroll displacement, so Rune's pointer-drag edge auto-scroll is safe here.
                .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
                .on_scroll_offset(move |at| scroll.set(at))
                .child(
                    col()
                        .key("settings-content")
                        .w_full()
                        .px((layout.gutter - SETTINGS_ROW_INSET).max(0.0))
                        .pt(4.0)
                        .pb(24.0)
                        .gap(24.0)
                        .child(body),
                ),
        );
    let done = CornerControl {
        panel: [0.0, 0.0, layout.dialog, 0.0],
        corner: Corner::TopRight,
        radius: SETTINGS_RADIUS,
        inset: SETTINGS_INSET,
        size: DONE_SIZE,
        gap: DONE_GAP,
    };
    // Done is the default button only while no rule form is open: while one is, its Save
    // is the default instead, so Return does not close the settings over a draft.
    let done_button = done
        .place(
            Button::new("Done")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.close_settings())
                .build(k),
        )
        .key("close-settings");
    let done_button = if s.rule_edit.is_none() {
        done_button.default_button()
    } else {
        done_button
    };
    let dialog = k.elevate(
        row()
            .key("settings-dialog")
            .role("dialog")
            .label("Settings")
            .w(layout.dialog)
            .h_full()
            .max_h(600.0)
            .radius(SETTINGS_RADIUS)
            .fill(k.c.bg_deep)
            .border(1.0, k.c.border_muted)
            .clip_rounded(SETTINGS_RADIUS)
            .modal(true, |s: &mut App| s.escape_settings())
            .on_press(|_: &mut App| {})
            .child(sidebar)
            .child(panel)
            .child(done.backdrop(k.c.bg_deep, k.c.border_weak))
            .child(done_button),
        &k.elevation.overlay,
    );
    layers.push(
        // The scrim dismisses as Escape does: over a rule form it discards the form and
        // keeps the settings, instead of closing everything around the draft.
        scrim("settings-scrim", |s: &mut App| s.dismiss_settings()).fill(k.alpha(k.c.black, 0.32)),
    );
    layers.push(
        col()
            .key("settings")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(layout.margin)
            .justify_center()
            .items_center()
            .child(dialog),
    );
    if tab == SettingsTab::Rules {
        super::rule_editor::rule_editor_layers(s, k, layers);
    }
}

fn settings_header(k: &Kit, tab: SettingsTab, gutter: f32) -> El {
    row()
        .key("settings-header")
        .w_full()
        .h(52.0)
        .px(gutter)
        .gap(8.0)
        .center_y()
        .child(
            text(tab.label())
                .key("settings-title")
                .font(k.ty.body_medium)
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        )
}

fn tab_icon(tab: SettingsTab) -> &'static Icon {
    match tab {
        SettingsTab::General => &theme::icons::SETTINGS_GEAR,
        SettingsTab::Rules => &theme::icons::EDIT,
        SettingsTab::Keybinds => &glyphs::KEYBOARD,
    }
}

// These switches edit the fallbacks, not what the open folder resolved to, so they read
// `config`. The order of `Setting::ALL` is the order inside each section.
fn general_settings(s: &App, k: &Kit, material_supported: bool) -> El {
    let mut page = col().key("settings-general").w_full().gap(24.0);
    for group in SettingsGroup::ALL {
        let rows: Vec<El> = if group == SettingsGroup::Window {
            // Where the desktop draws no material there is no row to offer, and the section
            // is not there at all.
            if material_supported {
                vec![window_material_row(s, k)]
            } else {
                Vec::new()
            }
        } else {
            Setting::ALL
                .iter()
                .copied()
                .filter(|setting| SettingsGroup::of(*setting) == group && available(*setting))
                .map(|setting| setting_row_for(s, k, setting))
                .collect()
        };
        if !rows.is_empty() {
            page = page.child(settings_section(k, group.key(), group.label(), rows));
        }
    }
    page = page.child(files_settings(s, k));
    if let Some(error) = s.store.error(config::CONFIG) {
        page = page.child(error_text(k, error));
    }
    if let Some(error) = &s.store.write_error {
        page = page.child(error_text(k, error));
    }
    page
}

/// The window's backdrop: one of the system's materials, or its own solid background.
fn window_material_row(s: &App, k: &Kit) -> El {
    let labels: Vec<&str> = Material::choices()
        .iter()
        .map(|material| material.label())
        .collect();
    let chosen = s.config.material.choice();
    let selected = Material::choices()
        .iter()
        .position(|material| *material == chosen);
    let control = SegmentedControl::new(&labels, selected)
        .label("Window material")
        .fit()
        .on_pick(|s: &mut App, index, _: &mut Tx| {
            if let Some(material) = Material::choices().get(index) {
                s.set_material(*material);
            }
        })
        .build(k)
        .key("window-material");
    let mut choice = row().gap(6.0).center_y();
    if s.config.material_set {
        choice = choice.child(
            IconButton::new(&icons::UNDO)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label("Reset window material")
                .help("Reset to the default, taking the key out of config.kdl")
                .on_press(|s: &mut App| s.reset_material())
                .build(k)
                .key("reset-window-material"),
        );
    }
    choice = choice.child(control);
    let target = SettingsTarget::WindowMaterial;
    let mut row = settings_row(
        k,
        &icons::INSPECTOR,
        "Window material",
        Some(Material::HELP),
        choice,
    )
    .key(target.dom_key(&s.rules));
    if let Some(strength) = s.settings_search.pulse(target) {
        row = row
            .radius(k.radius.md)
            .fill(k.c.bg_base.mix(k.c.border_focus, 0.10 * strength))
            .border(1.0, k.alpha(k.c.border_focus, 0.65 * strength));
    }
    row
}

fn setting_row_for(s: &App, k: &Kit, setting: Setting) -> El {
    let switch = Switch::new(setting.value(&s.config))
        .label(setting_label(setting))
        .hide_label()
        .on_toggle(move |s: &mut App| s.toggle_setting(setting))
        .build(k)
        .key(format!("setting-{}", setting.id()));
    let target = SettingsTarget::Setting(setting);
    let mut row = settings_row(
        k,
        setting_icon(setting, k),
        setting_label(setting),
        setting_help(setting),
        setting_control(s, k, setting, switch),
    )
    .key(target.dom_key(&s.rules));
    if let Some(strength) = s.settings_search.pulse(target) {
        row = row
            .radius(k.radius.md)
            .fill(k.c.bg_base.mix(k.c.border_focus, 0.10 * strength))
            .border(1.0, k.alpha(k.c.border_focus, 0.65 * strength));
    }
    row
}

pub(super) fn setting_icon(setting: Setting, k: &Kit) -> &'static Icon {
    match setting {
        Setting::ShowHidden => k.glyph.eye,
        Setting::Inspector => &icons::INSPECTOR,
        Setting::GridLayout => &icons::GRID,
        Setting::ZebraStripes => &icons::LIST,
        Setting::ShowThumbnails => &icons::PICTURES,
        Setting::SystemIcons => &glyphs::FOLDER,
        Setting::FoldersFirst => &icons::LIST,
        Setting::ConfirmTrash => &theme::icons::TRASH,
        Setting::ConfirmDelete => &theme::icons::WARNING,
        Setting::ShowKind => &icons::LIST,
        Setting::ShowSize => &icons::INSPECTOR,
        Setting::ShowModified => &icons::REFRESH,
    }
}

fn files_settings(s: &App, k: &Kit) -> El {
    settings_section(
        k,
        "settings-files",
        "Files",
        vec![
            file_path_row(
                s,
                k,
                FileRow::Keybinds,
                &glyphs::KEYBOARD,
                "Keybinds",
                s.store.path(config::KEYBINDS),
            ),
            file_path_row(
                s,
                k,
                FileRow::Settings,
                &theme::icons::SETTINGS_GEAR,
                "Settings",
                s.store.path(config::CONFIG),
            ),
        ],
    )
}

fn keybinds_settings(s: &App, k: &Kit) -> El {
    actions_ui::keybind_page(s, k, Action::icon, &icons::UNDO)
}

fn setting_control(s: &App, k: &Kit, setting: Setting, control: El) -> El {
    let mut row = row().gap(6.0).center_y();
    if s.config.is_set(setting) {
        row = row.child(
            IconButton::new(&icons::UNDO)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(format!("Reset {}", setting.name()))
                .help("Reset to the default, taking the key out of config.kdl")
                .on_press(move |s: &mut App| s.reset_setting(setting))
                .build(k)
                .key(format!("reset-{}", setting.id())),
        );
    }
    row.child(control)
}

fn file_path_row(
    s: &App,
    k: &Kit,
    file: FileRow,
    glyph: &'static Icon,
    label: &str,
    path: Option<PathBuf>,
) -> El {
    let copy_key = match file {
        FileRow::Keybinds => "copy-keybinds-path",
        FileRow::Settings => "copy-settings-path",
    };
    let shown = path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Unavailable".into());
    let row = match path {
        None => settings_row(k, glyph, label, Some(&shown), text("").font(k.ty.caption())),
        Some(_) => settings_row(
            k,
            glyph,
            label,
            Some(&format!("Saved in {shown}")),
            Button::new("Copy Path")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |_: &mut App, tx: &mut Tx| tx.copy(shown.clone()))
                .build(k)
                .key(copy_key),
        ),
    };
    let target = SettingsTarget::File(file);
    let mut row = row
        .key(target.dom_key(&s.rules))
        .role("group")
        .label(format!("{label} file"))
        .focusable(true)
        .tab_index(-1)
        .radius(k.radius.md)
        // The card clips its rows, so a ring outside this row would lose its sides and
        // bottom; draw it inside the row instead.
        .focus_ring(2.0, -2.0, k.c.border_focus);
    if let Some(strength) = s.settings_search.pulse(target) {
        row = row
            .fill(k.c.bg_base.mix(k.c.border_focus, 0.10 * strength))
            .border(1.0, k.alpha(k.c.border_focus, 0.65 * strength));
    }
    row
}
