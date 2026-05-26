use bevy::prelude::*;
use grid_workshop::{
    CellContents, CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, Routes,
};

#[test]
fn plugin_initializes_empty_grid_resource() {
    let mut app = App::new();
    app.add_plugins(GridPlugin);
    app.update();
    let grid = &app.world().resource::<GridRes>().0;
    assert_eq!(grid.len(), 0);
}

#[test]
fn plugin_lets_callers_place_via_ops() {
    let mut app = App::new();
    app.add_plugins(GridPlugin);
    {
        let mut grid = app.world_mut().resource_mut::<GridRes>();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid.0, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::Motor).unwrap();
    }
    app.update();
    let grid = &app.world().resource::<GridRes>().0;
    assert_eq!(grid.len(), 1);
    assert_eq!(
        grid.get(CellCoord::new(0, 0, 0)),
        CellContents::Neuron(NeuronKind::Motor)
    );
}
