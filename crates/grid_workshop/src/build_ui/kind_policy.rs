//! Node-kind editing policy for the rack/drop interaction: the hardware-vs-free
//! split (§4.2.1) and what a kind-swatch drop does to an occupied cell (§4.2.1
//! decision a: inter↔modulator swaps in place; §4.2.2: fixed pins are not
//! overwritable). Pure; Bevy-free.

use crate::core::kind::NeuronKind;

/// Hardware-bound (sensor/motor) vs free tissue (exc/inh/mod). NOT a source/sink
/// topology claim — the engine enforces no such constraint (§6). (§4.2.1)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoClass {
    HardwareIo,
    Free,
}

/// What happens when a rack swatch is dropped on an occupied cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapAction {
    InPlace,
    RejectFixedPin,
}

/// Hardware-bound (sensor/motor) vs free tissue (exc/inh/mod). NOT a source/sink
/// topology claim — the engine enforces no such constraint (§6). (§4.2.1)
pub fn io_class(kind: NeuronKind) -> IoClass {
    match kind {
        NeuronKind::SensorOn | NeuronKind::Motor => IoClass::HardwareIo,
        NeuronKind::InterExc | NeuronKind::InterInh | NeuronKind::Modulator => IoClass::Free,
    }
}

/// What happens when a rack swatch of `new` is dropped on an occupied cell of `old`.
/// Free→free = in-place replace_kind (incl. inter↔modulator, decision a). Drop on a
/// fixed pin = rejected (hardware not overwritable). The rack holds only free tissue,
/// so `old`/`new` are always free in practice; `is_fixed_pin` is the authoritative
/// guard (`old`/`new` kept in the signature for a future Dale-aware policy).
pub fn swap_action(_old: NeuronKind, _new: NeuronKind, is_fixed_pin: bool) -> SwapAction {
    if is_fixed_pin {
        SwapAction::RejectFixedPin
    } else {
        SwapAction::InPlace
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::kind::NeuronKind::*;

    #[test]
    fn io_class_splits_hardware_vs_free() {
        assert_eq!(io_class(SensorOn), IoClass::HardwareIo);
        assert_eq!(io_class(Motor), IoClass::HardwareIo);
        for k in [InterExc, InterInh, Modulator] {
            assert_eq!(io_class(k), IoClass::Free);
        }
    }

    #[test]
    fn swap_among_free_is_in_place() {
        // includes inter<->modulator (§4.2.1 decision a)
        assert_eq!(swap_action(InterExc, Modulator, false), SwapAction::InPlace);
        assert_eq!(swap_action(Modulator, InterInh, false), SwapAction::InPlace);
    }

    #[test]
    fn drop_on_fixed_pin_is_rejected() {
        assert_eq!(swap_action(SensorOn, InterExc, true), SwapAction::RejectFixedPin);
    }
}
