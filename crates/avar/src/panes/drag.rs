//! Dragging a pane by its header: the edge a drop aims at, the layout it would leave, and the
//! move it makes.
//!
//! The committed tree stays put while the pointer is down: the tab draws a preview of the drop
//! instead, and only a release writes the change. A cancel drops the preview, so the layout on
//! screen is the one the user had before they picked the header up.

use super::tree::{Node, place, remove, sibling, swap};
use super::{HEADER, Panes, Side};

/// Whether a point falls inside a rect, as a header drop asks of the panes it passes over.
fn inside(rect: [f32; 4], (x, y): (f32, f32)) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

/// How far into a pane's edge a header lands to split beside it rather than swap, as a share of
/// the pane's width or height.
const EDGE_BAND: f32 = 0.25;

/// The split a preview draws before the drop is committed. It never enters the tab's tree, so it
/// only has to be a name the layout can key and the shares can ignore.
const PREVIEW_SPLIT: u64 = u64::MAX;

/// An edge of a pane a dragged header can be dropped on: the pane it was carried from lands on
/// that side of the pane under the pointer, splitting it in two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    /// The split that puts the dragged pane on this side of the pane it was dropped on.
    fn split(self) -> (Side, bool) {
        match self {
            Edge::Left => (Side::Right, true),
            Edge::Right => (Side::Right, false),
            Edge::Top => (Side::Down, true),
            Edge::Bottom => (Side::Down, false),
        }
    }
}

/// Where a dragged header would land: on another pane's body, trading places with it, or on one
/// of its edges, taking half of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Swap(u64),
    Split { pane: u64, edge: Edge },
}

impl DropTarget {
    /// What a header let go at `at` means for the pane whose rect it is over: an edge band
    /// splits the pane, and the body swaps the two.
    fn at(rect: [f32; 4], pane: u64, at: (f32, f32)) -> DropTarget {
        let [x, y, w, h] = rect;
        let (w, h) = (w.max(1.0), h.max(1.0));
        let edges = [
            (Edge::Left, (at.0 - x) / w),
            (Edge::Right, (x + w - at.0) / w),
            (Edge::Top, (at.1 - y) / h),
            (Edge::Bottom, (y + h - at.1) / h),
        ];
        match edges.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
            Some((edge, depth)) if *depth <= EDGE_BAND => DropTarget::Split { pane, edge: *edge },
            _ => DropTarget::Swap(pane),
        }
    }
}

impl Panes {
    /// Picks a pane up when `at`, in the tab layout's own points, falls in its header. The press
    /// is kept in window points, which the moves travel from: the preview may carry the header
    /// away under the pointer, so its own point would chase itself. A zoomed tab draws one pane
    /// and leaves the others with no rect to aim at, and a press in a shell belongs to the shell.
    pub fn drag_begin(&mut self, at: (f32, f32)) {
        if self.zoomed {
            return;
        }
        let at = (self.origin.0 + at.0, self.origin.1 + at.1);
        let Some(id) = self
            .blocks
            .iter()
            .find(|block| {
                let [x, y, w, _] = block.rect;
                inside([x, y, w, HEADER], at)
            })
            .map(|block| block.id)
        else {
            return;
        };
        self.dragging = Some(id);
        self.press = Some(at);
        self.drop = None;
        self.preview = None;
    }

    /// The pointer travelled `travel` points from the press: the pane under it, and the edge it
    /// is over, are where a release would put the block, and the tab draws that layout now. Its
    /// own pane counts too, so an edge drop can turn the split it sits in.
    pub fn drag_over(&mut self, travel: (f32, f32)) {
        let Some(from) = self.dragging else {
            self.clear_drag();
            return;
        };
        let press = self.press.expect("a dragged pane keeps its press");
        let at = (press.0 + travel.0, press.1 + travel.1);
        self.drop = self
            .blocks
            .iter()
            .find(|block| inside(block.rect, at))
            .map(|block| DropTarget::at(block.rect, block.id, at))
            // A pane's own body has nothing to trade places with.
            .filter(|drop| *drop != DropTarget::Swap(from));
        self.preview = self.drop.and_then(|drop| self.preview_of(from, drop));
    }

    /// The header was let go. Over another pane's body the two swap places; over one of its
    /// edges the dragged block takes that side of the pane in a fresh even split. Over its own
    /// edge it takes that side of the split it was in, which turns a row into a column or back.
    /// Either way both shells keep running. Anywhere else, or on a cancelled drag, the preview
    /// goes and nothing moves.
    pub fn drag_end(&mut self, cancelled: bool) {
        let Some(from) = self.dragging.take() else {
            self.clear_drag();
            return;
        };
        let drop = self.drop.take();
        self.clear_drag();
        let Some(drop) = drop.filter(|_| !cancelled) else {
            return;
        };
        match drop {
            DropTarget::Swap(to) if to != from => swap(&mut self.root, from, to),
            drop => {
                if let Some((pane, edge)) = self.beside_target(from, drop) {
                    self.move_beside(from, pane, edge);
                }
            }
        }
    }

    /// The pane and edge a split drop lands beside: the pane under the pointer, or — when the
    /// header was let go over its own pane — the neighbour on the other side of the nearest
    /// split, which is the one the drop turns against. None for a body drop, or for a pane that
    /// fills the tab on its own.
    fn beside_target(&self, from: u64, drop: DropTarget) -> Option<(u64, Edge)> {
        match drop {
            DropTarget::Split { pane, edge } if pane != from => Some((pane, edge)),
            DropTarget::Split { edge, .. } => sibling(&self.root, from).map(|pane| (pane, edge)),
            DropTarget::Swap(_) => None,
        }
    }

    /// The layout this drop would leave: the committed tree with the block moved or swapped,
    /// which the tab draws in place of the real one until the release.
    fn preview_of(&self, from: u64, drop: DropTarget) -> Option<Node> {
        match drop {
            DropTarget::Swap(to) if to != from => {
                let mut root = self.root.clone();
                swap(&mut root, from, to);
                Some(root)
            }
            drop => {
                let (pane, edge) = self.beside_target(from, drop)?;
                beside(self.root.clone(), from, pane, edge, PREVIEW_SPLIT)
            }
        }
    }

    /// Lifts `from` out of the tree and puts it back beside `pane`, on the edge the header was
    /// dropped toward: the split is fresh and even, and every other pane keeps its share.
    fn move_beside(&mut self, from: u64, pane: u64, edge: Edge) {
        let split = self.next;
        self.next += 1;
        let root = std::mem::replace(&mut self.root, Node::Block(0));
        self.root = beside(root, from, pane, edge, split)
            .expect("a drop beside another pane leaves the tree divided");
    }
}

/// `root` with `from` lifted out and put beside `pane` on `edge`, in a split called `split`.
/// None when `from` was the whole tree, leaving nothing to divide.
fn beside(mut root: Node, from: u64, pane: u64, edge: Edge, split: u64) -> Option<Node> {
    root = remove(root, from)?;
    let (side, before) = edge.split();
    let (first, second) = if before {
        (Node::Block(from), Node::Block(pane))
    } else {
        (Node::Block(pane), Node::Block(from))
    };
    let divided = Node::Split {
        id: split,
        side,
        share: 0.5,
        length: 0.0,
        first: Box::new(first),
        second: Box::new(second),
    };
    place(&mut root, pane, divided);
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Panes, u64, u64) {
        let mut p = Panes::new(std::env::temp_dir());
        p.split(Side::Right);
        let left = 1;
        let right = p.focus_id();
        p.set_rect(left, [0.0, 0.0, 100.0, 100.0]);
        p.set_rect(right, [100.0, 0.0, 100.0, 100.0]);
        (p, left, right)
    }

    fn share(p: &Panes) -> f32 {
        match &p.root {
            Node::Split { share, .. } => *share,
            _ => panic!("expected a split"),
        }
    }

    fn split_id(p: &Panes) -> u64 {
        match &p.root {
            Node::Split { id, .. } => *id,
            _ => panic!("expected a split"),
        }
    }

    #[test]
    fn a_cancelled_divider_drag_puts_the_share_back() {
        let (mut p, _, _) = pair();
        let split = split_id(&p);
        p.set_length(split, 200.0);
        p.begin_resize(split);
        p.drag_resize(split, 40.0);
        assert!((share(&p) - 0.7).abs() < 1e-4);
        p.end_resize(true);
        assert!(
            (share(&p) - 0.5).abs() < 1e-4,
            "a cancel restores the share"
        );
    }

    #[test]
    fn closing_another_block_drops_a_stale_preview_and_resize() {
        let mut p = Panes::new(std::env::temp_dir());
        p.split(Side::Right);
        let right = p.focus_id();
        p.split(Side::Down);
        let bottom = p.focus_id();
        let left = 1;
        p.set_rect(left, [0.0, 0.0, 100.0, 100.0]);
        p.set_rect(right, [100.0, 0.0, 100.0, 100.0]);
        p.set_rect(bottom, [100.0, 100.0, 100.0, 100.0]);
        p.drag_begin((50.0, 10.0));
        p.drag_over((140.0, 40.0));
        assert!(p.preview.is_some(), "the drag is previewing a swap");
        let split = split_id(&p);
        p.set_length(split, 200.0);
        p.begin_resize(split);
        p.drag_resize(split, 30.0);
        assert!((share(&p) - 0.65).abs() < 1e-4);
        p.close(bottom);
        assert!(p.preview.is_none(), "the stale preview is dropped");
        assert!(p.dragging.is_none());
        assert!(p.drop.is_none());
        assert!(p.resizing.is_none(), "the resize is cancelled");
        assert!((share(&p) - 0.5).abs() < 1e-4, "the share is restored");
    }
}
