//! Transient non-blocking notification resource (§4.2.1).
//!
//! Edits with connected consequences (cascade-delete tearing N edges, mod→non-mod
//! kind demotion dropping plastic edges) pop one — never a modal confirm.
//! View/test state: never enters the undo stack (§5.2).
//!
//! `ui_toast` (the egui render system) stays in the example until PR2.

use bevy::prelude::Resource;

/// A transient, NON-BLOCKING notification (§4.2.1): an edit with connected consequences
/// (cascade-delete tearing N edges, mod→non-mod kind demotion dropping plastic edges)
/// pops one of these — never a modal confirm. Carries an Undo affordance and ages out on
/// a timer. View/test state: never enters the undo stack (§5.2).
#[derive(Resource, Default)]
pub struct Toast {
    pub message: Option<String>,
    pub ttl: f32,
}

impl Toast {
    pub const SHOW_SECS: f32 = 6.0;

    pub fn show(&mut self, msg: impl Into<String>) {
        self.message = Some(msg.into());
        self.ttl = Self::SHOW_SECS;
    }

    pub fn clear(&mut self) {
        self.message = None;
        self.ttl = 0.0;
    }
}
