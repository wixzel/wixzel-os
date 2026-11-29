//! Provider for the everyday settings (ADR-0020): `settings.read` and each
//! area's `settings.<area>.set` all run this one program. Its sandbox is a
//! `session` one: the session's sockets (PipeWire, Hyprland, the system
//! D-Bus), a read-only `/sys`, and a short list of the user's settings
//! files; no network and nothing else of the home. The logic is Settings'
//! own, in wx-settings-core.

use wx_provider::{Error, serve};
use wx_settings_core::System;
use wx_settings_core::everyday::handle;

/// Each program it runs is held to this long (nmcli waits up to 12 s for a
/// Wi-Fi connection).
const PROGRAM_SECS: u32 = 15;

fn main() -> std::process::ExitCode {
    serve(|request| {
        handle(&request.input, &System { secs: PROGRAM_SECS })
            .map_err(|f| Error::new(f.code, f.message))
    })
}
