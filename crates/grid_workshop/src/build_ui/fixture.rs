//! The whole-ant integration fixture (spec §4.2.2①): the 20 fixed I/O terminals
//! (14 sensor + 6 motor channels) the player wires free interneurons between. These
//! pins are puzzle-given, hardware-bound, and not player-editable.

use std::collections::HashSet;

use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::NeuronKind;
use crate::routing::ops::EdgeOps;
use crate::routing::routes::Routes;

/// A fixed I/O terminal: hardware-bound, puzzle-given, not player-editable (§4.2.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedPin {
    pub coord: CellCoord,
    pub kind: NeuronKind, // SensorOn or Motor only
    pub channel: &'static str, // the bound hardware channel, e.g. "antL_chemA"
}

/// The whole-ant fixture: 14 sensor + 6 motor fixed pins on layer 0, laid out as a
/// legible two-column block (sensors at x=0, motors at x=16). Exact positions are a
/// presentation choice, not biology; the 14/6 split is the ant hardware (CLAUDE.md).
pub fn whole_ant_pins() -> Vec<FixedPin> {
    use NeuronKind::{Motor, SensorOn};
    let s = |y: i32, channel: &'static str| FixedPin { coord: CellCoord::new(0, 0, y), kind: SensorOn, channel };
    let m = |y: i32, channel: &'static str| FixedPin { coord: CellCoord::new(0, 16, y), kind: Motor, channel };
    vec![
        // 8 antennal chemoreceptors (L/R × ChemA/B/C/D)
        s(0, "antL_chemA"), s(1, "antL_chemB"), s(2, "antL_chemC"), s(3, "antL_chemD"),
        s(4, "antR_chemA"), s(5, "antR_chemB"), s(6, "antR_chemC"), s(7, "antR_chemD"),
        // 2 antennal mechanoreceptors
        s(8, "antL_mech"), s(9, "antR_mech"),
        // mouth taste, light, energy, damage
        s(10, "mouth_taste"), s(11, "light"), s(12, "energy"), s(13, "damage"),
        // 6 actuators: forward, turn_L, turn_R, gland_alpha, gland_beta, mandible
        m(0, "move_forward"), m(1, "turn_L"), m(2, "turn_R"),
        m(3, "gland_alpha"), m(4, "gland_beta"), m(5, "mandible"),
    ]
}

/// The hardware channel a fixed pin is bound to, if `coord` holds one (e.g.
/// `"antL_chemA"`). `None` for any non-pin cell. The inspector shows this as a fixed
/// pin's read-only identity (§5.3: "固定 I/O 端子选中 → 只读身份, 无可改字段").
pub fn pin_channel(coord: CellCoord) -> Option<&'static str> {
    whole_ant_pins()
        .into_iter()
        .find(|p| p.coord == coord)
        .map(|p| p.channel)
}

/// The set of coords occupied by fixed pins — the front-end consults this to make
/// pins non-deletable / non-movable / reject-drop (§4.2.2).
#[derive(Debug, Clone, Default)]
pub struct FixedPinSet(pub HashSet<CellCoord>);

impl FixedPinSet {
    pub fn len(&self) -> usize { self.0.len() }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn contains(&self, c: CellCoord) -> bool { self.0.contains(&c) }
}

/// Place every fixed pin on the grid and return the set of their coords. Free tissue
/// (interneurons) is added later by the player.
pub fn build_whole_ant(grid: &mut Grid, routes: &mut Routes) -> FixedPinSet {
    let mut set = HashSet::new();
    let mut ops = EdgeOps::new(grid, routes);
    for pin in whole_ant_pins() {
        ops.place_neuron(pin.coord, pin.kind).expect("fixture pin cells are distinct & empty");
        set.insert(pin.coord);
    }
    FixedPinSet(set)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::kind::CellContents;

    #[test]
    fn whole_ant_has_14_sensors_and_6_motors() {
        let pins = whole_ant_pins();
        assert_eq!(pins.len(), 20);
        let sensors = pins.iter().filter(|p| p.kind == NeuronKind::SensorOn).count();
        let motors = pins.iter().filter(|p| p.kind == NeuronKind::Motor).count();
        assert_eq!(sensors, 14, "ant hardware = 14 sensor channels");
        assert_eq!(motors, 6, "ant hardware = 6 actuator channels");
    }

    #[test]
    fn whole_ant_pins_are_distinct_cells_with_labels() {
        let pins = whole_ant_pins();
        let mut coords: Vec<_> = pins.iter().map(|p| p.coord).collect();
        coords.sort_by_key(|c| (c.layer, c.x, c.y));
        coords.dedup();
        assert_eq!(coords.len(), 20, "no two pins share a cell");
        assert!(pins.iter().all(|p| !p.channel.is_empty()), "every pin names its hardware channel");
    }

    #[test]
    fn pin_channel_names_a_pin_and_is_none_off_pin() {
        // a known sensor pin and a known motor pin resolve to their channel labels…
        assert_eq!(pin_channel(CellCoord::new(0, 0, 0)), Some("antL_chemA"));
        assert_eq!(pin_channel(CellCoord::new(0, 16, 5)), Some("mandible"));
        // …a cell with no fixed pin is None (free tissue / empty).
        assert_eq!(pin_channel(CellCoord::new(0, 8, 8)), None);
    }

    #[test]
    fn build_whole_ant_places_all_pins_and_reports_set() {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        let set = build_whole_ant(&mut grid, &mut routes);
        assert_eq!(set.len(), 20);
        for pin in whole_ant_pins() {
            assert!(set.contains(pin.coord), "pin {:?} marked fixed", pin.coord);
            assert!(matches!(grid.get(pin.coord), CellContents::Neuron(k) if k == pin.kind));
        }
    }
}
