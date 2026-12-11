//! How a tab's blocks are drawn: the shell of a pane each, the header that names it and splits,
//! zooms and closes it when the settings ask for one, and the gaps between panes that the
//! pointer drags to resize them.

use actions::Keybinds;
use rune::{Color, Cursor, Drag, El, Phase, Spring, Tx, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};
use rune_tty::{ProgressKind, screen_of, wire};

use super::{Block, GAP, HEADER, Node, Panes, Side};
use crate::Window;
use crate::action::Action;
use crate::icons;

/// The chrome every pane in a tab's tree draws with: whether headers show, the block zoomed
/// into the tab, and the window's chords for the buttons a header carries.
pub struct Chrome<'a> {
    pub headers: bool,
    pub zoom: Option<u64>,
    pub binds: &'a Keybinds<Action>,
}

/// A tab's layout: panes divided by the gaps between them, each split nested in the last. With
/// `zoom` set, every split on that block's path gives it the whole share and the other side is
/// drawn empty, so a zoom is a resize of one pane rather than a swap of the whole tab.
///
/// A tab swap fades and slides the tab as one group, and the wrapper in [`crate::frame`] is the
/// tab's only animated node: an element that mounts on the default fade of its own opens a
/// compositing layer of its own, so every pane of a split would be another layer the window
/// composites afresh on each of the animation's frames. Everything below the wrapper mounts at
/// once and inherits its fade instead.
pub fn tree(p: &Panes, tab: u64, node: &Node, scale: f32, k: &'static Kit, chrome: &Chrome) -> El {
    match node {
        Node::Block(id) => match p.block(*id) {
            Some(block) => pane(p, tab, block, scale, k, chrome),
            None => rune::el(),
        },
        Node::Split {
            id,
            side,
            share,
            first,
            second,
            ..
        } => {
            let split = *id;
            let side = *side;
            let column = side == Side::Right;
            let first_holds = chrome.zoom.is_some_and(|focus| holds(first, focus));
            let second_holds = chrome.zoom.is_some_and(|focus| holds(second, focus));
            let zoomed = first_holds || second_holds;
            // Zoomed, the focused pane takes the whole split and the other side is empty, so
            // the pane widens (or narrows) on the layout spring instead of flying there with
            // its text scaled. Otherwise the split keeps the shares it was left with.
            let (first_share, second_share) = match chrome.zoom {
                Some(_) if first_holds => (1.0, 0.0),
                Some(_) if second_holds => (0.0, 1.0),
                _ => (*share, 1.0 - *share),
            };
            let first = if zoomed && !first_holds {
                rune::el()
            } else {
                tree(p, tab, first, scale, k, chrome)
            };
            let second = if zoomed && !second_holds {
                rune::el()
            } else {
                tree(p, tab, second, scale, k, chrome)
            };
            let divider = divider(tab, split, side, k);
            // A share moved by a command (a resize step, a balance) glides on the kit's layout
            // spring instead of jumping; a divider drag lands at once through `tx.instant`, so
            // the gap still follows the pointer.
            let mut container = if column {
                row()
                    .key(format!("split-{split}"))
                    .w_full()
                    .h_full()
                    .min_h(0.0)
                    .motion(k.motion.disclosure)
            } else {
                col()
                    .key(format!("split-{split}"))
                    .w_full()
                    .h_full()
                    .min_w(0.0)
                    .motion(k.motion.disclosure)
            };
            container = container.transition(rune::Transition::none());
            container = container.on_layout_tx(move |s: &mut Window, rect, _: &mut Tx| {
                // The split's own extent along its axis: what a drag divides points by.
                if let Some(p) = s.tabs.panes_mut(tab) {
                    p.set_length(split, if column { rect[2] } else { rect[3] });
                }
            });
            let a = if column {
                col()
                    .key(format!("split-{split}-first"))
                    .grow(first_share)
                    .min_w(0.0)
                    .h_full()
                    .child(first)
            } else {
                col()
                    .key(format!("split-{split}-first"))
                    .grow(first_share)
                    .w_full()
                    .min_h(0.0)
                    .child(first)
            };
            let b = if column {
                col()
                    .key(format!("split-{split}-second"))
                    .grow(second_share)
                    .min_w(0.0)
                    .h_full()
                    .child(second)
            } else {
                col()
                    .key(format!("split-{split}-second"))
                    .grow(second_share)
                    .w_full()
                    .min_h(0.0)
                    .child(second)
            };
            let a = a.transition(rune::Transition::none());
            let b = b.transition(rune::Transition::none());
            // A zoomed split has no divider: its whole extent goes to the pane on the path.
            container = container.child(a);
            if !zoomed {
                container = container.child(divider);
            }
            container.child(b)
        }
    }
}

/// The gap between two blocks: drag it to resize, double-click it to put the split back to half.
fn divider(tab: u64, split: u64, side: Side, k: &'static Kit) -> El {
    let column = side == Side::Right;
    let mut grip = el()
        .key(format!("divider-{split}"))
        .role("separator")
        .label("Resize panes")
        .fill(Color::TRANSPARENT)
        .hover(k.c.hover)
        .cursor(if column {
            Cursor::ResizeColumn
        } else {
            Cursor::ResizeRow
        })
        .transition(rune::Transition::none());
    grip = if column {
        grip.w(GAP).h_full()
    } else {
        grip.h(GAP).w_full()
    };
    grip.on_drag(move |s: &mut Window, d: &mut Drag, tx: &mut Tx| {
        let Some(p) = s.tabs.panes_mut(tab) else {
            return;
        };
        match d.phase {
            Phase::Down => {
                tx.instant();
                p.begin_resize(split);
            }
            Phase::Move => {
                tx.instant();
                p.drag_resize(split, if column { d.dx } else { d.dy });
            }
            Phase::Up => p.end_resize(),
        }
    })
    .on_double_press(move |s: &mut Window| {
        if let Some(p) = s.tabs.panes_mut(tab) {
            p.reset_split(split);
        }
    })
}

/// A tab's only block, with no chrome around it: the window opens as a terminal, so a fresh one
/// shows a prompt and nothing else. The chrome arrives with the second pane or the second tab.
pub fn bare(tab: u64, block: &Block, scale: f32, k: &'static Kit) -> El {
    let id = block.id;
    col()
        .key(format!("block-{id}"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .clip_rounded(0.0)
        .transition(rune::Transition::none())
        .on_layout_tx(move |s: &mut Window, rect, _: &mut Tx| {
            if let Some(p) = s.tabs.panes_mut(tab) {
                p.set_rect(id, rect);
            }
        })
        .child(grid(block, tab, scale, k))
}

/// One block: its shell, and the header naming it when the settings ask for headers. The pane
/// sits on the window's own background, with no card of its own, so a split reads as the
/// terminal the window opened as.
pub fn pane(
    p: &Panes,
    tab: u64,
    block: &Block,
    scale: f32,
    k: &'static Kit,
    chrome: &Chrome,
) -> El {
    let id = block.id;
    let mut body = col()
        .key(format!("block-{id}"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .motion(k.motion.disclosure)
        .clip_rounded(0.0)
        .transition(rune::Transition::none())
        .on_layout_tx(move |s: &mut Window, rect, _: &mut Tx| {
            if let Some(p) = s.tabs.panes_mut(tab) {
                p.set_rect(id, rect);
            }
        });
    if chrome.headers {
        let name = p.name(id);
        let header = header(
            tab,
            block,
            &name,
            p.focuses(id),
            p.is_zoomed(),
            k,
            chrome.binds,
        );
        body = body.child(header);
    }
    body.child(grid(block, tab, scale, k))
}

/// A block's header, which also drags: pressing it picks the pane up, letting go over another
/// pane's body swaps the two, and letting go on one of its edges splits beside it. The drag
/// previews the layout itself, so nothing here marks where a drop would land.
fn header(
    tab: u64,
    block: &Block,
    name: &str,
    focused: bool,
    zoomed: bool,
    k: &'static Kit,
    binds: &Keybinds<Action>,
) -> El {
    let id = block.id;
    let button = |glyph: &'static rune::Icon, label: &'static str, action: Action| {
        IconButton::new(glyph)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Mini)
            .label(label)
            .help(label)
            .shortcut(binds.accelerator(action))
    };
    let split_right = button(&icons::SPLIT_RIGHT, "Split right", Action::SplitRight)
        .on_press(move |s: &mut Window| s.tabs.split_at(tab, id, Side::Right))
        .build(k)
        .key(format!("block-{id}-split-right"));
    let split_down = button(&icons::SPLIT_DOWN, "Split down", Action::SplitDown)
        .on_press(move |s: &mut Window| s.tabs.split_at(tab, id, Side::Down))
        .build(k)
        .key(format!("block-{id}-split-down"));
    // The block filling the tab offers to come back to its share of it, the way Rex's zoom
    // button turns into one.
    let zoom = if zoomed {
        button(&icons::RESTORE, "Restore pane", Action::ZoomPane)
            .on_press(move |s: &mut Window| s.tabs.toggle_zoom())
    } else {
        button(&icons::ZOOM, "Zoom pane", Action::ZoomPane)
            .on_press(move |s: &mut Window| s.tabs.zoom_at(tab, id))
    };
    let zoom = zoom.build(k).key(format!("block-{id}-zoom"));
    let close = button(&rune_kit::glyphs::CLOSE, "Close pane", Action::ClosePane)
        .on_press(move |s: &mut Window| s.tabs.close_block(tab, id))
        .build(k)
        .key(format!("block-{id}-close"));
    let mut bar = row()
        .key(format!("block-{id}-header"))
        .w_full()
        .h(HEADER)
        .px(8.0)
        .gap(2.0)
        .center_y();
    bar = bar.child(
        text(name.to_owned())
            .key(format!("block-{id}-name"))
            .font(k.ty.small)
            .color(if focused {
                k.c.text_base
            } else {
                k.c.text_muted
            })
            .grow(1.0)
            .truncate(),
    );
    // OSC 9;4 progress, as a word in the header, as Sheath's pane header shows it: a program
    // reporting none takes no room.
    if let Some(report) = block.term.progress() {
        let color = match report.kind {
            ProgressKind::Pause => k.c.text_muted,
            ProgressKind::Error => k.c.danger.fg,
            ProgressKind::Set | ProgressKind::Indeterminate => k.c.text_accent,
        };
        bar = bar.child(
            text(progress_label(report))
                .key(format!("block-{id}-progress"))
                .font(k.ty.small)
                .color(color)
                .truncate(),
        );
    }
    bar.child(split_right)
        .child(split_down)
        .child(zoom)
        .child(close)
}

/// What a header says for an OSC 9;4 report: its percent when it has one, else the state.
pub(super) fn progress_label(report: rune_tty::Progress) -> String {
    match report.kind {
        ProgressKind::Set => report
            .percent
            .map_or_else(|| "Working…".to_owned(), |percent| format!("{percent}%")),
        ProgressKind::Indeterminate => "Working…".to_owned(),
        ProgressKind::Pause => "Paused".to_owned(),
        ProgressKind::Error => "Failed".to_owned(),
    }
}

/// One block's grid, with its wheel, pointer, drag and layout wired to that block's shell.
fn grid(block: &Block, tab: u64, scale: f32, k: &'static Kit) -> El {
    let id = block.id;
    let screen = wire(screen_of(&block.term, scale, k), move |s: &mut Window| {
        s.tabs.block_mut(tab, id)
    })
    // A press anywhere in the grid gives that block the keyboard, and its tab the window.
    .on_press(move |s: &mut Window| s.tabs.focus_block(tab, id));
    el().key(format!("grid-{id}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .clip_rounded(0.0)
        .transition(rune::Transition::none())
        // The pane's box glides; the grid inside it takes its final size at once, so a glide
        // reflows the shell once and the pane's rect reveals the new width, rather than the
        // columns chasing the animation at every frame.
        .motion(Spring::NONE)
        // A drop on a pane types into its shell, as in Sheath's pane: text pastes itself, and
        // files paste as their quoted paths, with the pane taking the keyboard first — the
        // drop is aimed at this shell, not whichever one had it.
        .accepts_drag(|_: &Window, _| true)
        .on_drop_text(move |s: &mut Window, text, _| {
            s.tabs.focus_block(tab, id);
            if let Some(term) = s.tabs.block_mut(tab, id) {
                term.paste(text);
            }
        })
        .on_drop_files(move |s: &mut Window, files, _| {
            let text = quoted_paths(files);
            s.tabs.focus_block(tab, id);
            if let Some(term) = s.tabs.block_mut(tab, id) {
                term.paste(&text);
            }
        })
        .child(screen)
}

/// `files` as one typed line: each path quoted for a POSIX shell, joined by spaces with a
/// trailing one, as a drop on a terminal has always typed them — the command they belong to
/// is the user's to finish.
pub(super) fn quoted_paths(files: &[std::path::PathBuf]) -> String {
    let mut text = files
        .iter()
        .map(|path| shell_quote(&path.display().to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    if !text.is_empty() {
        text.push(' ');
    }
    text
}

/// A path quoted for a POSIX shell: plain paths stay plain, anything else is single-quoted
/// with embedded quotes escaped the POSIX way. The pane does not expose its shell's quoting
/// family, so this is POSIX quoting for every shell — a fish pane reading a path with a
/// backslash before a quote gets the POSIX form fish unbalances, the known cost of guessing
/// at nothing.
pub(super) fn shell_quote(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        });
    if plain {
        return path.to_owned();
    }
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('\'');
    for ch in path.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Whether `node` is, or holds, block `id`.
fn holds(node: &Node, id: u64) -> bool {
    match node {
        Node::Block(block) => *block == id,
        Node::Split { first, second, .. } => holds(first, id) || holds(second, id),
    }
}
