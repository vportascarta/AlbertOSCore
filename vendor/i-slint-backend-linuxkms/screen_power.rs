// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

//! Lets the application stop the video signal, so that an external monitor goes to standby.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(true);
static EXTERNAL: AtomicBool = AtomicBool::new(false);
static NAME: OnceLock<String> = OnceLock::new();

/// Starts or stops the video signal at the next turn of the event loop.
/// Nothing is rendered while it is stopped.
pub fn set_screen_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Whether the screen in use is a monitor on a cable, rather than a built-in panel.
pub fn screen_is_external() -> bool {
    EXTERNAL.load(Ordering::Relaxed)
}

/// Name of the connector in use, such as `HDMI-A-1`, as in `/sys/class/drm`.
pub fn screen_name() -> Option<&'static str> {
    NAME.get().map(String::as_str)
}

pub(crate) fn wanted() -> bool {
    ON.load(Ordering::Relaxed)
}

pub(crate) fn note_connector(connector: &drm::control::connector::Info) {
    use drm::control::connector::Interface;
    let interface = connector.interface();
    let _ = NAME.set(format!("{}-{}", interface.as_str(), connector.interface_id()));
    let built_in = matches!(
        interface,
        Interface::EmbeddedDisplayPort | Interface::LVDS | Interface::DSI | Interface::DPI
    );
    EXTERNAL.store(!built_in, Ordering::Relaxed);
}
