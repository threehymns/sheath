use crate::app::{App, PREVIEW_LIMIT, Preview, Sheet};
use crate::format;
use rune::{Align, DragAutoScroll, El, ScrollSpec, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, file_icon, glyphs};

use super::entry_icon;

pub(super) fn inspector(s: &App, k: &'static Kit) -> El {
    if s.selection_len() > 1 {
        return selection_inspector(s, k);
    }
    let Some(entry) = s.selected_entry() else {
        return col()
            .key("inspector")
            .instant_changes()
            .w_full()
            .h_full()
            .px(20.0)
            .center()
            .gap(8.0)
            .child(icon(&glyphs::FILE, 40.0).color(k.c.icon_faint))
            .child(
                text("No selection")
                    .font(k.ty.ui_medium)
                    .color(k.c.text_muted),
            )
            .child(
                text("Select a file or folder to inspect it.")
                    .font(k.ty.caption())
                    .color(k.c.text_faint)
                    .align(Align::Center),
            );
    };
    let glyph = if entry.is_dir {
        &glyphs::FOLDER
    } else {
        file_icon(&entry.name)
    };
    let icon_color = if entry.is_dir {
        k.c.icon_accent
    } else {
        k.c.icon_muted
    };
    // An archived entry's own path runs through the archive file (`…/a.zip/inner`) and
    // names nothing on disk, so the archive itself is where it lives: `copied_path`
    // stands it in, as Copy Path does below. On disk the Where row is the holding folder.
    let parent = if s.in_archive() {
        s.copied_path(&entry.path).display().to_string()
    } else {
        entry
            .path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    };
    let mut panel = col()
        .key("inspector")
        .instant_changes()
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(3.0)
                .center()
                .child(entry_icon(s, entry, glyph, 52.0, icon_color))
                .child(
                    text(entry.name.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .align(Align::Center)
                        .max_lines(2)
                        .w_full(),
                )
                .child(
                    text(entry.kind())
                        .font(k.ty.caption())
                        .color(k.c.text_muted)
                        .align(Align::Center)
                        .w_full(),
                ),
        )
        .child(rule(k))
        .child(info_section(s, k, entry, &parent))
        .child(actions(s, k, entry))
        .child(rule(k))
        .child(preview_section(s, k));
    if entry.readonly {
        panel = panel.child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(k.glyph.lock, 12.0).color(k.c.text_faint))
                .child(text("Read-only").font(k.ty.caption()).color(k.c.text_faint)),
        );
    }
    panel
}

fn selection_inspector(s: &App, k: &Kit) -> El {
    let count = s.selection_len();
    let (folders, size) = s.selection_stats();
    let files = count - folders;
    col()
        .key("inspector")
        .instant_changes()
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .child(
            col()
                .key("selection-summary")
                .w_full()
                .gap(3.0)
                .center()
                .child(icon(&glyphs::FOLDER, 52.0).color(k.c.icon_accent))
                .child(
                    text(format!("{count} items selected"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .align(Align::Center)
                        .w_full(),
                )
                .child(
                    text("Move and Trash act on all of them.")
                        .font(k.ty.caption())
                        .color(k.c.text_muted)
                        .align(Align::Center)
                        .w_full(),
                ),
        )
        .child(rule(k))
        .child(
            col()
                .key("info")
                .w_full()
                .gap(6.0)
                .child(info_row(k, "Items", count.to_string()))
                .child(info_row(
                    k,
                    "Folders",
                    if folders == 0 {
                        "—".into()
                    } else {
                        folders.to_string()
                    },
                ))
                .child(info_row(
                    k,
                    "Files",
                    if files == 0 {
                        "—".into()
                    } else {
                        files.to_string()
                    },
                ))
                .child(info_row(
                    k,
                    "Size",
                    selection_size_label(folders, files, size),
                )),
        )
        .child(rule(k))
        .child(
            text("Select one item to inspect it.")
                .font(k.ty.caption())
                .color(k.c.text_faint)
                .wrap(),
        )
}

/// The Size row for several chosen rows. A folder's contents are never walked here, so a
/// folder among them makes the sum of the files alone a partial total wearing a total's
/// clothes: like a single folder whose size was never calculated, it reads as a dash.
fn selection_size_label(folders: usize, files: usize, size: u64) -> String {
    if folders > 0 || files == 0 {
        "—".into()
    } else {
        format::size(size)
    }
}

/// The names a trash or delete sheet lists for its batch: taken once when the sheet
/// opened (see `Sheet::names`), so painting the sheet only clones that short text.
/// The snapshot stays as opened; when a reload has since removed targets
/// (`Sheet::missing`), the sheet says so under it instead of presenting the whole
/// opening batch as what Confirm will remove.
pub(super) fn selection_names(sheet: &Sheet, k: &Kit) -> El {
    let mut body = col().gap(2.0).child(
        text(sheet.names.clone())
            .font(k.ty.caption())
            .color(k.c.text_muted)
            .wrap(),
    );
    if let Some(note) = selection_stale_note(sheet.missing) {
        body = body.child(text(note).font(k.ty.caption()).color(k.c.text_muted).wrap());
    }
    body
}

fn selection_stale_note(missing: usize) -> Option<String> {
    match missing {
        0 => None,
        1 => Some("1 item is no longer here and won’t be removed.".into()),
        count => Some(format!(
            "{count} items are no longer here and won’t be removed."
        )),
    }
}

fn rule(k: &Kit) -> El {
    el().h(1.0).w_full().fill(k.c.border_muted)
}

fn info_row(k: &Kit, label: &str, value: String) -> El {
    info_row_with_help(k, label, value, String::new())
}

fn info_row_with_help(k: &Kit, label: &str, value: String, help: String) -> El {
    let mut value_el = text(value)
        .font(k.ty.caption())
        .color(k.c.text_muted)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .truncate();
    if !help.is_empty() {
        value_el = value_el.help(help);
    }
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(label)
                .font(k.ty.caption())
                .color(k.c.text_faint)
                .w(66.0),
        )
        .child(value_el)
}

fn info_section(s: &App, k: &Kit, entry: &crate::app::Entry, parent: &str) -> El {
    let mut info = col()
        .key("info")
        .w_full()
        .gap(6.0)
        .child(info_row(k, "Size", size_label(s, entry)))
        .child(info_row(k, "Created", format::full_time(entry.created)))
        .child(info_row(k, "Modified", format::full_time(entry.modified)))
        .child(info_row(k, "Permissions", entry.permissions.clone()))
        .child(info_row_with_help(
            k,
            "Where",
            parent.to_owned(),
            parent.to_owned(),
        ));
    if entry.is_dir {
        info = info.child(
            row().w_full().justify_end().child(
                Button::new(if s.folder_size.is_some() {
                    "Recalculate Size"
                } else {
                    "Calculate Size"
                })
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(s.folder_size_pending())
                .on_press(|s: &mut App| s.calculate_folder_size())
                .build(k)
                .key("calculate-size"),
            ),
        );
    }
    info
}

fn size_label(s: &App, entry: &crate::app::Entry) -> String {
    if !entry.is_dir {
        return format::size(entry.size);
    }
    match s.folder_size {
        Some((bytes, items)) => {
            // A walk that skipped something unreadable counted a floor, not the folder.
            let size = format::size(bytes);
            let size = if s.folder_size_incomplete() {
                format!("at least {size}")
            } else {
                size
            };
            format!("{size} · {items} items")
        }
        None if s.folder_size_pending() => "Calculating…".into(),
        None => "—".into(),
    }
}

fn actions(s: &App, k: &Kit, entry: &crate::app::Entry) -> El {
    // An archive entry's own path runs through the archive file and names nothing on disk;
    // `copied_path` stands the archive itself in for its entries.
    let path = s.copied_path(&entry.path).to_string_lossy().into_owned();
    row()
        .key("actions")
        .w_full()
        .gap(8.0)
        .child(
            Button::new("Open")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.open_selected())
                .build(k)
                .grow(1.0),
        )
        .child(
            // No shortcut is drawn: this button copies the inspected entry alone, while
            // the CopyPath chord copies every selected path.
            Button::new("Copy Path")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |_: &mut App, tx: &mut Tx| tx.copy(path.clone()))
                .build(k),
        )
}

/// The slice of a text preview the pane draws: its first 6,000 characters, with a "…"
/// on its own line when the text runs past them, so the cut reads as a cut.
fn preview_text(body: &str) -> String {
    let mut shown: String = body.chars().take(6_000).collect();
    if body.chars().nth(6_000).is_some() {
        shown.push_str("\n…");
    }
    shown
}

fn preview_section(s: &App, k: &'static Kit) -> El {
    let mut panel = col()
        .key("preview")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .child(
            text("Preview")
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        );
    match &s.preview {
        Some(Preview::Text(body)) if body.is_empty() => {
            panel = panel.child(note(k, "Empty file"));
        }
        Some(Preview::Text(body)) => {
            let body = preview_text(body);
            panel = panel.child(
                col()
                    .key("preview-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll_edge_fade(12.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_drag_auto_scroll(DragAutoScroll::default().on_pointer_drag(true))
                    .child(
                        el().w_full()
                            .padding(10.0)
                            .radius(k.radius.md)
                            .fill(k.c.layer_02)
                            .child(
                                text(body)
                                    .font(k.ty.mono.lh(16.0))
                                    .color(k.c.text_muted)
                                    .wrap_anywhere(),
                            ),
                    ),
            );
        }
        Some(Preview::Image) => {
            let picture = s.preview_image.as_ref().and_then(|image| {
                let [width, height] = image.size()?;
                let ratio = width as f32 / height.max(1) as f32;
                Some(
                    el().key("preview-image")
                        .aspect_fit(ratio)
                        .radius(k.radius.md)
                        .pixels_fit(image.pixels(), SurfaceFit::Fill),
                )
            });
            if let Some(picture) = picture {
                panel = panel.child(
                    col()
                        .key("preview-stage")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .center()
                        .child(picture),
                );
            } else if let Some(err) = s.preview_error.as_deref() {
                panel = panel.child(note(k, format!("Could not decode picture: {err}")));
            } else if let Some(err) = s.preview_image.as_ref().and_then(|i| i.error()) {
                panel = panel.child(note(k, format!("Could not decode picture: {err}")));
            } else {
                panel = panel.child(note(k, "Decoding the picture…"));
            }
        }
        Some(Preview::Reading) => panel = panel.child(note(k, "Reading…")),
        Some(Preview::Folder(None)) => panel = panel.child(note(k, "Counting…")),
        Some(Preview::Folder(Some(count))) => {
            let label = if *count == 1 {
                "1 item".to_owned()
            } else {
                format!("{count} items")
            };
            panel = panel.child(note(k, label));
        }
        Some(Preview::TooLarge) => {
            panel = panel.child(note(
                k,
                format!(
                    "Too large to preview · {} limit",
                    crate::format::size(PREVIEW_LIMIT)
                ),
            ))
        }
        Some(Preview::Binary) => panel = panel.child(note(k, "No text preview")),
        None => panel = panel.child(note(k, "No preview")),
    }
    panel
}

fn note(k: &Kit, body: impl Into<String> + rune::IntoTextStr) -> El {
    text(body)
        .font(k.ty.caption())
        .color(k.c.text_faint)
        .py(4.0)
        .wrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_with_a_folder_shows_no_partial_size() {
        assert_eq!(
            selection_size_label(1, 1, 24),
            "—",
            "the files' bytes alone are not the selection's size"
        );
        assert_eq!(
            selection_size_label(1, 0, 0),
            "—",
            "folders alone have no shown size, as a single folder does"
        );
    }

    #[test]
    fn a_stale_sheet_batch_names_how_many_targets_a_reload_removed() {
        assert_eq!(
            selection_stale_note(0),
            None,
            "an unchanged batch is silent"
        );
        assert_eq!(
            selection_stale_note(1).as_deref(),
            Some("1 item is no longer here and won’t be removed.")
        );
        assert_eq!(
            selection_stale_note(2).as_deref(),
            Some("2 items are no longer here and won’t be removed.")
        );
    }

    #[test]
    fn a_selection_of_files_shows_their_size() {
        assert_eq!(selection_size_label(0, 2, 24), "24 B");
    }

    #[test]
    fn a_text_preview_past_the_slice_is_marked_as_cut() {
        assert_eq!(preview_text("short"), "short", "short text is drawn whole");
        let whole = "a".repeat(6_000);
        assert_eq!(
            preview_text(&whole),
            whole,
            "text that exactly fills the slice is not cut"
        );
        let longer = format!("{whole}b");
        let shown = preview_text(&longer);
        assert!(
            shown.ends_with("\n…"),
            "past the slice the cut is marked: {:?}…",
            &shown[..16]
        );
        assert_eq!(
            shown.chars().count(),
            6_002,
            "the marker rides on the 6,000 drawn characters"
        );
        assert!(
            shown.starts_with(&whole),
            "the drawn characters are the text's own first slice"
        );
    }
}
