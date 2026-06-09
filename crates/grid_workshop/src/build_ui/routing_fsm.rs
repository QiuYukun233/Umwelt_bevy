//! The ROUTING state machine (§3 spine): an in-progress hand-drawn chain. It answers
//! the live segment (last anchor → cursor, L + blocked status) and, on finish, the
//! full cell path for `PathTree::from_path`. Bevy-free; the driver calls EdgeOps.

use crate::build_ui::orientation::{dominant_orient, l_path, next_orient, Orient};
use crate::build_ui::overlap::segment_blocked;
use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::routing::routes::Routes;

/// Hysteresis threshold (cells) for the live elbow flip (Q1①).
const HYSTERESIS_CELLS: i32 = 2;

pub struct LiveSegment {
    pub cells: Vec<CellCoord>,
    pub blocked: bool,
}

#[derive(Default)]
pub struct RoutingFsm {
    /// Full committed cell path; `laid[0]` = source, `laid.last()` = current anchor.
    /// Empty = Idle. This is what `chain()` returns and what `segment_blocked` reads
    /// for self-crossing (fix ②).
    laid: Vec<CellCoord>,
    /// Cells added by each `commit_anchor`, so `backspace` retracts a whole anchor
    /// segment (not one cell).
    seg_lens: Vec<usize>,
    /// Live elbow orientation, cached so hysteresis is stateful and `flip` has
    /// something to toggle even before the first commit.
    orient: Option<Orient>,
}

impl RoutingFsm {
    pub fn is_routing(&self) -> bool {
        !self.laid.is_empty()
    }
    pub fn chain(&self) -> &[CellCoord] {
        &self.laid
    }

    pub fn grab(&mut self, source: CellCoord) {
        self.laid = vec![source];
        self.seg_lens.clear();
        self.orient = None;
    }
    pub fn cancel(&mut self) {
        self.laid.clear();
        self.seg_lens.clear();
        self.orient = None;
    }
    pub fn flip(&mut self) {
        if let Some(o) = self.orient {
            self.orient = Some(o.flip());
        }
    }
    /// Retract the last committed anchor segment (back toward the source); no-op at source.
    pub fn backspace(&mut self) {
        if let Some(n) = self.seg_lens.pop() {
            let keep = self.laid.len().saturating_sub(n);
            self.laid.truncate(keep);
            self.orient = None;
        }
    }

    fn anchor(&self) -> CellCoord {
        *self.laid.last().expect("routing => non-empty")
    }

    fn resolve_orient(&self, cursor: CellCoord) -> Orient {
        match self.orient {
            Some(o) => next_orient(o, self.anchor(), cursor, HYSTERESIS_CELLS),
            None => dominant_orient(self.anchor(), cursor),
        }
    }

    /// Live L from last anchor to cursor + blocked status (caller renders white/red).
    /// `&mut self`: caches the resolved orientation so hysteresis is stateful and a
    /// prior `flip` is honored.
    pub fn live_segment(&mut self, cursor: CellCoord, grid: &Grid, routes: &Routes) -> LiveSegment {
        let o = self.resolve_orient(cursor);
        self.orient = Some(o);
        let cells = l_path(self.anchor(), cursor, o);
        let blocked = segment_blocked(&cells, grid, routes, &self.laid); // fix ②: incl. self-crossing
        LiveSegment { cells, blocked }
    }

    /// Commit the live L up to `cell` as new laid cells (refusing if blocked).
    pub fn commit_anchor(&mut self, cell: CellCoord, grid: &Grid, routes: &Routes) -> bool {
        let o = self.resolve_orient(cell);
        let cells = l_path(self.anchor(), cell, o);
        if segment_blocked(&cells, grid, routes, &self.laid) {
            return false;
        }
        self.orient = Some(o);
        let added = cells.len() - 1; // cells[0] == current anchor, already in `laid`
        self.laid.extend(cells.into_iter().skip(1));
        self.seg_lens.push(added);
        true
    }

    /// Finish on `target`: full deduped path if the closing L is clear, then go Idle.
    pub fn finish(&mut self, target: CellCoord, grid: &Grid, routes: &Routes) -> Option<Vec<CellCoord>> {
        let o = self.resolve_orient(target);
        let closing = l_path(self.anchor(), target, o);
        if segment_blocked(&closing, grid, routes, &self.laid) {
            return None;
        }
        let mut full = self.laid.clone();
        full.extend(closing.into_iter().skip(1));
        self.laid.clear();
        self.seg_lens.clear();
        self.orient = None;
        Some(full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(x: i32, y: i32) -> CellCoord {
        CellCoord::new(0, x, y)
    }

    #[test]
    fn grab_starts_chain_at_source() {
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        assert_eq!(fsm.chain(), &[c(0, 0)]);
    }
    #[test]
    fn live_segment_is_l_from_last_anchor_to_cursor() {
        let (grid, routes) = (Grid::new(), Routes::new());
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        let seg = fsm.live_segment(c(2, 1), &grid, &routes);
        assert_eq!(seg.cells.first(), Some(&c(0, 0)));
        assert_eq!(seg.cells.last(), Some(&c(2, 1)));
        assert!(!seg.blocked);
    }
    #[test]
    fn commit_anchor_appends_and_continues() {
        let (grid, routes) = (Grid::new(), Routes::new());
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        fsm.commit_anchor(c(2, 0), &grid, &routes); // commits the L to (2,0)
        assert_eq!(fsm.chain().last(), Some(&c(2, 0)));
    }
    #[test]
    fn backspace_retracts_last_anchor_but_not_source() {
        let (grid, routes) = (Grid::new(), Routes::new());
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        fsm.commit_anchor(c(2, 0), &grid, &routes);
        fsm.backspace();
        assert_eq!(fsm.chain(), &[c(0, 0)]);
        fsm.backspace(); // at source: no-op, still routing
        assert_eq!(fsm.chain(), &[c(0, 0)]);
        assert!(fsm.is_routing());
    }
    #[test]
    fn flip_changes_live_orientation() {
        let (grid, routes) = (Grid::new(), Routes::new());
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        let before = fsm.live_segment(c(3, 2), &grid, &routes).cells.clone();
        fsm.flip();
        let after = fsm.live_segment(c(3, 2), &grid, &routes).cells;
        assert_ne!(before, after);
    }
    #[test]
    fn finish_returns_full_path_and_goes_idle() {
        let (grid, routes) = (Grid::new(), Routes::new());
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        fsm.commit_anchor(c(2, 0), &grid, &routes);
        let path = fsm.finish(c(2, 2), &grid, &routes).expect("clear finish");
        assert_eq!(path.first(), Some(&c(0, 0)));
        assert_eq!(path.last(), Some(&c(2, 2)));
        assert!(!fsm.is_routing());
    }
    #[test]
    fn finish_blocked_returns_none_and_stays_routing() {
        use crate::core::kind::{CellContents, NeuronKind};
        let mut grid = Grid::new();
        grid.place(c(1, 0), CellContents::Neuron(NeuronKind::InterExc)).unwrap(); // blocks interior
        let routes = Routes::new();
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        assert!(fsm.finish(c(2, 0), &grid, &routes).is_none());
        assert!(fsm.is_routing());
    }
    #[test]
    fn cancel_clears_to_idle() {
        let mut fsm = RoutingFsm::default();
        fsm.grab(c(0, 0));
        fsm.cancel();
        assert!(!fsm.is_routing());
    }
}
