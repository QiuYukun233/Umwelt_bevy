//! Pure geometry: world ray → (cell, fractional offset) on a layer plane.
//! The Bevy-coupled cursor→ray step lives in the example as a thin wrapper
//! (PR1) and moves into a Bevy system here in PR2.

use bevy::math::{Vec2, Vec3};
use crate::{CellCoord, CELL_PITCH, LAYER_PITCH};

/// Intersect a world-space ray with the horizontal plane `y = layer * LAYER_PITCH`,
/// returning the rounded cell coord and the fractional XY offset within it
/// (`frac.x`, `frac.y` ∈ roughly `[-0.5, 0.5]`).
///
/// Returns `None` if the ray is parallel to the plane (|dir.y| < eps) or points
/// away from it (t < 0).
pub fn intersect_layer_plane(
    ray_origin: Vec3,
    ray_dir: Vec3,
    layer: i32,
) -> Option<(CellCoord, Vec2)> {
    let plane_y = layer as f32 * LAYER_PITCH;
    if ray_dir.y.abs() < 1e-6 {
        return None;
    }
    let t = (plane_y - ray_origin.y) / ray_dir.y;
    if t < 0.0 {
        return None;
    }
    let p = ray_origin + ray_dir * t;
    let gx = p.x / CELL_PITCH;
    let gy = p.z / CELL_PITCH;
    let (cx, cy) = (gx.round(), gy.round());
    Some((CellCoord::new(layer, cx as i32, cy as i32), Vec2::new(gx - cx, gy - cy)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    fn assert_close(a: Vec2, b: Vec2) {
        assert!((a - b).length() < EPS, "{:?} vs {:?}", a, b);
    }

    #[test]
    fn ray_straight_down_at_origin_layer0_lands_in_cell_0_0() {
        let r = intersect_layer_plane(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 0)
            .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 0, 0));
        assert_close(r.1, Vec2::ZERO);
    }

    #[test]
    fn ray_straight_down_offset_one_pitch_lands_in_cell_1_0() {
        let r = intersect_layer_plane(
            Vec3::new(CELL_PITCH, 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 1, 0));
        assert_close(r.1, Vec2::ZERO);
    }

    #[test]
    fn ray_straight_down_offset_negative_pitch_lands_in_cell_neg1_0() {
        let r = intersect_layer_plane(
            Vec3::new(-CELL_PITCH, 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, -1, 0));
    }

    #[test]
    fn ray_straight_down_z_offset_one_pitch_lands_in_cell_0_1() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, 5.0, CELL_PITCH),
            Vec3::new(0.0, -1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 0, 1));
    }

    #[test]
    fn ray_intersects_layer_plus_one_at_correct_plane() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, LAYER_PITCH + 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            1,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(1, 0, 0));
    }

    #[test]
    fn ray_intersects_layer_minus_one() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, -LAYER_PITCH + 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            -1,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(-1, 0, 0));
    }

    #[test]
    fn fractional_offset_within_cell_x_quarter() {
        let r = intersect_layer_plane(
            Vec3::new(CELL_PITCH * 0.25, 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 0, 0));
        assert!((r.1.x - 0.25).abs() < EPS, "frac.x = {}", r.1.x);
        assert!(r.1.y.abs() < EPS);
    }

    #[test]
    fn fractional_offset_negative_y_quarter() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, 5.0, -CELL_PITCH * 0.25),
            Vec3::new(0.0, -1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 0, 0));
        assert!((r.1.y + 0.25).abs() < EPS, "frac.y = {}", r.1.y);
    }

    #[test]
    fn fractional_boundary_just_inside_next_cell_rounds_to_it() {
        let r = intersect_layer_plane(
            Vec3::new(CELL_PITCH * 0.51, 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 1, 0));
    }

    #[test]
    fn ray_parallel_to_plane_returns_none() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            0,
        );
        assert!(r.is_none());
    }

    #[test]
    fn ray_pointing_away_from_plane_returns_none() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0), // up, away from y=0 from above
            0,
        );
        assert!(r.is_none());
    }

    #[test]
    fn ray_from_below_plane_pointing_up_hits() {
        let r = intersect_layer_plane(
            Vec3::new(0.0, -5.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            0,
        )
        .expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 0, 0));
    }

    #[test]
    fn oblique_ray_far_cell_lands_correctly() {
        // Origin above cell (3, 0); ray angles toward cell (3, 0) at y=0.
        let target = Vec3::new(3.0 * CELL_PITCH, 0.0, 0.0);
        let origin = Vec3::new(0.0, 5.0, 0.0);
        let dir = (target - origin).normalize();
        let r = intersect_layer_plane(origin, dir, 0).expect("hit");
        assert_eq!(r.0, CellCoord::new(0, 3, 0));
    }
}
