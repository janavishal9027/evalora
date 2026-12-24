//! The Evalora application, shared by the Windows, Android and iOS apps.

mod api;
mod components;
mod csv;
mod js;
mod links;
mod pages;
mod route;
mod shell;
mod state;

use dioxus::prelude::*;

use crate::components::Toasts;
pub use crate::links::open_link;
use crate::route::Route;
use crate::state::App;

const STYLES: Asset = asset!("/assets/app.css");
const INTER: Asset = asset!("/assets/fonts/inter.woff2");
const SPACE_GROTESK: Asset = asset!("/assets/fonts/space-grotesk.woff2");

/// The page that hosts the app. Its styles are in the head, so nothing is drawn
/// before it is styled.
pub fn page() -> String {
    let fonts = [("Inter", INTER), ("Space Grotesk", SPACE_GROTESK)].map(|(name, file)| {
        format!(
            "@font-face{{font-family:'{name}';src:url('{file}') format('woff2');font-weight:300 800;font-display:swap}}"
        )
    });
    include_str!("index.html").replace("{fonts}", &fonts.concat()).replace("{styles}", &STYLES.to_string())
}

/// The root component of every platform.
#[component]
pub fn Evalora() -> Element {
    use_hook(js::install);
    let app = use_context_provider(App::new);
    use_future(move || app.start());
    rsx! {
        document::Title { "Evalora" }
        Router::<Route> {}
        Toasts {}
    }
}
