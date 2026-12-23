//! The Evalora application, shared by the web, desktop and mobile clients.

mod api;
mod components;
mod js;
mod pages;
mod route;
mod shell;
mod state;

use dioxus::prelude::*;

use crate::components::Toasts;
use crate::route::Route;
use crate::state::App;

/// Also written into the web page itself, so a browser draws nothing before it is styled.
const STYLES: Asset = asset!("/assets/app.css", AssetOptions::css().with_static_head(true));
const INTER: Asset = asset!("/assets/fonts/inter.woff2");
const SPACE_GROTESK: Asset = asset!("/assets/fonts/space-grotesk.woff2");

/// The root component of every platform.
#[component]
pub fn Evalora() -> Element {
    use_hook(js::install);
    let app = use_context_provider(App::new);
    use_future(move || app.start());
    let fonts = [("Inter", INTER), ("Space Grotesk", SPACE_GROTESK)].map(|(name, file)| {
        format!(
            "@font-face{{font-family:'{name}';src:url('{file}') format('woff2');font-weight:300 800;font-display:swap}}"
        )
    });
    rsx! {
        document::Title { "Evalora" }
        document::Meta { name: "viewport", content: "width=device-width, initial-scale=1, viewport-fit=cover" }
        document::Style { {fonts.concat()} }
        document::Stylesheet { href: STYLES }
        Router::<Route> {}
        Toasts {}
    }
}
