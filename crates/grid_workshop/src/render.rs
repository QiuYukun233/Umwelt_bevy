use crate::core::coord::CellCoord;
use crate::core::kind::{CellContents, NeuronKind};
use crate::plugin::GridRes;
use bevy::prelude::*;
use std::collections::HashMap;

#[derive(Resource, Default)]
pub struct CellEntities(pub HashMap<CellCoord, Entity>);

#[derive(Resource, Default)]
pub struct LayerPlaneEntities(pub HashMap<i32, Entity>);

pub struct GridRenderPlugin;

impl Plugin for GridRenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CellEntities>()
            .init_resource::<LayerPlaneEntities>()
            .add_systems(Update, (sync_cell_entities, sync_layer_planes));
    }
}

fn color_for(contents: CellContents) -> Color {
    match contents {
        CellContents::Empty => Color::NONE,
        CellContents::Via => Color::srgb(0.85, 0.85, 0.85),
        CellContents::Neuron(NeuronKind::SensorOn) => Color::srgb(0.55, 0.85, 0.45),
        CellContents::Neuron(NeuronKind::InterExc) => Color::srgb(0.95, 0.65, 0.25),
        CellContents::Neuron(NeuronKind::InterInh) => Color::srgb(0.30, 0.55, 0.90),
        CellContents::Neuron(NeuronKind::Modulator) => Color::srgb(0.70, 0.40, 0.85),
        CellContents::Neuron(NeuronKind::Motor) => Color::srgb(0.85, 0.30, 0.30),
    }
}

fn sync_cell_entities(
    mut commands: Commands,
    grid: Res<GridRes>,
    mut tracked: ResMut<CellEntities>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    use std::collections::HashSet;

    let grid_coords: HashSet<CellCoord> =
        grid.0.occupied_cells().map(|(c, _)| c).collect();

    // Despawn entities for removed cells
    let removed: Vec<CellCoord> = tracked
        .0
        .keys()
        .filter(|c| !grid_coords.contains(c))
        .copied()
        .collect();
    for coord in removed {
        if let Some(entity) = tracked.0.remove(&coord) {
            commands.entity(entity).despawn();
        }
    }

    // Spawn entities for new cells
    for (coord, contents) in grid.0.occupied_cells() {
        if tracked.0.contains_key(&coord) {
            continue;
        }
        let mesh = meshes.add(Cuboid::new(0.85, 0.85, 0.85));
        let material = materials.add(StandardMaterial {
            base_color: color_for(contents),
            ..default()
        });
        let entity = commands
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_translation(coord.to_world()),
            ))
            .id();
        tracked.0.insert(coord, entity);
    }
}

fn sync_layer_planes(
    mut commands: Commands,
    grid: Res<GridRes>,
    mut tracked: ResMut<LayerPlaneEntities>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    use crate::core::coord::{CELL_PITCH, LAYER_PITCH};
    use std::collections::HashSet;

    let active_layers: HashSet<i32> =
        grid.0.occupied_cells().map(|(c, _)| c.layer).collect();

    // Despawn planes for layers with no cells
    let removed: Vec<i32> = tracked
        .0
        .keys()
        .filter(|l| !active_layers.contains(l))
        .copied()
        .collect();
    for layer in removed {
        if let Some(entity) = tracked.0.remove(&layer) {
            commands.entity(entity).despawn();
        }
    }

    // Spawn planes for new layers
    for layer in active_layers {
        if tracked.0.contains_key(&layer) {
            continue;
        }
        let mesh = meshes.add(Plane3d::default().mesh().size(10.0 * CELL_PITCH, 10.0 * CELL_PITCH));
        let material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.4, 0.4, 0.45, 0.18),
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        let entity = commands
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_translation(Vec3::new(
                    0.0,
                    layer as f32 * LAYER_PITCH - 0.45,
                    0.0,
                )),
            ))
            .id();
        tracked.0.insert(layer, entity);
    }
}
