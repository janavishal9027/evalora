//! The bridge to `browser.js`, which wraps the browser features Dioxus lacks.
//! The apps draw in the system's web view: WebView2 on Windows, Android System
//! WebView, and WKWebView on iOS. The same script runs in all of them.

use dioxus::document::{Eval, eval};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

const BROWSER: &str = include_str!("browser.js");

/// Must run before any other call. `App` does this while it first renders.
pub fn install() {
    eval(BROWSER);
}

/// Values are embedded as JSON, which is also valid JavaScript, so text from
/// people is always data and never code.
fn arguments(values: &impl Serialize) -> String {
    match serde_json::to_value(values) {
        Ok(Value::Array(values)) => {
            values.iter().map(Value::to_string).collect::<Vec<_>>().join(",").replace('<', "\\u003c")
        }
        Ok(value) => value.to_string().replace('<', "\\u003c"),
        Err(_) => String::new(),
    }
}

/// Runs a function and ignores its result.
pub fn tell(function: &'static str, values: impl Serialize) {
    eval(&format!("evalora.{function}({})", arguments(&values)));
}

/// Runs a function and waits for its result.
pub async fn ask<T: DeserializeOwned>(function: &'static str, values: impl Serialize) -> Option<T> {
    let script = format!("return (await evalora.{function}({})) ?? null", arguments(&values));
    eval(&script).join().await.ok()
}

/// Starts a function that keeps talking to Rust until it is stopped.
pub fn open(function: &'static str, values: impl Serialize) -> Eval {
    let values = arguments(&values);
    let comma = if values.is_empty() { "" } else { "," };
    eval(&format!("await evalora.{function}(dioxus{comma}{values})"))
}

pub fn stop(name: &str) {
    eval(&format!("evalora.stop({})", arguments(&[name])));
}

pub async fn sleep(milliseconds: u32) {
    ask::<Value>("wait", [milliseconds]).await;
}
