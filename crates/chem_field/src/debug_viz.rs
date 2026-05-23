use crate::core::channel::Channel;
use crate::plugin::ChemFieldSceneRes;
use bevy::prelude::*;

#[derive(Resource, Clone)]
pub struct DebugVizConfig {
    pub channel: Channel,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub resolution: UVec3,
    pub threshold: f32,
    pub max_value_for_color: f32,
}

impl Default for DebugVizConfig {
    fn default() -> Self {
        Self {
            channel: Channel::ChemA,
            bounds_min: Vec3::splat(-5.0),
            bounds_max: Vec3::splat(5.0),
            resolution: UVec3::splat(16),
            threshold: 0.05,
            max_value_for_color: 1.0,
        }
    }
}

pub struct DebugVizPlugin;

impl Plugin for DebugVizPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DebugVizConfig>()
            .add_systems(Update, draw_voxel_field);
    }
}

fn draw_voxel_field(
    mut gizmos: Gizmos,
    cfg: Res<DebugVizConfig>,
    scene: Option<Res<ChemFieldSceneRes>>,
) {
    let Some(scene) = scene else {
        return;
    };
    let extent = cfg.bounds_max - cfg.bounds_min;
    let step = extent / cfg.resolution.as_vec3();
    for ix in 0..cfg.resolution.x {
        for iy in 0..cfg.resolution.y {
            for iz in 0..cfg.resolution.z {
                let pos = cfg.bounds_min
                    + step * Vec3::new(ix as f32 + 0.5, iy as f32 + 0.5, iz as f32 + 0.5);
                let v = scene.0.sample(cfg.channel, pos);
                if v < cfg.threshold {
                    continue;
                }
                let t = (v / cfg.max_value_for_color).clamp(0.0, 1.0);
                let color = Color::srgba(t, 0.3 * (1.0 - t), 1.0 - t, t.clamp(0.15, 0.9));
                gizmos.cuboid(
                    Transform::from_translation(pos).with_scale(step * 0.85),
                    color,
                );
            }
        }
    }
}
