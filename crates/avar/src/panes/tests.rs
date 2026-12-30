use super::*;

/// A tab in the temporary folder with a block and no shell started: opening a terminal only
/// queues the shell for the first poll, and a test never polls.
fn tab() -> Panes {
    Panes::new(std::env::temp_dir())
}

/// Every split's share, outermost first.
fn shares(node: &Node) -> Vec<f32> {
    match node {
        Node::Block(_) => Vec::new(),
        Node::Split {
            share,
            first,
            second,
            ..
        } => {
            let mut out = vec![*share];
            out.extend(shares(first));
            out.extend(shares(second));
            out
        }
    }
}

/// The direction each split divides along, outermost first.
fn sides(node: &Node) -> Vec<Side> {
    match node {
        Node::Block(_) => Vec::new(),
        Node::Split {
            side,
            first,
            second,
            ..
        } => {
            let mut out = vec![*side];
            out.extend(sides(first));
            out.extend(sides(second));
            out
        }
    }
}

/// The blocks in the tree, left-to-right and top-to-bottom.
fn order(node: &Node) -> Vec<u64> {
    match node {
        Node::Block(id) => vec![*id],
        Node::Split { first, second, .. } => {
            let mut out = order(first);
            out.extend(order(second));
            out
        }
    }
}

/// A tab split left and right, with both panes laid out so a drag has rects to aim at.
fn pair() -> (Panes, u64, u64) {
    let mut p = tab();
    p.split(Side::Right);
    let left = 1;
    let right = p.focus_id();
    p.set_rect(left, [0.0, 0.0, 100.0, 100.0]);
    p.set_rect(right, [100.0, 0.0, 100.0, 100.0]);
    (p, left, right)
}

#[test]
fn a_split_puts_the_new_block_beside_the_one_it_divided() {
    let mut p = tab();
    let first = p.focus_id();
    p.split(Side::Right);
    assert_eq!(p.blocks(), 2);
    assert_eq!(shares(&p.root), vec![0.5], "a new split is even");
    assert_ne!(p.focus_id(), first, "the new block takes the keyboard");
    assert!(
        p.block(first).is_some(),
        "the divided block keeps its shell"
    );
}

#[test]
fn resize_grows_the_focused_block_toward_the_direction() {
    let mut p = tab();
    p.split(Side::Right);
    let first = 1;
    // The block on the right takes from the one on its left.
    p.resize(Dir::Left, 10.0);
    assert!(
        (shares(&p.root)[0] - 0.4).abs() < 1e-4,
        "{:?}",
        shares(&p.root)
    );
    // It reaches the tab's right edge, so there is no boundary to push that way.
    p.resize(Dir::Right, 10.0);
    assert!(
        (shares(&p.root)[0] - 0.4).abs() < 1e-4,
        "{:?}",
        shares(&p.root)
    );
    p.focus(first);
    p.resize(Dir::Right, 15.0);
    assert!(
        (shares(&p.root)[0] - 0.55).abs() < 1e-4,
        "{:?}",
        shares(&p.root)
    );
}

#[test]
fn dropping_a_header_on_a_pane_body_swaps_the_two() {
    let (mut p, left, right) = pair();

    p.drag_begin((10.0, 10.0));
    p.drag_over((140.0, 40.0));
    assert_eq!(
        p.drop,
        Some(DropTarget::Swap(right)),
        "the pane under the header"
    );
    assert_eq!(
        order(p.preview.as_ref().expect("the swap is previewed")),
        vec![right, left],
        "the tab shows the shells already traded"
    );
    assert_eq!(
        order(&p.root),
        vec![left, right],
        "the tab waits for the drop"
    );
    p.drag_end(false);

    assert_eq!(
        order(&p.root),
        vec![right, left],
        "the shells traded places"
    );
    assert_eq!(p.focus_id(), right, "the keyboard stays where it was");
}

#[test]
fn dropping_a_header_on_a_pane_edge_splits_beside_it() {
    let (mut p, left, right) = pair();

    // Near the target's top edge: the drag lands above it rather than swapping.
    p.drag_begin((10.0, 10.0));
    p.drag_over((140.0, -5.0));
    assert_eq!(
        p.drop,
        Some(DropTarget::Split {
            pane: right,
            edge: Edge::Top
        })
    );
    assert_eq!(
        sides(p.preview.as_ref().expect("the split is previewed")),
        vec![Side::Down],
        "the preview is already a column"
    );
    assert_eq!(
        sides(&p.root),
        vec![Side::Right],
        "the tab waits for the drop"
    );
    p.drag_end(false);

    assert_eq!(order(&p.root), vec![left, right]);
    assert_eq!(sides(&p.root), vec![Side::Down], "the pane sits above");
    assert_eq!(p.blocks(), 2, "the moved block is not duplicated");

    // The block in the second half of a split comes out too: dropping it on the other pane's
    // left edge opens a fresh row.
    p.drag_begin((110.0, 10.0));
    p.drag_over((-105.0, 40.0));
    p.drag_end(false);

    assert_eq!(order(&p.root), vec![right, left]);
    assert_eq!(sides(&p.root), vec![Side::Right], "the pane sits left");
    assert_eq!(p.blocks(), 2);
}

#[test]
fn dropping_a_header_on_its_own_edge_turns_the_split() {
    let (mut p, left, right) = pair();

    // The left pane's own bottom band: it takes the bottom of the row it sits in, and the pane
    // beside it keeps the top, so the row becomes a column.
    p.drag_begin((50.0, 10.0));
    p.drag_over((0.0, 80.0));
    assert_eq!(
        p.drop,
        Some(DropTarget::Split {
            pane: left,
            edge: Edge::Bottom
        })
    );
    let preview = p.preview.as_ref().expect("the turn is previewed");
    assert_eq!(order(preview), vec![right, left]);
    assert_eq!(sides(preview), vec![Side::Down], "the preview is a column");
    assert_eq!(
        sides(&p.root),
        vec![Side::Right],
        "the tab waits for the drop"
    );
    p.drag_end(false);

    assert_eq!(order(&p.root), vec![right, left]);
    assert_eq!(sides(&p.root), vec![Side::Down], "the row became a column");
    assert_eq!(p.blocks(), 2, "the pane is not duplicated");
}

#[test]
fn a_self_drop_takes_the_side_of_its_nearest_sibling() {
    let mut p = tab();
    p.split(Side::Right);
    let right = p.focus_id();
    p.split(Side::Down);
    let bottom = p.focus_id();
    let left = 1;
    p.set_rect(left, [0.0, 0.0, 100.0, 100.0]);
    p.set_rect(right, [100.0, 0.0, 100.0, 100.0]);
    p.set_rect(bottom, [100.0, 100.0, 100.0, 100.0]);

    // The left pane drops on its own bottom: it takes the bottom of its own column, under the
    // pane it shared that column with, and the pane in the other column keeps its place.
    p.drag_begin((50.0, 10.0));
    p.drag_over((0.0, 80.0));
    p.drag_end(false);

    assert_eq!(order(&p.root), vec![right, left, bottom]);
    assert_eq!(sides(&p.root), vec![Side::Down, Side::Down]);
}

#[test]
fn a_header_dropped_on_its_own_body_or_in_a_single_pane_tab_stays_put() {
    let (mut p, left, right) = pair();

    p.drag_begin((50.0, 10.0));
    p.drag_over((0.0, 40.0));
    assert_eq!(p.drop, None, "there is nothing to trade with");
    assert!(p.preview.is_none());
    p.drag_end(false);
    assert_eq!(order(&p.root), vec![left, right]);

    let mut p = tab();
    let only = p.focus_id();
    p.set_rect(only, [0.0, 0.0, 100.0, 100.0]);
    p.drag_begin((50.0, 10.0));
    p.drag_over((0.0, 80.0));
    assert_eq!(
        p.drop,
        Some(DropTarget::Split {
            pane: only,
            edge: Edge::Bottom
        })
    );
    assert!(p.preview.is_none(), "a whole tree cannot divide itself");
    p.drag_end(false);
    assert_eq!(order(&p.root), vec![only]);
}

#[test]
fn a_drag_previews_the_layout_and_a_cancel_puts_it_back() {
    let (mut p, left, right) = pair();

    p.drag_begin((10.0, 10.0));
    assert!(p.preview.is_none(), "a press alone rearranges nothing");

    p.drag_over((140.0, 40.0));
    assert_eq!(
        order(p.preview.as_ref().expect("the swap is previewed")),
        vec![right, left]
    );
    // The panes move under the pointer, so the drag keeps aiming at the layout it started in
    // instead of chasing the preview.
    p.set_rect(left, [900.0, 900.0, 1.0, 1.0]);
    assert_eq!(p.block(left).unwrap().rect, [0.0, 0.0, 100.0, 100.0]);

    p.drag_end(true);
    assert!(p.preview.is_none(), "a cancel drops the preview");
    assert_eq!(order(&p.root), vec![left, right], "the layout holds");
}

#[test]
fn a_header_dropped_off_any_pane_or_cancelled_moves_nothing() {
    let (mut p, left, right) = pair();

    p.drag_begin((10.0, 10.0));
    p.drag_over((490.0, 490.0));
    assert_eq!(p.drop, None);
    assert!(p.preview.is_none(), "no pane means no preview");
    p.drag_end(false);
    assert_eq!(order(&p.root), vec![left, right]);

    p.drag_begin((10.0, 10.0));
    p.drag_over((140.0, 40.0));
    p.drag_end(true);
    assert_eq!(order(&p.root), vec![left, right], "a cancelled drag holds");
}

#[test]
fn only_a_press_in_a_header_picks_a_pane_up() {
    let (mut p, left, right) = pair();

    // The grid below the header is the shell's: a drag there belongs to the terminal.
    p.drag_begin((50.0, 60.0));
    p.drag_over((140.0, 0.0));
    assert_eq!(p.drop, None);
    assert!(p.preview.is_none());
    p.drag_end(false);
    assert_eq!(order(&p.root), vec![left, right]);
}

#[test]
fn a_header_press_is_measured_from_the_tab_layout_origin() {
    let (mut p, left, right) = pair();
    p.set_origin(40.0, 50.0);
    p.set_rect(left, [40.0, 50.0, 100.0, 100.0]);
    p.set_rect(right, [140.0, 50.0, 100.0, 100.0]);

    p.drag_begin((10.0, 10.0));
    p.drag_over((130.0, 40.0));
    assert_eq!(
        p.drop,
        Some(DropTarget::Swap(right)),
        "the local press lands in the first pane's header"
    );
}

#[test]
fn a_header_drag_keeps_tracking_after_the_preview_moves_the_panes() {
    use rune::text::TextSystem;
    use rune::{Env, Runtime};

    let mut window = crate::Window::start();
    window.tabs = crate::tabs::Tabs::new(std::env::temp_dir());
    window.tabs.split(Side::Right);
    window.horizontal = false;
    window.headers = true;
    window.top_bar = false;
    window.palette = None;
    window.settings = None;

    let text = TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
    let mut rt = Runtime::with_text(
        window,
        crate::frame::view,
        (1000.0, 700.0),
        Env::new(true, 1.0),
        text,
    );
    rt.frame(0.0);
    rt.frame(0.0);

    let (x, y) = rt.find("block-1-name").expect("the first pane's header");
    let (rx, ry) = rt.find("block-2-name").expect("the second pane's header");

    rt.pointer_down(x, y);
    rt.frame(0.0);
    rt.pointer_move(rx, ry + 200.0);
    rt.frame(0.0);
    let preview = rt
        .state
        .tabs
        .panes_mut(1)
        .and_then(|p| p.preview.as_ref())
        .map(order)
        .expect("the swap is previewed");
    assert_eq!(preview, vec![2, 1], "the panes show their new order");

    // A second move after the header has been re-parented: a captured gesture that lost its
    // element path would never see this one, leaving the first preview on screen.
    rt.pointer_move(x, y + 300.0);
    rt.frame(0.0);
    let p = rt.state.tabs.panes_mut(1).expect("the tab");
    assert!(p.preview.is_none(), "the drag still follows the pointer");
    assert_eq!(p.drop, None, "it is back over its own pane");

    rt.pointer_move(rx, ry + 200.0);
    rt.frame(0.0);
    rt.pointer_up(rx, ry + 200.0);
    rt.frame(0.0);
    let p = rt.state.tabs.panes_mut(1).expect("the tab");
    assert!(p.preview.is_none());
    assert_eq!(order(&p.root), vec![2, 1], "the drop commits the preview");
}

#[test]
fn a_block_is_named_by_the_title_its_program_sets() {
    let mut p = tab();
    p.blocks[0].term.show_for_test(rune_tty::grid::Frame {
        title: "npm test".to_owned(),
        ..Default::default()
    });
    assert_eq!(p.name(1), "npm test", "the header follows OSC 0/2");

    // A program that sets no title, or clears the one it set, leaves the header on its folder.
    p.blocks[0]
        .term
        .show_for_test(rune_tty::grid::Frame::default());
    let folder = std::env::temp_dir();
    let folder = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.display().to_string());
    assert_eq!(p.name(1), folder);
}

#[test]
fn a_resize_stops_at_the_smallest_share() {
    let mut p = tab();
    p.split(Side::Right);
    for _ in 0..40 {
        p.resize(Dir::Left, 5.0);
    }
    assert!((shares(&p.root)[0] - MIN_SHARE).abs() < 1e-4);
}

#[test]
fn balance_evens_every_split_and_a_closed_block_leaves_its_sibling_the_space() {
    let mut p = tab();
    p.split(Side::Right);
    p.split(Side::Down);
    assert_eq!(p.blocks(), 3);
    p.resize(Dir::Up, 20.0);
    p.balance();
    assert!(shares(&p.root).iter().all(|s| (*s - 0.5).abs() < 1e-4));
    let closing = p.focus_id();
    p.close(closing);
    assert_eq!(p.blocks(), 2);
    assert!(p.block(closing).is_none());
    assert!(
        p.block(p.focus_id()).is_some(),
        "the keyboard lands on a live block"
    );
}

/// A chip's tab is the frame it draws. A cut lands the swap and every pane in it at once, while
/// a fade eases the tab in as one group: the panes below the tab's wrapper carry no fade of
/// their own, or each of them would open a compositing layer of its own on every frame of the
/// animation, which is what made a split tab drop frames where a single one did not.
#[test]
fn a_cut_swaps_the_whole_tab_in_one_frame() {
    use crate::motion::TabTransition;
    use rune::text::TextSystem;
    use rune::{Env, Runtime};

    // The tab's own wrapper, a split's box, and a pane in it: all three fade as one group.
    let read = |rt: &Runtime<crate::Window>| {
        let opacity = |key| rt.presented(key).map(|p| p.1);
        (
            opacity("panes-2"),
            opacity("split-3"),
            opacity("block-2"),
            opacity("panes-1"),
        )
    };

    for (transition, full) in [(TabTransition::Cut, true), (TabTransition::Fade, false)] {
        let dir = std::env::temp_dir();
        let mut window = crate::Window::start();
        window.tabs = crate::tabs::Tabs::new(dir.clone());
        window.horizontal = true;
        window.headers = true;
        window.top_bar = false;
        window.palette = None;
        window.settings = None;
        window.tab_transition = transition;
        window.tabs.open(dir);
        // A tab of three panes, so its split and its second block have keys the first tab's
        // one block does not share.
        window.tabs.split(Side::Right);
        window.tabs.split(Side::Down);

        let text = TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
        let mut rt = Runtime::with_text(
            window,
            crate::frame::view,
            (1180.0, 760.0),
            Env::new(true, 1.0),
            text,
        );
        rt.state.tabs.select(1);
        for _ in 0..4 {
            rt.frame(0.0);
        }
        let (x, y) = rt.find("tab-2").expect("the second tab's chip");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);

        let (wrapper, split, block, old) = read(&rt);
        let (wrapper, split, block) = (
            wrapper.expect("the new tab"),
            split.expect("its split"),
            block.expect("a pane in it"),
        );
        for (key, opacity) in [("split", split), ("block", block)] {
            assert!(
                (opacity - wrapper).abs() < 1e-3,
                "{transition:?}: the {key} is at {opacity}, its tab at {wrapper}: the tab fades \
                 as one group, not pane by pane"
            );
        }
        if full {
            assert!(
                (wrapper - 1.0).abs() < 1e-3,
                "a cut draws the tab whole: {wrapper}"
            );
            assert!(
                old.is_none(),
                "the tab left behind is gone in the same frame"
            );
        } else {
            assert!(wrapper < 1.0, "a fade eases the tab in: {wrapper}");
        }
    }
}

/// While a pane has the keyboard, its bound copy/paste/select-all chords are handled locally
/// instead of being typed into the shell. No shell is polled in a test, so the pane has no
/// engine and a key typed into it is declined: `on_key` answering `true` for a chord is the
/// local handling, and `false` for the shell's own keys is the fallthrough.
#[test]
fn pane_chords_are_handled_locally_while_a_pane_has_the_keyboard() {
    use actions::Keybinds;
    use rune::{Key, KeyEvent, Mods, Tx};

    use crate::action::Action;

    let mut window = crate::Window::start();
    window.tabs = crate::tabs::Tabs::new(std::env::temp_dir());
    window.keybinds = Keybinds::defaults();
    window.palette = None;
    window.settings = None;
    window.tabs.focused_mut().expect("the pane").set_focus(true);

    let mut tx = Tx::default();
    for (action, key) in [
        (Action::Copy, Key::Command('c')),
        (Action::Paste, Key::Command('v')),
        (Action::SelectAll, Key::Command('a')),
    ] {
        let event = KeyEvent {
            key,
            mods: window
                .keybinds
                .chord(action)
                .expect("the action is bound")
                .modifiers(),
        };
        assert!(
            crate::on_key(&mut window, &event, &mut tx),
            "{action:?}'s chord is handled locally, not typed into the shell"
        );
    }

    // The shell keeps its interrupt and its plain letters.
    let interrupt = KeyEvent {
        key: Key::Command('c'),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    };
    assert!(
        !crate::on_key(&mut window, &interrupt, &mut tx),
        "a bare Ctrl-C is the shell's"
    );
    let plain = KeyEvent {
        key: Key::Text("x".to_owned()),
        mods: Mods::default(),
    };
    assert!(
        !crate::on_key(&mut window, &plain, &mut tx),
        "a plain letter is typed"
    );
}

/// A stale close — a click on a block that already closed — must not take the last shell in the
/// tab with it.
#[test]
fn closing_a_stale_block_id_keeps_the_last_block() {
    let mut p = tab();
    let only = p.focus_id();
    p.close(only + 99);
    assert_eq!(p.blocks(), 1, "the stale id closed nothing");
    assert!(!p.is_empty(), "the tab still has its shell");
}

/// The keyboard goes to the block after the closed one in the layout, which follows the tree
/// rather than the order the blocks were opened in.
#[test]
fn closing_a_block_focuses_its_layout_neighbour_after_a_swap() {
    let mut p = tab();
    p.split(Side::Right);
    let first = 1;
    let right = p.focus_id();
    p.split(Side::Down);
    let bottom = p.focus_id();
    p.set_rect(first, [0.0, 0.0, 100.0, 100.0]);
    p.set_rect(right, [100.0, 0.0, 100.0, 100.0]);
    p.set_rect(bottom, [100.0, 100.0, 100.0, 100.0]);
    // Swap the first and last blocks by their headers, so the layout order [first, right,
    // bottom] becomes [bottom, right, first] while the blocks stay in creation order.
    p.drag_begin((10.0, 10.0));
    p.drag_over((140.0, 140.0));
    p.drag_end(false);
    assert_eq!(
        order(&p.root),
        vec![bottom, right, first],
        "the swap reordered the layout"
    );
    p.close(right);
    assert_eq!(
        p.focus_id(),
        first,
        "the block after the closed one in the layout takes the keyboard"
    );
}

/// A files drop types each path quoted for a POSIX shell, joined by spaces with a trailing
/// one: plain paths stay plain, a space or a quote single-quotes the way POSIX escapes it.
#[test]
fn dropped_files_quote_the_posix_way() {
    use super::view::{quoted_paths, shell_quote};
    use std::path::PathBuf;

    assert_eq!(shell_quote("/tmp/plain-dir_1"), "/tmp/plain-dir_1");
    assert_eq!(shell_quote("/tmp/a b"), "'/tmp/a b'");
    assert_eq!(shell_quote("/tmp/a'b"), "'/tmp/a'\\''b'");
    assert_eq!(
        quoted_paths(&[PathBuf::from("/tmp/a b"), PathBuf::from("/tmp/plain")]),
        "'/tmp/a b' /tmp/plain "
    );
    assert_eq!(quoted_paths(&[]), "", "no files, no typed line");
}

/// The header's progress word: a percent when the program reports one, else its state.
#[test]
fn progress_labels_read_as_the_header_says_them() {
    use rune_tty::{Progress, ProgressKind};

    use super::view::progress_label;

    let report = |kind, percent| Progress { kind, percent };
    assert_eq!(progress_label(report(ProgressKind::Set, Some(42))), "42%");
    assert_eq!(progress_label(report(ProgressKind::Set, None)), "Working…");
    assert_eq!(
        progress_label(report(ProgressKind::Indeterminate, None)),
        "Working…"
    );
    assert_eq!(progress_label(report(ProgressKind::Pause, None)), "Paused");
    assert_eq!(progress_label(report(ProgressKind::Error, None)), "Failed");
}

/// A text or files drop on a grid lands in that pane: the drop gives the pane the keyboard
/// (and pastes into its shell, which a test pane has none of, so focus is the observable).
#[test]
fn a_drop_on_a_grid_gives_that_pane_the_keyboard() {
    use rune::text::TextSystem;
    use rune::{Env, Runtime};

    let mut window = crate::Window::start();
    window.tabs = crate::tabs::Tabs::new(std::env::temp_dir());
    window.tabs.split(Side::Right);
    window.horizontal = false;
    window.headers = true;
    window.top_bar = false;
    window.palette = None;
    window.settings = None;

    let text = TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
    let mut rt = Runtime::with_text(
        window,
        crate::frame::view,
        (1000.0, 700.0),
        Env::new(true, 1.0),
        text,
    );
    rt.frame(0.0);
    rt.frame(0.0);
    let second = rt.state.tabs.panes_mut(1).expect("the tab").focus_id();
    assert_ne!(second, 1, "the split gave the new pane the keyboard");

    let (x, y) = rt.find("grid-1").expect("the first pane's grid");
    rt.drop_text("hello", Some((x, y)));
    rt.frame(0.0);
    assert_eq!(
        rt.state.tabs.panes_mut(1).expect("the tab").focus_id(),
        1,
        "a text drop on the first pane focused it"
    );

    rt.state.tabs.focus_block(1, second);
    let (x, y) = rt
        .find(&format!("grid-{second}"))
        .expect("the second pane's grid");
    rt.drop_files(vec![std::path::PathBuf::from("/tmp/a b")], Some((x, y)));
    rt.frame(0.0);
    assert_eq!(
        rt.state.tabs.panes_mut(1).expect("the tab").focus_id(),
        second,
        "a files drop on the second pane focused it"
    );
}
