//! The settings rail's search field, its result rows and the empty state.

use crate::app::App;
use crate::settings_search::{FileRow, SettingsSearchHit, SettingsTarget};
use rune::{AutoComplete, Cursor, El, HasPopup, Icon, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, TextInput, glyphs};
use rune_theme_opencode as theme;

pub(super) fn search_field(s: &App, k: &Kit, hits: &[SettingsSearchHit]) -> El {
    let searching = s.settings_search.has_query();
    let active = s
        .settings_search_selected(hits)
        .and_then(|index| hits.get(index))
        .map(|hit| hit.target.row_key());
    let mut field = TextInput::new(&s.settings_search.query)
        .placeholder("Search settings")
        .label("Search settings")
        .leading_icon(k.glyph.search)
        .width(None)
        .height(28.0)
        .select_all_on_focus(true)
        .active_descendant(active)
        .on_edit(|s: &mut App| &mut s.settings_search.query)
        .on_change(|s: &mut App, tx| s.settings_search_changed(tx))
        .on_key(|s: &mut App, event, tx| s.settings_search_key(event, tx));
    if s.settings_search.query.text.is_empty() {
        let surface = k.c.bg_base.mix(k.c.white, 0.04);
        let caps = vec!["/".to_owned()];
        field = field.trailing(actions_ui::keycaps::tray(
            k,
            "settings-search-shortcut",
            &caps,
            surface,
            actions_ui::keycaps::KeySize::Small,
        ));
    } else {
        field = field.trailing(
            IconButton::new(k.glyph.clear)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label("Clear settings search")
                .help("Clear settings search")
                .on_press(|s: &mut App, tx: &mut Tx| s.clear_settings_search(tx))
                .build(k)
                .key("settings-search-clear"),
        );
    }
    let mut field = field
        .build(k)
        .key("settings-search")
        .has_popup(HasPopup::Listbox)
        .auto_complete(AutoComplete::List);
    if searching && !hits.is_empty() {
        field = field.controls("settings-search-list");
    }
    field
}

pub(super) fn search_results(s: &App, k: &Kit, hits: &[SettingsSearchHit]) -> El {
    if hits.is_empty() {
        return col()
            .key("settings-search-empty")
            .role("status")
            .label("No settings found")
            .w_full()
            .grow(1.0)
            .pt(18.0)
            .px(6.0)
            .items_center()
            .child(
                text("No settings found")
                    .font(k.ty.ui)
                    .color(k.c.text_faint),
            );
    }
    let selected = s.settings_search_selected(hits);
    let mut list = col()
        .key("settings-search-list")
        .role("listbox")
        .label("Settings search results")
        .w_full()
        .gap(2.0);
    for (index, hit) in hits.iter().enumerate() {
        list = list.child(search_result_row(k, hit, selected == Some(index)));
    }
    col()
        .key("settings-search-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_edge_fade(12.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
}

fn search_result_row(k: &Kit, hit: &SettingsSearchHit, active: bool) -> El {
    let target = hit.target;
    let mut line = row()
        .key(target.row_key())
        .role("option")
        .label(format!("{}, {}", hit.title, hit.section))
        .checked(active)
        .w_full()
        .min_h(44.0)
        .px(6.0)
        .py(5.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.sm)
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        .on_hover_change(move |s: &mut App, inside, _: &mut Tx| {
            if inside {
                s.select_settings_result(target);
            }
        })
        .on_press(move |s: &mut App| {
            s.select_settings_result(target);
            s.open_settings_result(target);
        })
        .child(icon(hit_icon(target, k), 16.0).color(if active {
            k.c.icon_base
        } else {
            k.c.icon_muted
        }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(hit.title.clone())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(
                    text(hit.section.clone())
                        .font(k.ty.caption())
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        );
    if active {
        line = line.fill(k.c.layer_02);
    }
    line
}

fn hit_icon(target: SettingsTarget, k: &Kit) -> &'static Icon {
    match target {
        SettingsTarget::Setting(setting) => super::setting_icon(setting, k),
        SettingsTarget::WindowMaterial => &crate::icons::INSPECTOR,
        SettingsTarget::File(FileRow::Keybinds) => &glyphs::KEYBOARD,
        SettingsTarget::File(FileRow::Settings) => &theme::icons::SETTINGS_GEAR,
        SettingsTarget::FolderRules | SettingsTarget::EntryRules | SettingsTarget::Rule(_) => {
            &theme::icons::EDIT
        }
        SettingsTarget::Keybind(action) => action.icon(k),
    }
}
