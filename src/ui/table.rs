use crate::app::{App, FILES, ROW_HEIGHT};
use crate::format;
use crate::icons;
use crate::keybinds::Action;
use chrono::{DateTime, Local};
use rune::{
    Align, Cursor, Drag, El, GrowthSpec, Key, Orientation, Phase, ScrollSpec, Spring, SurfaceFit,
    Transition, Tx, col, el, icon, memo, row, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SortDir, TableStyle, file_icon, glyphs};
use std::borrow::Cow;

use super::entry_icon;

// Header height, shared by the grid's sort toolbar so both layouts start items at the same y.
pub(super) const HEADER_HEIGHT: f32 = 32.0;

/// How far one arrow press on a focused resize grip moves the column's edge; Shift takes
/// the coarse step, as the terminal grip's keys do.
const COLUMN_GRIP_STEP: f32 = 16.0;

pub(super) fn browser_style(k: &Kit) -> TableStyle {
    TableStyle {
        row_height: ROW_HEIGHT,
        header_height: HEADER_HEIGHT,
        ..TableStyle::from_kit(k)
    }
}

/// A folder's rows land whole, as a first frame does; the switch between the list and the grid
/// fades them in instead. Rune mounts every element with an entrance, so the root is the one
/// place to say otherwise, and setting it there reaches every part.
///
/// Only entrances are cut. A row that leaves on a folder change carries its own
/// [`Transition::none`], so the old list does not fade out under the new one.
pub(super) fn mount(cut: bool) -> Transition {
    if cut {
        Transition::none()
    } else {
        Transition::opacity()
    }
}

pub(super) fn folder_entrance(cut: bool, root: El) -> El {
    if cut {
        root.instant_entrances()
    } else {
        root.transition(Transition::none())
    }
}

pub(super) fn file_table(s: &App, k: &'static Kit, cut: bool) -> El {
    let style = browser_style(k);
    let viewport = col()
        .role("rowgroup")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .focusable(true)
        .no_focus_ring()
        .on_key(|s: &mut App, event, tx| crate::app::viewport_key(s, event, tx))
        .on_press(|s: &mut App| s.term.set_focus(false))
        .on_drag(|s: &mut App, drag, tx| crate::app::list_drag(s, drag, tx))
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.row_menu_at(press))
        // Files dropped from another app into the empty space land in the folder on screen;
        // a folder row is the innermost target and takes its own drops first.
        .on_drop_files(|s: &mut App, files, tx| s.drop_files_into_cwd(files, tx))
        .accepts_drag(|s: &App, _| s.ext_drag_ok())
        .drop_feedback(|s: &App, info| {
            s.ext_drop_feedback(info, &s.cwd, &s.cwd.display().to_string(), false)
        });
    // The header is the grid's first row, so its column headers name the cells below them. The
    // scrolling body is a row group inside the same grid; the scroll content in between is
    // presentation, leaving the body rows as the group's own.
    let table = folder_entrance(
        cut,
        col()
            .key("file-table")
            .role("grid")
            .label("Files")
            .row_count(s.listing.len() + 1)
            .column_count(visible_columns(s))
            .w_full()
            .h_full()
            .min_h(0.0),
    );
    let scroll = s.files_scroll();
    table.child(file_header(s, k, &style)).child(
        viewport
            .key(FILES)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |at| scroll.set(at))
            .on_layout_tx(|s: &mut App, rect, tx: &mut Tx| {
                if !s.record_view(rect) {
                    tx.live_only();
                }
            })
            .child(file_rows(s, k, style)),
    )
}

fn file_header(s: &App, k: &Kit, style: &TableStyle) -> El {
    let (column, direction) = s.sort_column();
    let mut index = 1;
    let mut header = row()
        .key("header")
        .role("row")
        .row_index(1)
        .w_full()
        .h(style.header_height)
        .center_y()
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.open_header_menu(press))
        // The header sits beside the viewport: a wheel or an edge drag over it belongs to
        // the list underneath, as the dropped files it already takes do.
        .wheel_scrolls(FILES)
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
            index,
        ));
    if s.config.show_kind {
        index += 1;
        header = header.child(header_cell(
            k,
            style,
            "kind",
            "Kind",
            Some(s.kind_width),
            Align::Start,
            column,
            direction,
            index,
        ));
    }
    if s.config.show_size {
        index += 1;
        header = header.child(header_cell(
            k,
            style,
            "size",
            "Size",
            Some(s.size_width),
            Align::End,
            column,
            direction,
            index,
        ));
    }
    if s.config.show_modified {
        index += 1;
        header = header.child(header_cell(
            k,
            style,
            "modified",
            "Date Modified",
            Some(s.date_width),
            Align::Start,
            column,
            direction,
            index,
        ));
    }
    for column in s.nautilus_columns.columns() {
        index += 1;
        header = header.child(extension_header_cell(style, column, index));
    }
    header
}

fn extension_header_cell(style: &TableStyle, column: &crate::nautilus::Column, index: usize) -> El {
    row()
        .role("columnheader")
        .label(column.label.clone())
        .column_index(index)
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
    index: usize,
) -> El {
    // The sorted column says so in its name, not only in its chevron, and carries the
    // same state for assistive technology that reads `aria-sort` rather than the name.
    let sorted = (column == id).then_some(direction == SortDir::Ascending);
    let label = match sorted {
        Some(true) => format!("{title}, sorted ascending"),
        Some(false) => format!("{title}, sorted descending"),
        None => title.to_owned(),
    };
    let mut cell = row()
        .role("columnheader")
        .label(label)
        .sorted(sorted)
        .column_index(index)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        // A Tab stop like the grid's sort buttons, so the columns can be sorted from
        // the keyboard: Return (or Space) presses it as a click does.
        .focusable(true)
        .press_on_return()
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
        .role("separator")
        .label(format!("Resize {title}"))
        .orientation(Orientation::Vertical)
        .focusable(true)
        .pin(None, Some(6.0), Some(-4.0), Some(6.0))
        .w(9.0)
        .justify_center()
        .cursor(Cursor::ResizeColumn)
        .on_key(move |s: &mut App, event, _| {
            let step = if event.mods.shift {
                COLUMN_GRIP_STEP * 4.0
            } else {
                COLUMN_GRIP_STEP
            };
            match event.key {
                Key::Left => {
                    s.resize_column(id, width - step);
                    s.remember_columns();
                    true
                }
                Key::Right => {
                    s.resize_column(id, width + step);
                    s.remember_columns();
                    true
                }
                Key::Home => {
                    s.reset_column(id);
                    true
                }
                _ => false,
            }
        })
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
        // The rows are the grid's own, not a generic group's: Rune's row and column
        // indices are read from the grid down, and this wrapper is only the scroller's
        // content.
        .role("presentation")
        .w_full()
        .motion(Spring::NONE)
        .instant_changes()
        .hover_motion_within(Spring::NONE, Spring::NONE)
        .growth(GrowthSpec {
            spring: Spring::NONE,
            ..GrowthSpec::default()
        })
        .virtual_rows(
            s.listing.len(),
            ROW_HEIGHT,
            |s: &App, i| Cow::Borrowed(s.listing.row_id(i).unwrap_or_default()),
            move |s: &App, i| file_row(s, i, k, style, now),
        )
        .virtual_overscan(0.5, 0.25)
        .virtual_rows_version(s.keys_version())
}

/// The columns the list shows: the name always, then each optional one in header order.
fn visible_columns(s: &App) -> usize {
    1 + usize::from(s.config.show_kind)
        + usize::from(s.config.show_size)
        + usize::from(s.config.show_modified)
        + s.nautilus_columns.columns().len()
}

/// The size a row shows for `entry`: a folder has no size to show, so its cell is a dash,
/// and a file's is the same formatted size its Size cell carries.
pub(super) fn entry_size_text(entry: &crate::app::Entry) -> String {
    if entry.is_dir {
        "—".to_owned()
    } else {
        format::size(entry.size)
    }
}

/// What assistive technology hears for a file entry, composed in one place so the list and
/// the grid cannot drift apart: the name and its search folder when it was found below the
/// one on screen, then — where the entry does not already carry its own cells for them, as
/// a grid tile's single cell must — its kind, size and modified date, and finally the
/// states painting alone would show: a cut entry's dimming and a loaded thumbnail. This
/// sets only the accessible name; the strings drawn on screen are the separate `text(..)`
/// elements beside it, so neither changes what is painted.
pub(super) fn entry_a11y_label(
    entry: &crate::app::Entry,
    now: DateTime<Local>,
    cut: bool,
    thumbnail_loaded: bool,
    with_details: bool,
) -> String {
    let mut label = match entry.relative.as_deref() {
        Some(relative) => format!("{}, {}", entry.name, relative),
        None => entry.name.clone(),
    };
    if with_details {
        label.push_str(", ");
        label.push_str(entry.kind());
        label.push_str(", ");
        label.push_str(&entry_size_text(entry));
        label.push_str(", ");
        label.push_str(&format::table_time(entry.modified, now));
    }
    if cut {
        label.push_str(", cut");
    }
    if with_details && thumbnail_loaded {
        label.push_str(", thumbnail loaded");
    }
    label
}

fn file_row(s: &App, i: usize, k: &'static Kit, style: TableStyle, now: DateTime<Local>) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row().key(format!("row-{i}"));
    };
    let version = row_version(s, entry, i, &style, now);
    let picked = version.picked;
    memo(entry.id.clone(), version, || {
        file_row_body(s, i, k, style, now, picked)
    })
}

// What a row paints: the entry's own content, its three row positions (the parity of the stripe,
// the drag's drop target and the accessible place), the theme and the clock's day. A commit that
// changed none of these reuses the built row, which is what keeps a re-windowing commit off the
// visible rows; a row that moved keeps its id and builds again, so a screen reader reads its new
// place.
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
    index: usize,
    selected: bool,
    focused: bool,
    cut: bool,
    // Whether the picker's filter accepts the row; a row it rejects is drawn faint and is not
    // part of the answer.
    picked: bool,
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
        drop: s.drop_row() == Some(i) || s.ext_drop_row.as_deref() == Some(entry.id.as_str()),
        index: i,
        selected: s.is_selected(&entry.id),
        focused: s.listing.focused() == Some(entry.id.as_str()),
        cut: s.is_cut(&entry.path),
        picked: s.pick_matches(entry),
        name: &entry.name,
        is_dir: entry.is_dir,
        is_symlink: entry.is_symlink,
        kind: entry.kind(),
        size: entry.size,
        modified: entry.modified,
        relative: entry.relative.as_deref(),
        row_height: style.row_height.to_bits(),
        thumb: s.config.show_thumbnails
            && (entry.is_image || entry.is_apk)
            && s.has_thumbnail(entry),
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
    picked: bool,
) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row().key(format!("row-{i}"));
    };
    let mut line = row()
        .key(entry.id.clone())
        .role("row")
        .focus_selected(s.is_selected(&entry.id))
        .row_index(i + 2)
        .w_full()
        .h(ROW_HEIGHT)
        .center_y()
        .transition(Transition::none())
        .hover_motion(Spring::NONE, Spring::NONE);
    if s.is_cut(&entry.path) {
        line = line.opacity(0.45);
    }
    if !picked {
        line = line.opacity(0.35);
    }
    let drop = s.drop_row() == Some(i) || s.ext_drop_row.as_deref() == Some(entry.id.as_str());
    line = if drop {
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
    // The focused row is outlined over its fill, as a drop target is, so of the selected
    // rows the one the keys walk from can be told apart. A drop target already has the
    // outline; this would only paint it twice.
    if !drop && s.listing.focused() == Some(entry.id.as_str()) {
        line = line.outline(1.0, -1.0, k.c.border_focus);
    }
    let mut column = 1;
    line = line.child(name_cell(s, i, k, style, now));
    if s.config.show_kind {
        column += 1;
        line = line.child(kind_cell(s, i, style, s.kind_width, column));
    }
    if s.config.show_size {
        column += 1;
        line = line.child(size_cell(s, i, style, s.size_width, column));
    }
    if s.config.show_modified {
        column += 1;
        line = line.child(modified_cell(s, i, style, s.date_width, now, column));
    }
    // A folder row takes files dropped from another app into itself; a file row takes none,
    // and the drop falls through to the folder on screen around it.
    if entry.is_dir {
        let dest = entry.path.clone();
        let feedback_dest = dest.clone();
        let dest_name = entry.name.clone();
        let hover_id = entry.id.clone();
        line = line
            .on_drop_files(move |s: &mut App, files, tx| s.external_drop_into(files, &dest, tx))
            .accepts_drag(|s: &App, _| s.ext_drag_ok())
            .drop_feedback(move |s: &App, info| {
                s.ext_drop_feedback(info, &feedback_dest, &dest_name, false)
            })
            .on_drop_hover(move |s: &mut App, over, _| s.ext_row_hover(&hover_id, over));
    }
    for spec in s.nautilus_columns.columns() {
        column += 1;
        line = line.child(extension_cell(s, i, style, spec, column));
    }
    line
}

fn extension_cell(
    s: &App,
    i: usize,
    style: TableStyle,
    column: &crate::nautilus::Column,
    column_index: usize,
) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row();
    };
    let value = s.nautilus_attributes.get(&entry.path, &column.attribute);
    row()
        .role("gridcell")
        .row_index(i + 2)
        .w(crate::nautilus::COLUMN_WIDTH)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .column_index(column_index)
        .child(
            text(value.to_owned())
                .font(style.font)
                .color(style.muted)
                .truncate()
                .shrink(),
        )
}

fn name_cell(s: &App, i: usize, k: &'static Kit, style: TableStyle, now: DateTime<Local>) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row();
    };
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
        .key(format!("cell-name-{}", entry.id))
        .role("gridcell")
        // The list's kind, size and date are their own cells, so this cell names only the
        // entry (and its search folder): a cut entry says so here, where its dimming is
        // otherwise painting alone.
        .label(entry_a11y_label(
            entry,
            now,
            s.is_cut(&entry.path),
            false,
            false,
        ))
        .row_index(i + 2)
        .column_index(1)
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
    let show_thumb = s.config.show_thumbnails && (entry.is_image || entry.is_apk);
    let pic = if let Some(image) = show_thumb.then(|| s.thumbnail(entry)).flatten() {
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
    };
    drag_handle(pic, &entry.id)
}

/// The drag-out handle on a row's picture. Dragging it out of the window is an OS drag to
/// another app (or back onto this window's own targets); press and double-press still select
/// and open, because a drag-out element's press never reaches the list's own drag handling.
/// The name beside it keeps the internal drag, with its marquee geography and place bands.
pub(super) fn drag_handle(pic: El, id: &str) -> El {
    let pressed = id.to_owned();
    let started = id.to_owned();
    let ended = id.to_owned();
    let clicked = id.to_owned();
    let opened = id.to_owned();
    pic.drag_out(move |s: &App| s.drag_out_item(&pressed))
        .drag_threshold(3.0)
        .on_drag_start(move |s: &mut App, _| {
            s.begin_external_drag(&started);
        })
        .on_drag_end(move |s: &mut App, outcome, _| s.finish_external_drag(&ended, outcome))
        // The picture's press is its own, so the viewport's terminal-defocusing press
        // never reaches it: defocus here as well, or the one part of a row or tile a
        // reader would click first would leave the shell its keys.
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.term.set_focus(false);
            s.click_row_id(&clicked, tx.mods(), tx);
        })
        // A modified double press extends or toggles the selection, as it does on the row:
        // only a plain double press opens from the picture.
        .on_double_press(move |s: &mut App, tx: &mut Tx| {
            let mods = tx.mods();
            if mods.shift || mods.cmd || mods.ctrl {
                s.click_row_id(&opened, mods, tx);
            } else {
                s.activate_id(&opened);
            }
        })
}

fn kind_cell(s: &App, i: usize, style: TableStyle, width: f32, column: usize) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row();
    };
    row()
        .key(format!("cell-kind-{}", entry.id))
        .role("gridcell")
        .row_index(i + 2)
        .column_index(column)
        .w(width)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .child(
            text(entry.kind().to_owned())
                .font(style.font)
                .color(style.muted)
                .truncate()
                .shrink(),
        )
}

fn size_cell(s: &App, i: usize, style: TableStyle, width: f32, column: usize) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row();
    };
    let body = entry_size_text(entry);
    let font = if entry.is_dir { style.font } else { style.mono };
    row()
        .key(format!("cell-size-{}", entry.id))
        .role("gridcell")
        .row_index(i + 2)
        .column_index(column)
        .w(width)
        .h_full()
        .px(style.cell_pad)
        .justify_end()
        .center_y()
        .child(text(body).font(font).color(style.muted).truncate().shrink())
}

fn modified_cell(
    s: &App,
    i: usize,
    style: TableStyle,
    width: f32,
    now: DateTime<Local>,
    column: usize,
) -> El {
    let Some(entry) = s.listing.row(i) else {
        return row();
    };
    row()
        .key(format!("cell-modified-{}", entry.id))
        .role("gridcell")
        .row_index(i + 2)
        .column_index(column)
        .w(width)
        .h_full()
        .px(style.cell_pad)
        .center_y()
        .child(
            text(format::table_time(entry.modified, now))
                .font(style.font)
                .color(style.muted)
                .truncate()
                .shrink(),
        )
}

pub(super) fn empty_state(s: &App, k: &'static Kit) -> El {
    let searching = !s.search.text.trim().is_empty();
    let picker = s.pick.is_some();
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
            // A dialog has no New Folder button to point at.
            if picker {
                "It holds no files or folders."
            } else {
                "Use New Folder to put something here."
            },
        )
    };
    // An empty folder keeps the viewport's own handlers: its right-click is the folder menu,
    // its keys are the list's keys, and its rect is the rows_view the drag and menu maths read.
    // Without them an empty folder was the one place none of that reached.
    let mut state = col()
        .key("empty")
        .role("rowgroup")
        .label("Files")
        .w_full()
        .h_full()
        .center()
        .gap(6.0)
        .transition(Transition::none())
        .focusable(true)
        .on_key(|s: &mut App, event, tx| crate::app::viewport_key(s, event, tx))
        // As the list's viewport does: a press in an empty folder takes the keyboard
        // from the terminal here too, empty space included.
        .on_press(|s: &mut App| s.term.set_focus(false))
        .on_drag(|s: &mut App, drag, tx| crate::app::list_drag(s, drag, tx))
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.row_menu_at(press))
        .on_layout_tx(|s: &mut App, rect, tx: &mut Tx| {
            if s.rows_view != rect {
                s.rows_view = rect;
            } else {
                tx.live_only();
            }
        })
        .on_drop_files(|s: &mut App, files, tx| s.drop_files_into_cwd(files, tx))
        .accepts_drag(|s: &App, _| s.ext_drag_ok())
        .drop_feedback(|s: &App, info| {
            s.ext_drop_feedback(info, &s.cwd, &s.cwd.display().to_string(), false)
        })
        .child(icon(glyph, 40.0).color(k.c.icon_faint))
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_muted))
        .child(
            text(subtitle)
                .font(k.ty.caption())
                .color(k.c.text_faint)
                .align(Align::Center),
        );
    // An empty folder's one obvious next step is the button for it, which a dialog has not.
    if !picker && s.error.is_none() && !searching && !s.in_archive() {
        state = state.child(
            Button::new("New Folder")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .shortcut(s.keybinds.accelerator(Action::NewFolder))
                .on_press(|s: &mut App, tx: &mut Tx| s.new_folder(tx))
                .build(k)
                .key("empty-new-folder"),
        );
    }
    state
}
