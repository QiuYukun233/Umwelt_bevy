//! Sub-cell press-target split for a neuron (§2 table / §8-A, hitbox option A):
//! a neuron's cell divides into an **inner body** (click = select, drag = move) and
//! an **outer rim** (press = ROUTING grab — the wire-stub / 出线柄). Honest geometry:
//! wires leave via the cell edge (`draw_struts` min-corners), so inner = soma, rim =
//! axon-exit. Pure; Bevy-free. The Bevy system feeds the cursor's in-cell fraction +
//! renders the hover hint; this function owns the boundary so it's machine-tested
//! (same discipline as orientation/overlap).

/// Default body half-extent knob: the body is the central `INNER_FRAC` of the cell's
/// WIDTH (so `0.5` = central 50% of width). A feel knob — wiring is the high-frequency
/// act, so a generous rim keeps wire-start easy to hit; a mis-grab costs one `Esc`.
/// Tune during the D2 observe pass.
pub const DEFAULT_INNER_FRAC: f32 = 0.5;

/// Which sub-target of a neuron's cell the cursor is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitRegion {
    /// Inner square — the soma. Click = select, drag = move.
    Body,
    /// Outer rim — the wire-stub. Press = start/continue a wire (ROUTING grab).
    Rim,
}

/// Classify an in-cell cursor position. `frac_x`/`frac_y` are the offset from the cell
/// CENTER normalized by the cell pitch, each in `[-0.5, 0.5]` (cell edges at ±0.5).
/// `inner_frac` is the body square's side as a fraction of the cell width, so the body
/// half-extent is `inner_frac * 0.5`. Body iff the cursor is within that centered
/// square on BOTH axes; otherwise Rim.
pub fn hit_region(frac_x: f32, frac_y: f32, inner_frac: f32) -> HitRegion {
    let half = inner_frac * 0.5;
    if frac_x.abs() <= half && frac_y.abs() <= half {
        HitRegion::Body
    } else {
        HitRegion::Rim
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_is_body() {
        assert_eq!(hit_region(0.0, 0.0, 0.5), HitRegion::Body);
    }

    #[test]
    fn corner_is_rim() {
        assert_eq!(hit_region(0.45, 0.45, 0.5), HitRegion::Rim);
    }

    #[test]
    fn edge_midpoint_is_rim() {
        // hard against a cell edge on one axis → the axon-exit rim
        assert_eq!(hit_region(0.0, 0.48, 0.5), HitRegion::Rim);
        assert_eq!(hit_region(0.48, 0.0, 0.5), HitRegion::Rim);
    }

    #[test]
    fn just_inside_body_boundary_is_body() {
        // inner_frac 0.5 → body half-extent 0.25; 0.2 < 0.25
        assert_eq!(hit_region(0.2, 0.0, 0.5), HitRegion::Body);
        assert_eq!(hit_region(0.0, 0.2, 0.5), HitRegion::Body);
    }

    #[test]
    fn just_outside_body_boundary_is_rim() {
        // 0.3 > 0.25 half-extent → rim
        assert_eq!(hit_region(0.3, 0.0, 0.5), HitRegion::Rim);
    }

    #[test]
    fn inner_frac_is_a_knob() {
        // Same point (0.3, 0.3) flips on the knob: wide body includes it, narrow rejects.
        assert_eq!(hit_region(0.3, 0.3, 0.8), HitRegion::Body); // half-extent 0.40
        assert_eq!(hit_region(0.3, 0.3, 0.4), HitRegion::Rim); //  half-extent 0.20
    }
}
