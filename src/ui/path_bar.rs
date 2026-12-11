use crate::app::App;
use crate::icons;
use crate::keybinds::Action;
use rune::{Cursor, El, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

pub(super) fn path_bar(s: &App, k: &'static Kit) -> El {
    let crumbs = s.crumbs();
    let mut bar = row()
        .key("path-bar")
        .role("navigation")
        .label(format!("Current folder: {}", s.location_label()))
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(2.0)
        .center_y()
        .child(icon(&icons::DRIVE, 14.0).color(k.c.icon_faint));
    let last = crumbs.len().saturating_sub(1);
    let shown: Vec<usize> = if crumbs.len() <= 4 {
        (0..crumbs.len()).collect()
    } else {
        vec![0, crumbs.len() - 3, crumbs.len() - 2, crumbs.len() - 1]
    };
    let mut previous: Option<usize> = None;
    let mut first = true;
    for index in shown {
        if !first {
            bar = bar.child(icon(&icons::CHEVRON_RIGHT, 11.0).color(k.c.icon_faint));
        }
        if previous.is_some_and(|p| index > p + 1) {
            bar = bar.child(
                text("…")
                    .a11y_hidden()
                    .font(k.ty.ui)
                    .color(k.c.text_faint)
                    .px(4.0),
            );
            bar = bar.child(icon(&icons::CHEVRON_RIGHT, 11.0).color(k.c.icon_faint));
        }
        let (name, target) = &crumbs[index];
        let label = shorten(name, 24);
        // A crumb is a drop target for ancestors: its rect is recorded for the drag aim, and
        // it paints the highlight while a drag is over it. Archive crumbs take no registration:
        // an archive aims at nothing.
        let folder = match target {
            crate::app::Location::Folder(path) => Some(path.clone()),
            crate::app::Location::Archive { .. } => None,
        };
        let targeted = folder.as_ref().is_some_and(|path| {
            s.drop_crumb() == Some(path.as_path())
                || s.ext_drop_crumb.as_deref() == Some(path.as_path())
        });
        if index == last {
            // The current folder's crumb is not a link — pressing it would go nowhere —
            // but it still says, in its full unshortened name, that it is the folder on
            // screen, as the bar's own "Current folder: …" label does for the whole.
            let mut crumb = text(label)
                .label(format!("{name} (current folder)"))
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .px(5.0)
                .py(3.0)
                .radius(k.radius.sm)
                .truncate();
            if targeted {
                crumb = crumb.fill(k.alpha(k.c.text_accent, 0.3));
            }
            if let Some(path) = &folder {
                let dest = path.clone();
                let feedback_dest = dest.clone();
                let dest_name = name.clone();
                let hover_path = path.clone();
                crumb = crumb
                    .on_drop_files(move |s: &mut App, files, tx| {
                        s.external_drop_into(files, &dest, tx)
                    })
                    .accepts_drag(|s: &App, _| s.ext_drag_ok())
                    .drop_feedback(move |s: &App, info| {
                        s.ext_drop_feedback(info, &feedback_dest, &dest_name, false)
                    })
                    .on_drop_hover(move |s: &mut App, over, _| {
                        s.ext_crumb_hover(&hover_path, over)
                    });
            }
            if let Some(path) = folder {
                crumb = crumb.on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
                    if !s.set_crumb_at(path.clone(), rect) {
                        tx.live_only();
                    }
                });
            }
            bar = bar.child(crumb);
        } else {
            let help = target.label();
            let target = target.clone();
            // A link in name as well as in look: its accessible name is the crumb's full
            // name, not the shortened text on screen, and it is a Tab stop whose Return
            // press goes there as a click does. The full path stays the tooltip's job.
            let mut crumb = text(label)
                .role("link")
                .label(name.clone())
                .focusable(true)
                .press_on_return()
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .px(5.0)
                .py(3.0)
                .radius(k.radius.sm)
                .truncate()
                .hover(k.c.hover)
                .cursor(Cursor::Pointer)
                .help(help)
                .on_press(move |s: &mut App| s.go_location(target.clone()));
            if targeted {
                crumb = crumb.fill(k.alpha(k.c.text_accent, 0.3));
            }
            if let Some(path) = &folder {
                let dest = path.clone();
                let feedback_dest = dest.clone();
                let dest_name = name.clone();
                let hover_path = path.clone();
                crumb = crumb
                    .on_drop_files(move |s: &mut App, files, tx| {
                        s.external_drop_into(files, &dest, tx)
                    })
                    .accepts_drag(|s: &App, _| s.ext_drag_ok())
                    .drop_feedback(move |s: &App, info| {
                        s.ext_drop_feedback(info, &feedback_dest, &dest_name, false)
                    })
                    .on_drop_hover(move |s: &mut App, over, _| {
                        s.ext_crumb_hover(&hover_path, over)
                    });
            }
            if let Some(path) = folder {
                crumb = crumb.on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
                    if !s.set_crumb_at(path.clone(), rect) {
                        tx.live_only();
                    }
                });
            }
            bar = bar.child(crumb);
        }
        previous = Some(index);
        first = false;
    }
    #[cfg(target_arch = "wasm32")]
    {
        bar = bar.child(
            IconButton::new(&icons::DRIVE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label("Open Folder…")
                .help("Open a folder from this computer")
                .on_press(|_s: &mut App| crate::vfs::pick_folder())
                .build(k)
                .key("grant-folder"),
        );
    }
    bar = bar
        .child(el().key("path-spacer").grow(1.0))
        .child(
            text(s.phrase_for_count())
                .font(k.ty.caption())
                .color(k.c.text_faint),
        )
        .child(
            IconButton::new(&icons::REFRESH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label("Refresh")
                .help("Refresh")
                .shortcut(s.keybinds.accelerator(Action::Refresh))
                .on_press(|s: &mut App| s.refresh())
                .build(k)
                .key("refresh"),
        );
    col()
        .key("path-bar-wrap")
        .w_full()
        .child(bar)
        .child(el().key("path-rule").h(1.0).w_full().fill(k.c.border_muted))
}

fn shorten(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_owned();
    }
    let keep = max.saturating_sub(1);
    let head = keep / 2;
    let tail = keep - head;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}…{end}")
}
