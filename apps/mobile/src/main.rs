//! The Android and iOS application.

use dioxus::mobile::Config;
use dioxus::mobile::tao::event::Event;
use dioxus::prelude::*;

const DARK_SURFACE: (u8, u8, u8, u8) = (29, 26, 22, 255);

/// Makes the app look for messages from its page four times a second.
///
/// Usually a message wakes it. But tao 0.34 misses a message that arrives together
/// with a window event, and then the app waits for the next one. Right after the
/// start there is none, and the screen stays empty. tao 0.37 has a fix
/// (<https://github.com/tauri-apps/tao/pull/1304>), which Dioxus 0.7 can't use.
#[cfg(target_os = "android")]
fn look_for_messages() {
    let Some(app) = ndk::looper::ForeignLooper::for_thread() else { return };
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            app.wake();
        }
    });
}

fn main() {
    #[cfg(target_os = "android")]
    look_for_messages();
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
