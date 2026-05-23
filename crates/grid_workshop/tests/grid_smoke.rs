use bevy::prelude::*;
use grid_workshop::{CellContents, CellCoord, GridPlugin, GridRes, NeuronKind};

#[test]
fn plugin_initializes_empty_grid_resource() {
    let mut app = App::new();
    app.add_plugins(GridPlugin);
    app.update();
    let grid = &app.world().resource::<GridRes>().0;
    assert_eq!(grid.len(), 0);
}

#[test]
fn plugin_lets_callers_place_via_resource_mut() {
    let mut app = App::new();
    app.add_plugins(GridPlugin);
    {
        let mut grid = app.world_mut().resource_mut::<GridRes>();
        grid.0
            .place(CellCoord::new(0, 0, 0), CellContents::Neuron(NeuronKind::Motor))
            .unwrap();
    }
    app.update();
    let grid = &app.world().resource::<GridRes>().0;
    assert_eq!(grid.len(), 1);
    assert_eq!(
        grid.get(CellCoord::new(0, 0, 0)),
        CellContents::Neuron(NeuronKind::Motor)
    );
}
