use crate::app::{App, FILES, ROW_HEIGHT};
use crate::format;
use crate::icons;
use crate::keybinds::Action;
use chrono::{DateTime, Local};
use rune::{
    Align, Cursor, Drag, El, GrowthSpec, Phase, Spring, SurfaceFit, Transition, Tx, col, el, icon,
    memo, row, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SortDir, TableStyle, file_icon, glyphs};
use std::borrow::Cow;

use super::entry_icon;

// Header height, shared by the grid's sort toolbar so both layouts start items at the same y.
pub(super) const HEADER_HEIGHT: f32 = 32.0;

pub(super) fn browser_style(k: &Kit) -> TableStyle {
    TableStyle {
        row_height: ROW_HEIGHT,
        header_height: HEADER_HEIGHT,
        ..TableStyle::from_kit(k)
    }
}

// Rune fades every element on mount, so each part cuts in; the root's own Transition::none is
// not enough.
pub(super) fn mount(cut: bool) -> Transition {
    if cut {
        Transition::none()
    } else {
        Transition::opacity()
    }
}

pub(super) fn file_table(s: &App, k: &'static Kit, cut: bool) -> El {
    let style = browser_style(k);
    let viewport = col()
        .role("grid")
        .label("Files")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .focusable(true)
        .no_focus_ring()
        .on_key(|s: &mut App, event, tx| crate::app::list_key(s, event, tx))
        .on_press(|s: &mut App| s.term.set_focus(false))
        .on_drag(|s: &mut App, drag, tx| crate::app::list_drag(s, drag, tx))
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.row_menu_at(press))
        .transition(mount(cut));
    col()
        .key("file-table")
        .w_full()
        .h_full()
        .min_h(0.0)
        .transition(Transition::none())
        .child(file_header(s, k, &style).transition(mount(cut)))
        .child(scroll::area(
            s,
            FILES,
            viewport,
            file_rows(s, k, style).transition(mount(cut)),
        ))
}

fn file_header(s: &App, k: &Kit, style: &TableStyle) -> El {
    let (column, direction) = s.sort_column();
    let mut header = row()
        .key("header")
        .role("row")
        .w_full()
        .h(style.header_height)
        .center_y()
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.open_header_menu(press))
        .child(
            el().key("header-rule")
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(1.0)
                .fill(style.rule),
        )
        .child(header_cell(
            k,
            style,
            "name",
            "Name",
            None,
            Align::Start,
            column,
            direction,
        ));
    if s.config.show_kind {
        header = header.child(header_cell(
            k,
            style,
            "kind",
            "Kind",
            Some(s.kind_width),
            Align::Start,
            column,
            direction,
        ));
    }
    if s.config.show_size {
        header = header.child(header_cell(
            k,
            style,
            "size",
            "Size",
            Some(s.size_width),
            Align::End,
            column,
            direction,
        ));
    }
    if s.config.show_modified {
        header = header.child(header_cell(
            k,
            style,
            "modified",
            "Date Modified",
            Some(s.date_width),
            Align::Start,
            column,
            direction,
        ));
    }
    for column in s.nautilus_columns.columns() {
        header = header.child(extension_header_cell(style, column));
    }
    header
}

fn extension_header_cell(style: &TableStyle, column: &crate::nautilus::Column) -> El {
    row()
        .role("columnheader")
        .label(column.label.clone())
        .w(crate::nautilus::COLUMN_WIDTH)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .child(
            text(column.label.clone())
                .font(style.header_font)
                .color(style.header_text)
                .truncate()
                .shrink(),
        )
}

#[allow(clippy::too_many_arguments)]
fn header_cell(
    k: &Kit,
    style: &TableStyle,
    id: &'static str,
    title: &'static str,
    width: Option<f32>,
    align: Align,
    column: &str,
    direction: SortDir,
) -> El {
    let mut cell = row()
        .role("columnheader")
        .label(title)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        .on_press(move |s: &mut App| s.sort_by(id))
        .child(sort_label(k, style, id, title, column, direction));
    cell = match align {
        Align::End => cell.justify_end(),
        Align::Center => cell.justify_center(),
        Align::Start => cell,
    };
    match width {
        Some(width) => cell
            .w(width)
            .child(column_resize(id, title, width, style.rule))
            .key(id),
        None => cell.grow(1.0).shrink().min_w(200.0).key(id),
    }
}

pub(super) fn sort_label(
    k: &Kit,
    style: &TableStyle,
    id: &'static str,
    title: &'static str,
    column: &str,
    direction: SortDir,
) -> El {
    let sorted = (column == id).then_some(direction);
    let label = text(title)
        .font(style.header_font)
        .color(if sorted.is_some() {
            style.text
        } else {
            style.header_text
        })
        .truncate()
        .shrink()
        .min_w(0.0);
    let mut inner = row().gap(2.0).center_y().min_w(0.0).shrink().child(label);
    if let Some(direction) = sorted {
        let turn = if direction == SortDir::Ascending {
            std::f32::consts::PI
        } else {
            0.0
        };
        inner = inner.child(
            icon(k.glyph.chevron_down, 14.0)
                .key("sort")
                .color(style.text)
                .rotate(turn),
        );
    }
    inner
}

fn column_resize(id: &'static str, title: &'static str, width: f32, rule: rune::Color) -> El {
    row()
        .key("resize")
        .label(format!("Resize {title}"))
        .pin(None, Some(6.0), Some(-4.0), Some(6.0))
        .w(9.0)
        .justify_center()
        .cursor(Cursor::ResizeColumn)
        .on_drag(
            move |s: &mut App, drag: &mut Drag, _: &mut Tx| match drag.phase {
                Phase::Down => drag.data = width,
                Phase::Move => {
                    if !drag.cancelled() {
                        s.resize_column(id, drag.data + drag.dx);
                    }
                }
                // The width is written once the drag ends, not on every frame of it.
                Phase::Up => {
                    if !drag.cancelled() {
                        s.resize_column(id, drag.data + drag.dx);
                        s.remember_columns();
                    }
                }
            },
        )
        .on_double_press(move |s: &mut App| s.reset_column(id))
        .child(el().key("line").w(1.0).h_full().fill(rule))
}

fn file_rows(s: &App, k: &'static Kit, style: TableStyle) -> El {
    // One clock reading serves every row; the labels only need the day and the hour.
    let now = crate::clock::now();
    col()
        .key("file-rows")
        .w_full()
        .motion(Spring::NONE)
        .instant_changes()
        .hover_motion_within(Spring::NONE, Spring::NONE)
        .growth(GrowthSpec {
            spring: Spring::NONE,
            ..GrowthSpec::default()
        })
        .virtual_rows(
            s.visible.len(),
            ROW_HEIGHT,
            |s: &App, i| Cow::Borrowed(s.entries[s.visible[i]].id.as_str()),
            move |s: &App, i| file_row(s, i, k, style, now),
        )
        .virtual_rows_version(s.keys_version())
}

fn file_row(s: &App, i: usize, k: &'static Kit, style: TableStyle, now: DateTime<Local>) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row().key(format!("row-{i}"));
    };
    let entry = &s.entries[index];
    let version = row_version(s, entry, i, &style, now);
    memo(entry.id.clone(), version, || {
        file_row_body(s, i, k, style, now)
    })
}

// What a row paints: the entry's own content, its two row positions (the parity of the stripe,
// the drag's drop target), the theme and the clock's day. A commit that changed none of these
// reuses the built row, which is what keeps a re-windowing commit off the visible rows.
// The thumbnail a list row draws, square so the name after it never shifts when one lands.
pub(super) const THUMB_BOX: f32 = 20.0;

#[derive(Hash)]
struct RowVersion<'a> {
    day: (i32, u32),
    dark: bool,
    scale: u32,
    columns: (bool, bool, bool, bool, bool),
    widths: (u32, u32, u32),
    stripe: bool,
    drop: bool,
    selected: bool,
    cut: bool,
    name: &'a str,
    is_dir: bool,
    is_symlink: bool,
    kind: &'a str,
    size: u64,
    modified: Option<std::time::SystemTime>,
    relative: Option<&'a str>,
    row_height: u32,
    thumb: bool,
    ext: u64,
}

fn row_version<'a>(
    s: &App,
    entry: &'a crate::app::Entry,
    i: usize,
    style: &TableStyle,
    now: DateTime<Local>,
) -> RowVersion<'a> {
    use chrono::Datelike;
    RowVersion {
        day: (now.year(), now.ordinal()),
        dark: s.dark.get(),
        scale: s.scale.get().to_bits(),
        columns: (
            s.config.show_kind,
            s.config.show_size,
            s.config.show_modified,
            s.config.show_thumbnails,
            s.config.system_icons,
        ),
        widths: (
            s.kind_width.to_bits(),
            s.size_width.to_bits(),
            s.date_width.to_bits(),
        ),
        stripe: s.config.zebra_stripes && i % 2 == 1,
        drop: s.drop_row() == Some(i),
        selected: s.is_selected(&entry.id),
        cut: s.is_cut(&entry.path),
        name: &entry.name,
        is_dir: entry.is_dir,
        is_symlink: entry.is_symlink,
        kind: entry.kind(),
        size: entry.size,
        modified: entry.modified,
        relative: entry.relative.as_deref(),
        row_height: style.row_height.to_bits(),
        thumb: s.config.show_thumbnails && s.has_thumbnail(entry),
        ext: extension_version(s, entry),
    }
}

fn extension_version(s: &App, entry: &crate::app::Entry) -> u64 {
    use std::hash::{Hash, Hasher};
    let columns = s.nautilus_columns.columns();
    if columns.is_empty() {
        return 0;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    columns.len().hash(&mut hasher);
    for column in columns {
        column.attribute.hash(&mut hasher);
        s.nautilus_attributes
            .get(&entry.path, &column.attribute)
            .hash(&mut hasher);
    }
    hasher.finish()
}

fn file_row_body(
    s: &App,
    i: usize,
    k: &'static Kit,
    style: TableStyle,
    now: DateTime<Local>,
) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row().key(format!("row-{i}"));
    };
    let entry = &s.entries[index];
    let mut line = row()
        .key(entry.id.clone())
        .role("row")
        .w_full()
        .h(ROW_HEIGHT)
        .center_y()
        .transition(Transition::none())
        .hover_motion(Spring::NONE, Spring::NONE);
    if s.is_cut(&entry.path) {
        line = line.opacity(0.45);
    }
    line = if s.drop_row() == Some(i) {
        line.fill(k.alpha(k.c.text_accent, 0.3))
            .outline(1.0, -1.0, k.c.border_focus)
    } else if s.is_selected(&entry.id) {
        line.fill(style.selected)
    } else if s.config.zebra_stripes && i % 2 == 1 {
        line.fill(style.stripe)
            .hover(style.stripe.mix(style.selected, 0.5))
    } else {
        line.hover(style.stripe.mix(style.selected, 0.5))
    };
    line = line.child(name_cell(s, i, k, style));
    if s.config.show_kind {
        line = line.child(kind_cell(s, i, style, s.kind_width));
    }
    if s.config.show_size {
        line = line.child(size_cell(s, i, style, s.size_width));
    }
    if s.config.show_modified {
        line = line.child(modified_cell(s, i, style, s.date_width, now));
    }
    for column in s.nautilus_columns.columns() {
        line = line.child(extension_cell(s, i, style, column));
    }
    line
}

fn extension_cell(s: &App, i: usize, style: TableStyle, column: &crate::nautilus::Column) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row();
    };
    let value = s
        .nautilus_attributes
        .get(&s.entries[index].path, &column.attribute);
    row()
        .w(crate::nautilus::COLUMN_WIDTH)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .child(
            text(value.to_owned())
                .font(style.font)
                .color(style.muted)
                .truncate()
                .shrink(),
        )
}

fn name_cell(s: &App, i: usize, k: &'static Kit, style: TableStyle) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row();
    };
    let entry = &s.entries[index];
    let glyph = if entry.is_dir {
        &glyphs::FOLDER
    } else {
        file_icon(&entry.name)
    };
    let icon_color = if entry.is_symlink {
        k.c.icon_faint
    } else if entry.is_dir {
        k.c.icon_accent
    } else {
        k.c.icon_muted
    };
    let id = entry.id.clone();
    let name = text(entry.name.clone())
        .key(entry.name_key.clone())
        .font(style.font)
        .color(if entry.is_symlink {
            style.muted
        } else {
            style.text
        })
        .shrink()
        .min_w(0.0)
        .truncate()
        .on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
            s.name_at.insert(id.clone(), rect[0] + rect[2]);
            // The press and rename maths read this, not the view.
            tx.live_only();
        });
    let mut content = row()
        .gap(8.0)
        .center_y()
        .w_full()
        .h_full()
        .child(leading(s, k, entry, glyph, icon_color))
        .child(name);
    if let Some(relative) = &entry.relative {
        content = content.child(
            text(relative.clone())
                .font(style.font)
                .color(k.c.text_faint)
                .shrink()
                .truncate(),
        );
    }
    if entry.is_symlink {
        content = content.child(icon(&icons::LINK, 11.0).color(k.c.icon_faint));
    }
    row()
        .w_full()
        .h_full()
        .grow(1.0)
        .shrink()
        .min_w(200.0)
        .px(style.cell_pad)
        .center_y()
        .child(content)
}

/// The row's leading picture: the thumbnail when one has decoded, the file icon otherwise,
/// both centred in one square so the name after them never moves when a picture lands.
fn leading(
    s: &App,
    k: &'static Kit,
    entry: &crate::app::Entry,
    glyph: &'static rune::Icon,
    icon_color: rune::Color,
) -> El {
    if let Some(image) = s
        .config
        .show_thumbnails
        .then(|| s.thumbnail(entry))
        .flatten()
    {
        el().key(format!("thumb-{}", entry.id))
            .w(THUMB_BOX)
            .h(THUMB_BOX)
            .radius(k.radius.sm)
            .pixels_fit(image.pixels(), SurfaceFit::Fill)
    } else {
        row()
            .w(THUMB_BOX)
            .h(THUMB_BOX)
            .center()
            .child(entry_icon(s, entry, glyph, 16.0, icon_color))
    }
}

fn kind_cell(s: &App, i: usize, style: TableStyle, width: f32) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row();
    };
    row().w(width).h_full().px(style.cell_pad).center_y().child(
        text(s.entries[index].kind().to_owned())
            .font(style.font)
            .color(style.muted)
            .truncate()
            .shrink(),
    )
}

fn size_cell(s: &App, i: usize, style: TableStyle, width: f32) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row();
    };
    let entry = &s.entries[index];
    let (body, font) = if entry.is_dir {
        ("—".to_owned(), style.font)
    } else {
        (format::size(entry.size), style.mono)
    };
    row()
        .w(width)
        .h_full()
        .px(style.cell_pad)
        .justify_end()
        .center_y()
        .child(text(body).font(font).color(style.muted).truncate().shrink())
}

fn modified_cell(s: &App, i: usize, style: TableStyle, width: f32, now: DateTime<Local>) -> El {
    let Some(&index) = s.visible.get(i) else {
        return row();
    };
    row().w(width).h_full().px(style.cell_pad).center_y().child(
        text(format::table_time(s.entries[index].modified, now))
            .font(style.font)
            .color(style.muted)
            .truncate()
            .shrink(),
    )
}

pub(super) fn empty_state(s: &App, k: &'static Kit) -> El {
    let searching = !s.search.text.trim().is_empty();
    let (glyph, title, subtitle) = if s.error.is_some() {
        (
            &glyphs::FOLDER,
            "Can’t open this folder",
            "Pick another place in the sidebar.",
        )
    } else if searching {
        (
            k.glyph.search,
            "No matches",
            "Try a different search or show hidden files.",
        )
    } else if s.in_archive() {
        (
            &glyphs::FOLDER_OPEN,
            "This archive is empty",
            "It holds no files or folders.",
        )
    } else {
        (
            &glyphs::FOLDER_OPEN,
            "This folder is empty",
            "Use New Folder to put something here.",
        )
    };
    let mut state = col()
        .key("empty")
        .w_full()
        .h_full()
        .center()
        .gap(6.0)
        .transition(Transition::none())
        .child(icon(glyph, 40.0).color(k.c.icon_faint))
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_muted))
        .child(
            text(subtitle)
                .font(k.ty.caption())
                .color(k.c.text_faint)
                .align(Align::Center),
        );
    // An empty folder's one obvious next step is the button for it.
    if s.error.is_none() && !searching && !s.in_archive() {
        state = state.child(
            Button::new("New Folder")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .shortcut(s.keybinds.accelerator(Action::NewFolder))
                .on_press_tx(|s: &mut App, tx: &mut Tx| s.new_folder(tx))
                .build(k)
                .key("empty-new-folder"),
        );
    }
    state
}
