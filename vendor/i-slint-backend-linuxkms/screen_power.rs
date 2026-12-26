// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

//! Lets the application stop the video signal, so that an external monitor goes to standby.

use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(true);
static EXTERNAL: AtomicBool = AtomicBool::new(false);

/// Starts or stops the video signal at the next turn of the event loop.
/// Nothing is rendered while it is stopped.
pub fn set_screen_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Whether the screen in use is a monitor on a cable, rather than a built-in panel.
pub fn screen_is_external() -> bool {
    EXTERNAL.load(Ordering::Relaxed)
}

pub(crate) fn wanted() -> bool {
    ON.load(Ordering::Relaxed)
}

pub(crate) fn note_connector(interface: drm::control::connector::Interface) {
    use drm::control::connector::Interface;
    let built_in = matches!(
        interface,
        Interface::EmbeddedDisplayPort | Interface::LVDS | Interface::DSI | Interface::DPI
    );
    EXTERNAL.store(!built_in, Ordering::Relaxed);
}
