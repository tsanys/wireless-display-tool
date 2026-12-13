//! Opt-in keyboard forwarding from a paired TV receiver to the macOS host.
//!
//! Permission is requested only when the sender user enables this feature.

use crate::signaling::protocol::RemoteKey;

#[cfg(target_os = "macos")]
pub fn request_access() -> Result<(), String> {
    use objc2_core_graphics::{CGPreflightPostEventAccess, CGRequestPostEventAccess};

    if CGPreflightPostEventAccess() || CGRequestPostEventAccess() {
        Ok(())
    } else {
        Err("Izinkan WDT mengontrol komputer di Pengaturan Sistem > Privasi & Keamanan, lalu aktifkan remote input lagi.".to_string())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn request_access() -> Result<(), String> {
    Err("Remote input keyboard saat ini hanya tersedia di macOS.".to_string())
}

#[cfg(target_os = "macos")]
pub fn post_key(key: RemoteKey, pressed: bool) -> Result<(), String> {
    use objc2_core_graphics::{CGEvent, CGEventTapLocation};

    let key_code = match key {
        RemoteKey::ArrowUp => 0x7E,
        RemoteKey::ArrowDown => 0x7D,
        RemoteKey::ArrowLeft => 0x7B,
        RemoteKey::ArrowRight => 0x7C,
        RemoteKey::Enter => 0x24,
        RemoteKey::Escape => 0x35,
        RemoteKey::Backspace => 0x33,
        RemoteKey::Tab => 0x30,
        RemoteKey::Space => 0x31,
    };
    let event = CGEvent::new_keyboard_event(None, key_code, pressed)
        .ok_or_else(|| "macOS gagal membuat event keyboard.".to_string())?;
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn post_key(_key: RemoteKey, _pressed: bool) -> Result<(), String> {
    Err("Remote input keyboard saat ini hanya tersedia di macOS.".to_string())
}
