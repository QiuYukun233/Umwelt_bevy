//! Pure §5.1 keymap resolver. Bevy-free: the glue maps a Bevy `KeyCode` → [`Key`],
//! calls [`resolve`], and executes the returned [`KeyAction`]. Encoding §5.1's
//! no-conflict table HERE (not scattered across the input systems) makes its two
//! "good context-sensitivity" classes machine-tested, so the table can't silently
//! drift into the self-contradiction §5.1 warns about:
//!
//! - **类 1 — 上下文外惰性 (`R`, `Backspace`).** Outside a routing chain they have NO
//!   live binding (`None`); inside they mean elbow-flip / anchor-back. One action per
//!   instant, no ambiguity. (`R`-as-reset was demoted to a button, so `R` is free.)
//! - **类 2 — 语义统一 (`[` / `]`).** Always the SAME concept ("move one layer"); the
//!   context only switches the *target*: viewed layer outside routing, routing head
//!   (via single-step) inside. (The via executor is parked; see the glue.)

use crate::core::kind::NeuronKind;

/// The keys §5.1 binds. `Other` = any key with no build binding (resolves to `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Space,
    S,
    F,
    Esc,
    BracketLeft,
    BracketRight,
    R,
    Backspace,
    Digit1,
    Digit2,
    Digit3,
    Other,
}

/// What a key resolves to in the current context. The glue executes these against the
/// sim / edit-state / routing FSM; this module owns only the *decision*.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// `Space` — play/pause the sim (live global binding; never overloaded, §5.1).
    PlayPause,
    /// `S` — step one tick.
    Step,
    /// `F` — fit the camera.
    Fit,
    /// `Esc` — cancel the routing chain if any, else clear the selection.
    Cancel,
    /// `[` / `]` OUTSIDE routing — shift the viewed layer by ±1.
    ViewLayer(i32),
    /// `[` / `]` INSIDE routing — single-step cross-layer via by ±1 (executor parked).
    Via(i32),
    /// `R` inside routing — flip the current L-elbow orientation.
    ElbowFlip,
    /// `Backspace` inside routing — retract to the previous anchor.
    AnchorBack,
    /// `1`–`3` — quick-pick a free-tissue rack swatch (place kind).
    PickSwatch(NeuronKind),
    /// No live binding in this context (类 1 上下文外惰性 / unbound key).
    None,
}

/// Resolve a key press in the current context to its single §5.1 action. `routing` is
/// true iff a wire chain is in progress (the FSM is routing).
pub fn resolve(key: Key, routing: bool) -> KeyAction {
    match key {
        // Live global bindings — same action in both contexts (§5.1 never overloads them).
        Key::Space => KeyAction::PlayPause,
        Key::S => KeyAction::Step,
        Key::F => KeyAction::Fit,
        Key::Esc => KeyAction::Cancel,
        // 类 2 语义统一: "move one layer", target switches on context.
        Key::BracketRight => {
            if routing { KeyAction::Via(1) } else { KeyAction::ViewLayer(1) }
        }
        Key::BracketLeft => {
            if routing { KeyAction::Via(-1) } else { KeyAction::ViewLayer(-1) }
        }
        // 类 1 上下文外惰性: no live binding outside routing.
        Key::R => {
            if routing { KeyAction::ElbowFlip } else { KeyAction::None }
        }
        Key::Backspace => {
            if routing { KeyAction::AnchorBack } else { KeyAction::None }
        }
        // Rack swatch quick-pick — the three free-tissue kinds (§5.1 `1`–`3`).
        Key::Digit1 => KeyAction::PickSwatch(NeuronKind::InterExc),
        Key::Digit2 => KeyAction::PickSwatch(NeuronKind::InterInh),
        Key::Digit3 => KeyAction::PickSwatch(NeuronKind::Modulator),
        Key::Other => KeyAction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_keys_are_context_independent() {
        for routing in [false, true] {
            assert_eq!(resolve(Key::Space, routing), KeyAction::PlayPause);
            assert_eq!(resolve(Key::S, routing), KeyAction::Step);
            assert_eq!(resolve(Key::F, routing), KeyAction::Fit);
            assert_eq!(resolve(Key::Esc, routing), KeyAction::Cancel);
        }
    }

    #[test]
    fn r_is_context_outside_inert_then_elbow_flip() {
        // 类 1: outside routing R has NO live binding (reset demoted to a button)…
        assert_eq!(resolve(Key::R, false), KeyAction::None);
        // …inside routing it flips the elbow.
        assert_eq!(resolve(Key::R, true), KeyAction::ElbowFlip);
    }

    #[test]
    fn backspace_is_outside_noop_not_delete() {
        // 类 1 / Q4: outside routing Backspace is a no-op, explicitly NOT a delete.
        assert_eq!(resolve(Key::Backspace, false), KeyAction::None);
        assert_eq!(resolve(Key::Backspace, true), KeyAction::AnchorBack);
    }

    #[test]
    fn brackets_are_semantically_unified_move_one_layer() {
        // 类 2: same concept ("move one layer"), only the target switches on context.
        assert_eq!(resolve(Key::BracketRight, false), KeyAction::ViewLayer(1));
        assert_eq!(resolve(Key::BracketLeft, false), KeyAction::ViewLayer(-1));
        assert_eq!(resolve(Key::BracketRight, true), KeyAction::Via(1));
        assert_eq!(resolve(Key::BracketLeft, true), KeyAction::Via(-1));
    }

    #[test]
    fn digits_pick_the_three_free_tissue_swatches() {
        for routing in [false, true] {
            assert_eq!(resolve(Key::Digit1, routing), KeyAction::PickSwatch(NeuronKind::InterExc));
            assert_eq!(resolve(Key::Digit2, routing), KeyAction::PickSwatch(NeuronKind::InterInh));
            assert_eq!(resolve(Key::Digit3, routing), KeyAction::PickSwatch(NeuronKind::Modulator));
        }
    }

    #[test]
    fn unbound_key_resolves_to_none() {
        assert_eq!(resolve(Key::Other, false), KeyAction::None);
        assert_eq!(resolve(Key::Other, true), KeyAction::None);
    }
}
