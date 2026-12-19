mod dialogs;
mod grid;
mod inspector;
mod path_bar;
mod pick;
mod rule_editor;
mod rule_picker;
mod rules;
mod settings;
mod sidebar;
mod table;
pub(crate) mod terminal;

use rune::{Cx, El, Icon, PointerButton, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, SplitView, Toolbar};
use rune_theme_opencode as theme;

use crate::app::App;
use crate::icons;
use crate::keybinds::Action;
use crate::material::{self, Material};

use dialogs::{drive_menu, empty_menu, header_menu, place_menu, row_menu, sheet_layer};
use settings::settings_layer;
use table::{empty_state, file_table};

/// A row's or tile's picture: the desktop's own icon when the setting is on and its theme has
/// one, otherwise the built-in glyph.
pub(super) fn entry_icon(
    s: &App,
    entry: &crate::app::Entry,
    glyph: &'static Icon,
    size: f32,
    color: rune::Color,
) -> El {
    match s.system_icon(entry) {
        Some(image) => el()
            .w(size)
            .h(size)
            .pixels_fit(image.pixels(), SurfaceFit::Fill),
        None => icon(glyph, size).color(color),
    }
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    // The shell tints itself only where the desktop actually drew the chosen backdrop; Rune
    // reports what it activated, and on macOS the material element's own fallback decides.
    #[cfg(feature = "hot")]
    let chosen = Material::Off;
    #[cfg(not(feature = "hot"))]
    let chosen = s.config.material;
    let k = material::kit(dark, Material::active(chosen, cx.window_backdrop()));
    let material_supported = Material::supported(cx);
    s.dark.set(dark);
    let scale = cx.env().scale.max(1.0);
    if s.scale.get() != scale {
        s.scale.set(scale);
        // A display scale change lands in the view after this frame's poll; ask for one
        // more frame so poll can re-decode previews and thumbnails at the new scale.
        cx.wake_at_wall_time(cx.wall_time());
    }
    // The picker's filter sheet is a layer, so the list starts before the body.
    let mut layers = Vec::new();
    let slot = col()
        .key("browser-slot")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(main(s, k));
    let mut content = col()
        .key("browser-split")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(slot);
    // A picker is a dialog, not a place to run a shell: no pane, and no handle for one either.
    // The grip is pinned rather than laid out, so leaving it in would draw a resize edge over
    // the rows for a pane the picker never shows.
    if s.pick.is_none() {
        if s.term.is_open() {
            content = content.child(terminal::pane(s, k));
        }
        // Pinned over the pane's edge, not in the flow: the handle is always at the boundary,
        // and taking it out of the layout is what stops the pane from pushing the rows above it.
        content = content.child(terminal::grip(s, k));
    }
    // A closed pane's slot is 0-width and hidden, so its content is never built: building it
    // would copy the preview text and rebuild every section for a slot that shows none of it.
    // No peek is enabled, so nothing shows a closed sidebar either; the grips and toggles live
    // in the shell, outside the pane content.
    let shell = SplitView::new(content)
        .sidebar(
            &s.sidebar,
            |s: &mut App| &mut s.sidebar,
            if s.sidebar.is_open() {
                sidebar::sidebar(s, k)
            } else {
                el().key("sidebar-closed")
            },
        )
        .inspector(
            &s.inspector,
            |s: &mut App| &mut s.inspector,
            if s.inspector.is_open() {
                inspector::inspector(s, k)
            } else {
                el().key("inspector-closed")
            },
        )
        .toolbar(toolbar(s, k))
        .titlebar_inset(cx.titlebar_inset())
        // The panes' grips are keyboard Tab stops too, so a split can be resized without a
        // pointer.
        .grip_tab_stop(true)
        .build(k)
        // Grown, not full height: a picker puts its footer under the whole shell, panes and
        // all, so the shell has to leave it a row at the bottom of the window.
        .grow(1.0)
        .min_h(0.0);
    let mut page = col().key("page").w_full().h_full().min_h(0.0).child(shell);
    if s.pick.is_some() {
        page = page.child(pick::bar(s, k, &mut layers));
    }
    if let Some(box_rect) = s.marquee_rect() {
        let view = s.rows_view;
        layers.push(
            el().key("marquee-clip")
                .absolute(view[0], view[1])
                .w(view[2])
                .h(view[3])
                .clip_rounded(0.0)
                .child(
                    el().key("marquee")
                        .absolute(box_rect[0] - view[0], box_rect[1] - view[1])
                        .w(box_rect[2])
                        .h(box_rect[3])
                        .radius(3.0)
                        .fill(k.alpha(k.c.text_accent, 0.12))
                        .border(1.0, k.alpha(k.c.text_accent, 0.55)),
                ),
        );
    }
    if let Some(line) = s.place_insert_line() {
        layers.push(
            el().key("place-insert")
                .absolute(line[0], line[1])
                .w(line[2])
                .h(line[3])
                .radius(1.0)
                .fill(k.c.text_accent),
        );
    }
    if let Some(preview) = s.drag_preview() {
        layers.push(
            el().key("drag-badge")
                .absolute(preview.at.0 + 14.0, preview.at.1 + 14.0)
                .radius(6.0)
                .px(10.0)
                .py(6.0)
                .gap(6.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_muted)
                .child(icon(preview.icon, 14.0).color(k.c.icon_muted))
                .child(
                    text(preview.label)
                        .font(k.ty.caption())
                        .color(k.c.text_base)
                        .max_lines(1),
                ),
        );
    }
    if s.palette.is_some() {
        let (scrim, slot) = actions_ui::palette_layers(s, k, Action::icon);
        layers.push(scrim);
        layers.push(slot);
    }
    if s.rule_picker.is_some() {
        rule_picker::rule_picker_layer(s, k, &mut layers);
    }
    if let Some(at) = s.menu {
        row_menu(s, k, at, &mut layers);
    }
    if s.empty_menu.is_some() {
        empty_menu(s, k, &mut layers);
    }
    if s.header_menu.is_some() {
        header_menu(s, k, &mut layers);
    }
    if s.place_menu.is_some() {
        place_menu(s, k, &mut layers);
    }
    if s.drive_menu.is_some() {
        drive_menu(s, k, &mut layers);
    }
    if let Some(sheet) = &s.sheet {
        sheet_layer(s, sheet, k, &mut layers);
    }
    if s.settings.is_some() {
        let (window_width, _) = cx.window_size();
        settings_layer(s, k, &mut layers, window_width, material_supported);
    }
    if !s.notices.entries().is_empty() {
        let mut region = rune_kit::ToastRegion::new();
        for entry in s.notices.entries() {
            // The stack keeps only its newest few on screen; the rest wait behind them. The
            // region lays those out one above the other, newest at the foot.
            let Some(placement) = s.notices.place(entry.id, |_| 0.0) else {
                continue;
            };
            if !placement.visible {
                continue;
            }
            let notice = &entry.options;
            let id = entry.id;
            let mut toast = rune_kit::Toast::new(entry.key.clone(), notice.title.clone())
                .description(notice.detail.clone());
            toast = toast.action(
                k,
                if notice.copied {
                    "Copied"
                } else {
                    "Copy details"
                },
                !notice.copied,
                move |s: &mut App, tx: &mut rune::Tx| s.copy_notice(id, tx),
            );
            toast = toast.on_close(move |s: &mut App| s.dismiss_notice(id));
            region = region.toast(toast.build(k));
        }
        layers.push(
            region
                .build(k)
                .on_layout_tx(|s: &mut App, rect, tx| s.notice_layout(rect, tx))
                .on_hover_change(|s: &mut App, over, _: &mut rune::Tx| s.notice_hover(over))
                // A press on the stack holds it until it lets go, inside or outside the stack:
                // the drag that starts where the press landed ends on release.
                .on_drag(
                    |s: &mut App, drag: &mut rune::Drag, _: &mut rune::Tx| match drag.phase {
                        rune::Phase::Down => s.notice_press(true),
                        rune::Phase::Up => s.notice_press(false),
                        rune::Phase::Move => {}
                    },
                ),
        );
    }
    // A mouse's back and forward buttons, and a horizontal two-finger swipe on macOS, which
    // Rune reports as the same two buttons, walk the folder history the way the toolbar does.
    let root = rune_kit::root(page, layers)
        .on_pointer_move(|s: &mut App, at: rune::PointerPress| s.notice_pointer(at))
        .on_hover_change(|s: &mut App, inside, _: &mut rune::Tx| {
            if !inside {
                s.notice_pointer_left();
            }
        })
        .on_button(
            |s: &mut App, button: PointerButton, _: &mut Tx| match button {
                PointerButton::Back => {
                    s.back();
                    true
                }
                PointerButton::Forward => {
                    s.forward();
                    true
                }
                _ => false,
            },
        );
    // The frame is built: a frame that took far longer than one should is written to the log.
    s.frame_built();
    // On macOS the material is an element under the content; elsewhere Rune draws the
    // whole-window backdrop itself and there is nothing to add.
    match material::backdrop(chosen) {
        Some(backdrop) => el()
            .key("window")
            .w_full()
            .h_full()
            .child(backdrop)
            .child(root),
        None => root,
    }
}

/// The 1pt line two panes meet on. Panes sit flush against it, so the seam is one element the
/// layout places rather than a border owned by either side: when tabs and splits move the
/// boundary, the same line still separates whatever is above from whatever is below.
pub(super) fn divider(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_muted)
}

fn toolbar(s: &App, k: &'static Kit) -> Toolbar {
    let back = nav_button(
        &icons::CHEVRON_LEFT,
        "Back",
        s.keybinds.accelerator(Action::Back),
        s.can_back(),
        |s: &mut App| s.back(),
        k,
    )
    .key("nav-back");
    let forward = nav_button(
        &icons::CHEVRON_RIGHT,
        "Forward",
        s.keybinds.accelerator(Action::Forward),
        s.can_forward(),
        |s: &mut App| s.forward(),
        k,
    )
    .key("nav-forward");
    let up = nav_button(
        &icons::ARROW_UP,
        "Enclosing Folder",
        s.keybinds.accelerator(Action::EnclosingFolder),
        s.can_up(),
        |s: &mut App| s.up(),
        k,
    )
    .key("nav-up");
    let mut search = rune_kit::TextInput::new(&s.search)
        .placeholder("Search this folder and below")
        .leading_icon(k.glyph.search)
        .width(Some(248.0))
        .on_edit(|s: &mut App| &mut s.search)
        // The focused field sees Escape before the app does, so clearing the query it holds is
        // this handler's job; with the field already empty, Escape falls through and blurs it.
        .on_key(|s: &mut App, event: &rune::KeyEvent, _: &mut rune::Tx| {
            if event.key == rune::Key::Escape && !s.search.text.is_empty() {
                s.search.clear();
                s.apply_filter();
                return true;
            }
            false
        })
        .on_change(|s: &mut App, _| s.apply_filter());
    if s.search.text.is_empty() {
        let caps = s.keybinds.keycaps_slice(Action::FocusSearch);
        if !caps.is_empty() {
            let surface = k.c.bg_base.mix(k.c.white, 0.04);
            search = search.trailing(actions_ui::keycaps::tray(
                k,
                "search-shortcut",
                caps,
                surface,
                actions_ui::keycaps::KeySize::Small,
            ));
        }
    } else {
        search = search.clear_button().on_action(|s: &mut App, _| {
            s.search.clear();
            s.apply_filter();
        });
    }
    let search = search.build(k).key("search");

    let new_folder = IconButton::new(&icons::FOLDER_PLUS)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("New Folder")
        .help("New Folder")
        .shortcut(s.keybinds.accelerator(Action::NewFolder))
        .disabled(!s.action_enabled(Action::NewFolder))
        .on_press(|s: &mut App, tx: &mut Tx| s.new_folder(tx))
        .build(k)
        .key("new-folder");

    // A toggle is named for the mode it sets, not the action it would take, so its name and
    // pressed state agree: a reader hears "Grid Layout, pressed" while the grid is showing.
    let layout = IconButton::new(&icons::GRID)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("Grid Layout")
        .help(if s.is_grid() {
            "Switch to list layout"
        } else {
            "Switch to grid layout"
        })
        .shortcut(s.keybinds.accelerator(Action::ToggleLayout))
        .pressed(s.is_grid())
        .on_press(|s: &mut App| s.toggle_layout())
        .build(k)
        .key("toggle-layout");

    let inspector = IconButton::new(&icons::INSPECTOR)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("Toggle Inspector")
        .help("Toggle Inspector")
        .shortcut(s.keybinds.accelerator(Action::ToggleInspector))
        .pressed(s.inspector.is_open())
        .on_press(|s: &mut App| s.toggle_setting(crate::settings::Setting::Inspector))
        .build(k)
        .key("toggle-inspector");

    let mut toolbar = Toolbar::new()
        .leading(back)
        .leading(forward)
        .leading(up)
        .center(search);
    // The picker's footer carries New Folder, so the toolbar's button stays out of the dialog.
    if s.pick.is_none() {
        toolbar = toolbar.trailing(new_folder);
    }
    toolbar.trailing(layout).trailing(inspector)
}

fn nav_button(
    glyph: &'static Icon,
    label: &'static str,
    hint: String,
    enabled: bool,
    action: impl Fn(&mut App) + 'static,
    k: &Kit,
) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label(label)
        .help(label)
        .shortcut(hint)
        .disabled(!enabled)
        .on_press(action)
        .build(k)
}

fn main(s: &App, k: &'static Kit) -> El {
    // Grown, not full height: a picker puts its footer under this column, and a child claiming
    // the whole slot would leave the footer no row of its own to draw in.
    let mut content = col()
        .key("browser")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(path_bar::path_bar(s, k));
    if let Some(error) = &s.error {
        content = content.child(
            row()
                .key("error")
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .fill(k.alpha(k.c.danger.bg, 0.5))
                .child(icon(&theme::icons::WARNING, 14.0).color(k.c.danger.fg))
                .child(
                    text(error.clone())
                        .font(k.ty.caption())
                        .color(k.c.danger.fg)
                        .grow(1.0)
                        .shrink()
                        .truncate()
                        .help(error.clone()),
                ),
        );
    }
    if s.listing.is_empty() && !s.is_scanning() && !s.is_indexing() {
        content.child(empty_state(s, k).grow(1.0).min_h(0.0))
    } else if s.is_grid() {
        content.child(grid::file_grid(s, k, s.layout_cut).grow(1.0).min_h(0.0))
    } else {
        content.child(file_table(s, k, s.layout_cut).grow(1.0).min_h(0.0))
    }
}
