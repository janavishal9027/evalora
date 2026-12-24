//! The Android and iOS application.

use dioxus::mobile::Config;
use dioxus::mobile::tao::event::Event;
use dioxus::prelude::*;

const DARK_SURFACE: (u8, u8, u8, u8) = (29, 26, 22, 255);

fn main() {
    let config = Config::new()
        .with_custom_index(evalora_ui::page())
        .with_background_color(DARK_SURFACE)
        // iOS reports links here. Android's come through `MainActivity.kt`.
        .with_custom_event_handler(|event, _| {
            if let Event::Opened { urls } = event {
                urls.iter().for_each(|url| evalora_ui::open_link(url.as_str()));
            }
        });
    LaunchBuilder::mobile().with_cfg(config).launch(evalora_ui::Evalora);
}
