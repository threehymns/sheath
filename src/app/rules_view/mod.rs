mod draft;
mod edit;
mod prop;
mod rules;

use crate::app::App;
use crate::rules::Kind;
use kdl::KdlDocument;

pub use draft::RuleEdit;
pub use prop::{RuleMenu, RuleProp};

pub const RULE_ROW_HEIGHT: f32 = 48.0;

// Points a rule press must travel before it counts as a drag rather than a click.
const DRAG_SLOP: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct RuleDrag {
    from: Option<(Kind, usize)>,
    to: usize,
    travel: f32,
    pitch: f32,
    scroll_from: f32,
}

impl RuleDrag {
    pub fn travelled(dy: f32) -> bool {
        dy.abs() >= DRAG_SLOP
    }

    /// Starts a press with the settings page scrolled to `scroll`, the base later page
    /// scrolling is measured from.
    pub fn press(&mut self, scroll: f32) {
        *self = Self {
            scroll_from: scroll,
            ..Self::default()
        };
    }

    /// The pointer's travel over the settings content: its travel in the window plus how far
    /// the page scrolled down since the press. A row dragged to the edge keeps its place under
    /// the pointer as Rune scrolls the page, and passes the rows that slide beneath it.
    pub fn travel(&self, dy: f32, scroll: f32) -> f32 {
        dy + (scroll - self.scroll_from)
    }

    pub fn dragging(&self) -> Option<(Kind, usize)> {
        self.from
    }

    pub fn moves(&self) -> bool {
        self.from.is_some_and(|(_, from)| from != self.to)
    }

    /// Starts the drag once the pointer itself, not page scrolling, has passed the slop,
    /// then places the preview and drop slot from its `travel` over the content.
    pub fn follow(
        &mut self,
        kind: Kind,
        index: usize,
        count: usize,
        dy: f32,
        travel: f32,
        pitch: f32,
    ) {
        if self.from.is_none() {
            if !Self::travelled(dy) {
                return;
            }
            self.from = Some((kind, index));
            self.pitch = pitch.max(1.0);
        }
        self.travel = travel;
        let to = index as f32 + (travel / self.pitch).round();
        self.to = to.clamp(0.0, count.saturating_sub(1) as f32) as usize;
    }

    pub fn end(&mut self, cancelled: bool) -> Option<(usize, usize)> {
        let (_, from) = self.from.take()?;
        self.travel = 0.0;
        (!cancelled && from != self.to).then_some((from, self.to))
    }

    pub fn shift(&self, kind: Kind, index: usize) -> f32 {
        let Some((from_kind, from)) = self.from else {
            return 0.0;
        };
        if from_kind != kind {
            return 0.0;
        }
        if index == from {
            self.travel
        } else if from < index && index <= self.to {
            -self.pitch
        } else if self.to <= index && index < from {
            self.pitch
        } else {
            0.0
        }
    }
}

impl App {
    pub(super) fn after_rule_change(&mut self) {
        self.reload_rules();
        self.visit = Default::default();
        self.reload();
    }
}

#[cfg(test)]
pub fn rule_key(rules: &[crate::rules::Rule], index: usize) -> Option<String> {
    let rule = rules.get(index)?;
    let summary = rule.summary();
    let occurrence = rules[..index]
        .iter()
        .filter(|other| other.summary() == summary)
        .count();
    Some(format!("rule-{summary}-{occurrence}"))
}

/// The virtual row key for a rule. The row's own text line still carries `rule_key` for
/// accessibility and tests; this key lets reveal jump to a row that is not mounted yet.
pub fn rule_row_key(index: usize) -> String {
    format!("rule-row-{index}")
}

/// The virtual row key for a new rule's form, distinct from the form's own key.
pub fn new_rule_row_key(index: usize) -> String {
    format!("rule-editor-new-{index}")
}

pub(super) fn rule_positions(doc: &KdlDocument) -> Vec<usize> {
    doc.nodes()
        .iter()
        .enumerate()
        .filter(|(_, node)| Kind::from_node(node.name().value()).is_some())
        .map(|(at, _)| at)
        .collect()
}

pub(super) fn rule_insertion(doc: &KdlDocument, kind: Kind) -> usize {
    let head = kind.node();
    let positions = rule_positions(doc);
    let after = positions
        .iter()
        .rev()
        .find(|&&at| doc.nodes()[at].name().value() == head)
        .copied()
        .or(positions.last().copied());
    match after {
        Some(at) => at + 1,
        None => doc.nodes().len(),
    }
}
