//! One row's body: its leading picture, name cell and text columns. The table module keeps
//! the header, the row memo and the geometry; this module builds what a memoized row paints.

use super::{THUMB_BOX, entry_a11y_label, entry_size_text};
use crate::app::{App, Entry};
use crate::format;
use crate::icons;
use chrono::{DateTime, Local};
use rune::{El, Spring, SurfaceFit, Transition, Tx, el, icon, row, text};
use rune_kit::{Kit, TableStyle, file_icon, glyphs};

use super::super::entry_icon;

pub(super) fn file_row_body(
    s: &App,
    entry: &Entry,
    i: usize,
    k: &'static Kit,
    style: TableStyle,
    now: DateTime<Local>,
    picked: bool,
) -> El {
    let mut line = row()
        .key(entry.id.clone())
        .role("row")
        .focus_selected(s.is_selected(&entry.id))
        .row_index(i + 2)
        .w_full()
        .h(style.row_height)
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
    line = line.child(name_cell(s, entry, i, k, style, now));
    if s.config.show_kind {
        column += 1;
        let cell = TextCell(entry, i, style, s.kind_width, column);
        line = line.child(cell.text("kind", entry.kind(), style.font));
    }
    if s.config.show_size {
        column += 1;
        let font = if entry.is_dir { style.font } else { style.mono };
        let cell = TextCell(entry, i, style, s.size_width, column);
        line = line.child(
            cell.text("size", entry_size_text(entry), font)
                .justify_end(),
        );
    }
    if s.config.show_modified {
        column += 1;
        let modified = format::table_time(entry.modified, now);
        let cell = TextCell(entry, i, style, s.date_width, column);
        line = line.child(cell.text("modified", modified, style.font));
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
    line
}

fn name_cell(
    s: &App,
    entry: &Entry,
    i: usize,
    k: &'static Kit,
    style: TableStyle,
    now: DateTime<Local>,
) -> El {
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
    entry: &Entry,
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
pub(crate) fn drag_handle(pic: El, id: &str) -> El {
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

/// The shared frame of the list's kind, size and modified cells: one gridcell's geometry,
/// with the text and font each column chooses.
struct TextCell<'a>(&'a Entry, usize, TableStyle, f32, usize);

impl TextCell<'_> {
    fn text(self, kind: &str, body: impl rune::IntoTextStr, font: rune::TextStyle) -> El {
        let TextCell(entry, index, style, width, column) = self;
        row()
            .key(format!("cell-{kind}-{}", entry.id))
            .role("gridcell")
            .row_index(index + 2)
            .column_index(column)
            .w(width)
            .h_full()
            .px(style.cell_pad)
            .center_y()
            .child(text(body).font(font).color(style.muted).truncate().shrink())
    }
}
