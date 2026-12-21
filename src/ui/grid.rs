use crate::app::{
    App, FILES, GRID_PAD, GRID_ROW_HEIGHT, GRID_TOP_MARGIN, TILE_GAP, TILE_HEIGHT, TILE_WIDTH,
};
use chrono::{DateTime, Local};
use rune::{
    Align, Cursor, El, GrowthSpec, ScrollSpec, Spring, SurfaceFit, Transition, Tx, col, el, memo,
    row, text,
};
use rune_kit::{Kit, ScrollBar, ScrollBarStyle, SortDir, file_icon, glyphs};
use std::borrow::Cow;
use std::path::Path;

use super::entry_icon;
use super::table::{
    HEADER_HEIGHT, browser_style, entry_a11y_label, folder_entrance, mount, sort_label,
};

const SORT_BUTTON_HEIGHT: f32 = 20.0;
// The thumbnail a tile draws, square so the name below it never shifts when one lands.
const THUMB_BOX: f32 = 44.0;

pub(super) fn file_grid(s: &App, k: &'static Kit, cut: bool) -> El {
    let columns = s.grid_columns();
    let rows = s.grid_rows();
    // One clock reading serves every tile's accessible date, as it does every list row.
    let now = crate::clock::now();
    let grid = folder_entrance(cut, col().key("file-grid").w_full().h_full().min_h(0.0));
    let scroll = s.files_scroll();
    let viewport = col()
        .role("grid")
        .label("Files")
        .row_count(rows)
        .column_count(columns)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .focusable(true)
        .no_focus_ring()
        .on_key(|s: &mut App, event, tx| crate::app::viewport_key(s, event, tx))
        // As the list's viewport does: a press in the grid takes the keyboard
        // from the terminal, so typed-ahead keys jump between tiles here instead
        // of going to the shell.
        .on_press(|s: &mut App| s.term.set_focus(false))
        .on_drag(|s: &mut App, drag, tx| crate::app::list_drag(s, drag, tx))
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.row_menu_at(press))
        // Files dropped from another app land in the folder on screen; a folder
        // tile is the innermost target and takes its own drops first.
        .on_drop_files(|s: &mut App, files, tx| s.drop_files_into_cwd(files, tx))
        .accepts_drag(|s: &App, _| s.ext_drag_ok())
        .drop_feedback(|s: &App, info| {
            s.ext_drop_feedback(info, &s.cwd, &s.cwd.display().to_string(), false)
        })
        .transition(mount(cut))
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
        .child(
            col()
                .key("file-grid-rows")
                // The tiles are the grid's own cells; this wrapper is only the scroller's
                // content between the grid and its rows.
                .role("presentation")
                .w_full()
                .pt(GRID_TOP_MARGIN)
                .transition(mount(cut))
                .motion(Spring::NONE)
                .instant_changes()
                .hover_motion_within(Spring::NONE, Spring::NONE)
                .growth(GrowthSpec {
                    spring: Spring::NONE,
                    ..GrowthSpec::default()
                })
                .virtual_rows(
                    rows,
                    GRID_ROW_HEIGHT,
                    move |s: &App, r| match s.listing.row_id(r * columns) {
                        Some(id) => Cow::Owned(format!("grid-row:{id}")),
                        None => Cow::Borrowed("grid-row"),
                    },
                    move |s: &App, r| grid_row(s, r, columns, k, now),
                )
                .virtual_overscan(0.5, 0.25)
                // A fetched thumbnail changes one tile, not the row keys: the tile's own
                // memo version carries it. Bumping this version for every landing would
                // make Rune compare every row's key to find that none moved, which on a
                // large folder costs more than drawing the tile that changed.
                .virtual_rows_version((s.keys_version(), columns)),
        )
        // The bar follows the system show preference and drives the viewport
        // itself; content that fits shows no bar. The row pitch makes drags step
        // by virtual rows.
        .scroll_bar_styled(ScrollBarStyle::from_kit(k).row_pitch(GRID_ROW_HEIGHT));
    grid.child(grid_toolbar(s, k).transition(mount(cut)))
        .child(viewport)
}

fn grid_toolbar(s: &App, k: &'static Kit) -> El {
    let style = browser_style(k);
    let (column, direction) = s.sort_column();
    let sort =
        |id: &'static str, title: &'static str| grid_sort(k, &style, id, title, column, direction);
    let mut bar = row()
        .key("grid-toolbar")
        .role("row")
        .label("Sort")
        .w_full()
        .h(HEADER_HEIGHT)
        .px(GRID_PAD)
        .gap(2.0)
        .center_y()
        // The list header's menu, so columns can be re-shown from the grid too.
        .on_secondary_press(|s: &mut App, press, _: &mut Tx| s.open_header_menu(press))
        // The toolbar sits beside the viewport: a wheel or an edge drag over it belongs to
        // the grid underneath.
        .wheel_scrolls(FILES)
        .child(
            el().key("grid-toolbar-rule")
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(1.0)
                .fill(style.rule),
        )
        .child(sort("name", "Name"));
    // A hidden column's sort button would sort by something the rows do not show.
    for (shown, id, title) in [
        (s.config.show_kind, "kind", "Kind"),
        (s.config.show_size, "size", "Size"),
        (s.config.show_modified, "modified", "Date Modified"),
    ] {
        if shown {
            bar = bar.child(sort(id, title));
        }
    }
    bar
}

fn grid_sort(
    k: &Kit,
    style: &rune_kit::TableStyle,
    id: &'static str,
    title: &'static str,
    column: &str,
    direction: SortDir,
) -> El {
    // The sorted column says so in its name, not only in its chevron: a reader hears
    // which way the tiles are sorted without having to find the arrow.
    let label = if column == id {
        match direction {
            SortDir::Ascending => format!("Sort by {title}, sorted ascending"),
            SortDir::Descending => format!("Sort by {title}, sorted descending"),
        }
    } else {
        format!("Sort by {title}")
    };
    row()
        .key(format!("grid-sort-{id}"))
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .h(SORT_BUTTON_HEIGHT)
        .px(10.0)
        .center_y()
        .radius(k.radius.sm)
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        .on_press(move |s: &mut App| s.sort_by(id))
        .child(sort_label(k, style, id, title, column, direction))
}

fn grid_row(
    s: &App,
    row_index: usize,
    columns: usize,
    k: &'static Kit,
    now: DateTime<Local>,
) -> El {
    let mut line = row()
        .key(format!("grid-row-{row_index}"))
        .role("row")
        .row_index(row_index + 1)
        .w_full()
        .h(GRID_ROW_HEIGHT)
        .px(GRID_PAD)
        .gap(TILE_GAP)
        .transition(Transition::none());
    for column in 0..columns {
        let index = row_index * columns + column;
        if index >= s.listing.len() {
            break;
        }
        line = line.child(grid_tile(s, index, column + 1, k, now).row_index(row_index + 1));
    }
    line
}

fn grid_tile(s: &App, index: usize, column: usize, k: &'static Kit, now: DateTime<Local>) -> El {
    let Some(entry) = s.listing.row(index) else {
        return row().key(format!("grid-tile-{index}"));
    };
    use chrono::Datelike;
    // A thumbnail landing only rebuilds its own tile, not the whole grid it shares a row
    // with: the version names everything the tile paints, and everything its accessible
    // label says (its kind, size and date, whose day the clock's day decides).
    let version = TileVersion {
        day: (now.year(), now.ordinal()),
        name: &entry.name,
        // The same-named tile in another folder wears the same id: its path is what a
        // drop onto it lands in, so the memo must rebuild when the target moves.
        path: &entry.path,
        is_dir: entry.is_dir,
        is_symlink: entry.is_symlink,
        thumb: s.config.show_thumbnails
            && (entry.is_image || entry.is_apk)
            && s.has_thumbnail(entry),
        icons: s.config.system_icons,
        selected: s.is_selected(&entry.id),
        focused: s.listing.focused() == Some(entry.id.as_str()),
        drop: s.drop_row() == Some(index) || s.ext_drop_row.as_deref() == Some(entry.id.as_str()),
        cut: s.is_cut(&entry.path),
        // A picker draws the rows its filter rejects faint: they are not part of an answer.
        picked: s.pick_matches(entry),
        // A search hit from below carries its folder, as the list rows show it: two
        // same-named tiles from different folders must not look identical.
        relative: entry.relative.as_deref(),
        dark: s.dark.get(),
        column,
        kind: entry.kind(),
        size: entry.size,
        modified: entry.modified,
    };
    let picked = version.picked;
    memo(entry.id.clone(), version, || {
        grid_tile_body(s, index, column, k, picked, now)
    })
}

// What a tile paints: the name, its kind, its selection and drag states, the theme and
// whether its thumbnail has decoded. A landed picture flips `thumb` for one tile only.
#[derive(Hash)]
struct TileVersion<'a> {
    name: &'a str,
    path: &'a Path,
    is_dir: bool,
    is_symlink: bool,
    thumb: bool,
    icons: bool,
    selected: bool,
    focused: bool,
    drop: bool,
    cut: bool,
    picked: bool,
    relative: Option<&'a str>,
    dark: bool,
    // Which column of the visual row the tile sits in: the tile's accessible position.
    column: usize,
    // The details the tile's accessible label carries (the list's separate cells): a
    // changed kind, size or date rebuilds the tile here, though nothing painted moves.
    day: (i32, u32),
    kind: &'a str,
    size: u64,
    modified: Option<std::time::SystemTime>,
}

fn grid_tile_body(
    s: &App,
    index: usize,
    column: usize,
    k: &'static Kit,
    picked: bool,
    now: DateTime<Local>,
) -> El {
    let Some(entry) = s.listing.row(index) else {
        return row().key(format!("grid-tile-{index}"));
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
    // The tile is its entry's only accessible cell, so its label carries everything the
    // list's cells carry (see `entry_a11y_label`): the search folder as the caption under
    // the tile shows it, so two same-named tiles from different folders must not read
    // alike, and whether its picture has decoded, which is a swap of the painting alone.
    let thumbnail_loaded =
        s.config.show_thumbnails && (entry.is_image || entry.is_apk) && s.has_thumbnail(entry);
    let tile_label = entry_a11y_label(entry, now, s.is_cut(&entry.path), thumbnail_loaded, true);
    let mut tile = col()
        .key(entry.id.clone())
        .role("gridcell")
        .label(tile_label)
        .focus_selected(s.is_selected(&entry.id))
        .column_index(column)
        .w(TILE_WIDTH)
        .h(TILE_HEIGHT)
        .px(6.0)
        .py(8.0)
        .gap(6.0)
        .radius(k.radius.sm)
        .items_center()
        .justify_center()
        .transition(Transition::none())
        .hover_motion(Spring::NONE, Spring::NONE)
        .child(tile_picture(
            s,
            k,
            entry,
            glyph,
            icon_color,
            if entry.relative.is_some() {
                32.0
            } else {
                THUMB_BOX
            },
        ))
        .child(
            text(entry.name.clone())
                .font(k.ty.caption())
                .color(if entry.is_symlink {
                    k.c.text_muted
                } else {
                    k.c.text_base
                })
                .align(Align::Center)
                .w_full()
                // A name with no spaces in it has no soft break to wrap at, so plain
                // `.wrap()` lets the word run past the tile and over its neighbours.
                .wrap_anywhere()
                .max_lines(if entry.relative.is_some() { 1 } else { 2 }),
        );
    if let Some(relative) = &entry.relative {
        tile = tile.child(
            text(relative.clone())
                .font(k.ty.caption())
                .color(k.c.text_faint)
                .align(Align::Center)
                .w_full()
                .max_lines(1)
                .truncate(),
        );
    }
    if s.is_cut(&entry.path) {
        tile = tile.opacity(0.45);
    }
    if !picked {
        tile = tile.opacity(0.35);
    }
    let drop = s.drop_row() == Some(index) || s.ext_drop_row.as_deref() == Some(entry.id.as_str());
    tile = if drop {
        tile.fill(k.alpha(k.c.text_accent, 0.3))
            .outline(1.0, -1.0, k.c.border_focus)
    } else if s.is_selected(&entry.id) {
        tile.fill(k.alpha(k.c.text_accent, 0.16))
    } else {
        tile.hover(k.c.hover)
    };
    // The focused tile is outlined over its fill, as a drop target is, so of the selected
    // tiles the one the keys walk from can be told apart. A drop target already has the
    // outline; this would only paint it twice.
    if !drop && s.listing.focused() == Some(entry.id.as_str()) {
        tile = tile.outline(1.0, -1.0, k.c.border_focus);
    }
    // A folder tile takes files dropped from another app into itself.
    if entry.is_dir {
        let dest = entry.path.clone();
        let feedback_dest = dest.clone();
        let dest_name = entry.name.clone();
        let hover_id = entry.id.clone();
        tile = tile
            .on_drop_files(move |s: &mut App, files, tx| s.external_drop_into(files, &dest, tx))
            .accepts_drag(|s: &App, _| s.ext_drag_ok())
            .drop_feedback(move |s: &App, info| {
                s.ext_drop_feedback(info, &feedback_dest, &dest_name, false)
            })
            .on_drop_hover(move |s: &mut App, over, _| s.ext_row_hover(&hover_id, over));
    }
    tile
}

/// The tile's picture: the thumbnail when one has decoded, the file icon otherwise,
/// both centred in one square so the name below never moves when a picture lands.
fn tile_picture(
    s: &App,
    k: &'static Kit,
    entry: &crate::app::Entry,
    glyph: &'static rune::Icon,
    icon_color: rune::Color,
    // Smaller when the tile also carries its search folder, so name and caption both fit the
    // tile's fixed height instead of clipping.
    thumbs_side: f32,
) -> El {
    let show_thumb = s.config.show_thumbnails && (entry.is_image || entry.is_apk);
    let pic = if let Some(image) = show_thumb.then(|| s.thumbnail(entry)).flatten() {
        el().key(format!("thumb-{}", entry.id))
            .w(thumbs_side)
            .h(thumbs_side)
            .radius(k.radius.sm)
            .pixels_fit(image.pixels(), SurfaceFit::Fill)
    } else {
        row()
            .w(thumbs_side)
            .h(thumbs_side)
            .center()
            .child(entry_icon(s, entry, glyph, thumbs_side - 10.0, icon_color))
    };
    super::table::drag_handle(pic, &entry.id)
}
