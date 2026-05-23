use bevy::prelude::*;
use chem_field::{
    Channel, ChemFieldPlugin, ChemFieldSceneRes, ChemicalPointSource, PhaseSpec, SceneBuilder,
};

#[test]
fn plugin_steps_scene_each_update() {
    let mut app = App::new();
    app.add_plugins(ChemFieldPlugin);
    app.init_resource::<Time>();

    let mut builder = SceneBuilder::new();
    builder.add_phase(PhaseSpec { duration: f32::INFINITY, evolving: true });
    builder.add_contributor(
        0,
        Channel::ChemA,
        Box::new(ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 1.0)),
    );
    app.insert_resource(ChemFieldSceneRes(builder.build()));

    for _ in 0..10 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(100));
        app.update();
    }
    let scene = &app.world().resource::<ChemFieldSceneRes>().0;
    let v = scene.sample(Channel::ChemA, Vec3::ZERO);
    assert!(v < 0.5 && v > 0.2, "expected amplitude in (0.2, 0.5), got {v}");
}
