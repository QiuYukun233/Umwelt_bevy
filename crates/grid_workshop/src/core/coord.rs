use glam::Vec3;

pub const CELL_PITCH: f32 = 1.0;
pub const LAYER_PITCH: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellCoord {
    pub layer: i32,
    pub x: i32,
    pub y: i32,
}

impl CellCoord {
    pub fn new(layer: i32, x: i32, y: i32) -> Self {
        Self { layer, x, y }
    }

    pub fn to_world(self) -> Vec3 {
        Vec3::new(
            self.x as f32 * CELL_PITCH,
            self.layer as f32 * LAYER_PITCH,
            self.y as f32 * CELL_PITCH,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    #[test]
    fn origin_cell_maps_to_origin() {
        let c = CellCoord { layer: 0, x: 0, y: 0 };
        let w = c.to_world();
        assert_relative_eq!(w.x, 0.0);
        assert_relative_eq!(w.y, 0.0);
        assert_relative_eq!(w.z, 0.0);
    }

    #[test]
    fn x_axis_maps_via_cell_pitch() {
        let c = CellCoord { layer: 0, x: 3, y: 0 };
        assert_relative_eq!(c.to_world().x, 3.0 * CELL_PITCH);
    }

    #[test]
    fn y_axis_maps_to_world_z_via_cell_pitch() {
        let c = CellCoord { layer: 0, x: 0, y: 4 };
        assert_relative_eq!(c.to_world().z, 4.0 * CELL_PITCH);
    }

    #[test]
    fn layer_maps_to_world_y_via_layer_pitch() {
        let c = CellCoord { layer: 2, x: 0, y: 0 };
        assert_relative_eq!(c.to_world().y, 2.0 * LAYER_PITCH);
    }

    #[test]
    fn negative_coords_work() {
        let c = CellCoord { layer: -1, x: -2, y: -3 };
        let w = c.to_world();
        assert_relative_eq!(w.x, -2.0 * CELL_PITCH);
        assert_relative_eq!(w.y, -1.0 * LAYER_PITCH);
        assert_relative_eq!(w.z, -3.0 * CELL_PITCH);
    }

    #[test]
    fn coord_is_hashable() {
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(CellCoord { layer: 0, x: 0, y: 0 });
        set.insert(CellCoord { layer: 0, x: 0, y: 0 });
        assert_eq!(set.len(), 1);
    }
}
