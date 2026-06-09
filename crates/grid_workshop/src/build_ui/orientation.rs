//! L-elbow path geometry + dominant-axis + hysteresis for hand-drawn wiring (Q1①).

use crate::core::coord::CellCoord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orient {
    XFirst,
    YFirst,
}

impl Orient {
    pub fn flip(self) -> Self {
        match self {
            Orient::XFirst => Orient::YFirst,
            Orient::YFirst => Orient::XFirst,
        }
    }
}

/// Same-layer L path from `from` to `to` (inclusive), one corner, given orientation.
pub fn l_path(from: CellCoord, to: CellCoord, orient: Orient) -> Vec<CellCoord> {
    let layer = from.layer;
    let sx = (to.x - from.x).signum();
    let sy = (to.y - from.y).signum();
    let mut out = vec![from];
    let (mut x, mut y) = (from.x, from.y);
    match orient {
        Orient::XFirst => {
            while x != to.x {
                x += sx;
                out.push(CellCoord::new(layer, x, y));
            }
            while y != to.y {
                y += sy;
                out.push(CellCoord::new(layer, x, y));
            }
        }
        Orient::YFirst => {
            while y != to.y {
                y += sy;
                out.push(CellCoord::new(layer, x, y));
            }
            while x != to.x {
                x += sx;
                out.push(CellCoord::new(layer, x, y));
            }
        }
    }
    out
}

/// Initial orientation: walk the larger-displacement axis first.
pub fn dominant_orient(from: CellCoord, to: CellCoord) -> Orient {
    if (to.x - from.x).abs() >= (to.y - from.y).abs() {
        Orient::XFirst
    } else {
        Orient::YFirst
    }
}

/// Keep `current` unless the off-axis displacement beats it by ≥ `hyst` cells (Q1①, hyst=2).
pub fn next_orient(current: Orient, from: CellCoord, to: CellCoord, hyst: i32) -> Orient {
    let (dx, dy) = ((to.x - from.x).abs(), (to.y - from.y).abs());
    match current {
        Orient::XFirst if dy - dx >= hyst => Orient::YFirst,
        Orient::YFirst if dx - dy >= hyst => Orient::XFirst,
        _ => current,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;
    fn c(x: i32, y: i32) -> CellCoord {
        CellCoord::new(0, x, y)
    }

    #[test]
    fn l_path_x_first_walks_x_then_y() {
        let p = l_path(c(0, 0), c(3, 2), Orient::XFirst);
        assert_eq!(p, vec![c(0, 0), c(1, 0), c(2, 0), c(3, 0), c(3, 1), c(3, 2)]);
    }
    #[test]
    fn l_path_y_first_walks_y_then_x() {
        let p = l_path(c(0, 0), c(3, 2), Orient::YFirst);
        assert_eq!(p, vec![c(0, 0), c(0, 1), c(0, 2), c(1, 2), c(2, 2), c(3, 2)]);
    }
    #[test]
    fn dominant_axis_picks_larger_displacement() {
        assert_eq!(dominant_orient(c(0, 0), c(5, 1)), Orient::XFirst); // |dx|>|dy|
        assert_eq!(dominant_orient(c(0, 0), c(1, 5)), Orient::YFirst); // |dy|>|dx|
    }
    #[test]
    fn hysteresis_holds_orientation_until_2_cell_flip() {
        // current XFirst; small opposite bias (dy-dx=1 < 2) keeps it
        assert_eq!(next_orient(Orient::XFirst, c(0, 0), c(3, 4), 2), Orient::XFirst);
        // crossing the 2-cell hysteresis flips it (dy-dx=3 >= 2)
        assert_eq!(next_orient(Orient::XFirst, c(0, 0), c(3, 6), 2), Orient::YFirst);
    }
}
