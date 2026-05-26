use crate::routing::plugin::RoutesRes;
use bevy::prelude::*;

pub struct RoutesRenderPlugin;

impl Plugin for RoutesRenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, draw_edges_gizmos);
    }
}

fn draw_edges_gizmos(routes: Res<RoutesRes>, mut gizmos: Gizmos) {
    for (_eid, edge) in routes.0.edges() {
        let color = if edge.plastic {
            Color::srgb(0.95, 0.55, 0.20) // plastic = 橙色
        } else {
            Color::srgb(0.85, 0.85, 0.90) // fixed = 浅银色
        };
        let cells = edge.tree.cells();
        let parent = edge.tree.parent();
        for i in 1..cells.len() {
            if let Some(p) = parent[i] {
                let a = Vec3::from(cells[p as usize].to_world());
                let b = Vec3::from(cells[i].to_world());
                gizmos.line(a, b, color);
            }
        }
    }
}
