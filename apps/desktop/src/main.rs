//! The Windows application.

// Release builds open without a console window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod instance;

use std::path::PathBuf;

use dioxus::desktop::{Config, LogicalSize, WindowBuilder, icon_from_memory, window};
use dioxus::prelude::*;

use crate::instance::Instance;

/// WebView2 loads the app from this fixed local address, which it does not count
/// as secure, so it would refuse the microphone and camera. The switch covers
/// this address only. The second switch repeats the defaults it replaces.
const BROWSER_ARGUMENTS: &str = "--unsafely-treat-insecure-origin-as-secure=http://dioxus.index.html \
     --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

const DARK_SURFACE: (u8, u8, u8, u8) = (29, 26, 22, 255);

fn main() -> std::io::Result<()> {
    // Windows passes a link as the first argument.
    let link = std::env::args().nth(1).unwrap_or_default();
    let folder = data_folder();
    let runtime = tokio::runtime::Runtime::new()?;
    let _context = runtime.enter();
    let instance = match Instance::claim(&folder) {
        Ok(instance) => Some(instance),
        // Another window is open. It shows the link, unless it is just closing.
        Err(name) if runtime.block_on(instance::hand_over(&name, &link)).is_ok() => return Ok(()),
        Err(_) => None,
    };
    if !link.is_empty() {
        evalora_ui::open_link(link);
    }

    let window = WindowBuilder::new()
        .with_title("Evalora")
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(380.0, 600.0));
    let mut config = Config::new()
        .with_window(window)
        .with_menu(None)
        .with_custom_index(evalora_ui::page())
        .with_background_color(DARK_SURFACE)
        // The native handler would swallow the drags that reorder questions.
        .with_disable_drag_drop_handler(true)
        .with_data_directory(folder)
        .with_windows_browser_args(BROWSER_ARGUMENTS);
    if let Ok(icon) = icon_from_memory(include_bytes!("../icons/icon.png")) {
        config = config.with_icon(icon);
    }
    LaunchBuilder::desktop().with_cfg(config).with_context(instance).launch(Windows);
    Ok(())
}

/// Shows the shared app, and the links that later starts of the program bring.
#[component]
fn Windows() -> Element {
    let instance = use_context::<Option<Instance>>();
    use_future(move || {
        let (instance, window) = (instance.clone(), window());
        async move {
            let Some(mut later) = instance.and_then(|instance| instance.listen()) else { return };
            while let Some(link) = later.recv().await {
                window.set_minimized(false);
                window.set_focus();
                if !link.is_empty() {
                    evalora_ui::open_link(link);
                }
            }
        }
    });
    rsx! { evalora_ui::Evalora {} }
}

/// Where the web view keeps the sign-in and settings. The default is next to the
/// program, which an installed app can't write to.
fn data_folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("Evalora")
}
