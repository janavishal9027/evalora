//! The Windows, macOS and Linux application.

// Release builds open without a console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use dioxus::desktop::{Config, LogicalSize, WindowBuilder, icon_from_memory};
use dioxus::prelude::*;

/// WebView2 loads the app from this fixed local address, which it does not count
/// as secure, so it would refuse the microphone and camera. The switch covers
/// this address only. The second switch repeats the defaults it replaces.
const BROWSER_ARGUMENTS: &str = "--unsafely-treat-insecure-origin-as-secure=http://dioxus.index.html \
     --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

const DARK_SURFACE: (u8, u8, u8, u8) = (29, 26, 22, 255);

fn main() {
    let window = WindowBuilder::new()
        .with_title("Evalora")
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(380.0, 600.0));
    let mut config = Config::new()
        .with_window(window)
        .with_menu(None)
        .with_background_color(DARK_SURFACE)
        // The native handler would swallow the drags that reorder questions.
        .with_disable_drag_drop_handler(true)
        .with_windows_browser_args(BROWSER_ARGUMENTS);
    if let Ok(icon) = icon_from_memory(include_bytes!("../icons/icon.png")) {
        config = config.with_icon(icon);
    }
    if let Some(folder) = data_folder() {
        config = config.with_data_directory(folder);
    }
    LaunchBuilder::desktop().with_cfg(config).launch(evalora_ui::Evalora);
}

/// Where the web view keeps the sign-in and settings. The default is next to the
/// program, which an installed app can't write to.
fn data_folder() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        let shared = if cfg!(target_os = "macos") { "Library/Application Support" } else { ".local/share" };
        Some(home.join(shared))
    };
    base.map(|base| base.join("Evalora"))
}
