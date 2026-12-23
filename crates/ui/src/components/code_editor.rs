//! Monaco, with a plain text area for when it cannot load or is not wanted.

use dioxus::document::Eval;
use dioxus::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::{Button, Icon, Look, Select, TextArea, use_id};
use crate::js;
use crate::state::use_app;

/// Pinned, so an update of the package cannot change what candidates load.
const MONACO: &str = "https://cdn.jsdelivr.net/npm/monaco-editor@0.52.2/min/vs";

/// The languages the sandbox runs: its name, Monaco's name and the visible one.
const LANGUAGES: &[(&str, &str, &str)] = &[
    ("python", "python", "Python"),
    ("javascript", "javascript", "JavaScript"),
    ("typescript", "typescript", "TypeScript"),
    ("java", "java", "Java"),
    ("kotlin", "kotlin", "Kotlin"),
    ("csharp", "csharp", "C#"),
    ("c++", "cpp", "C++"),
    ("c", "c", "C"),
    ("go", "go", "Go"),
    ("rust", "rust", "Rust"),
    ("ruby", "ruby", "Ruby"),
    ("bash", "shell", "Bash"),
];

pub fn language_options() -> Vec<(String, String)> {
    LANGUAGES.iter().map(|(id, _, name)| ((*id).to_owned(), (*name).to_owned())).collect()
}

/// The sandbox's name for a language written by a person or an AI.
pub fn known_language(name: &str) -> String {
    let name = name.trim().to_lowercase();
    let found = LANGUAGES
        .iter()
        .find(|(id, monaco, label)| *id == name || *monaco == name || label.to_lowercase() == name);
    found.map_or("python", |(id, ..)| id).to_owned()
}

fn monaco_language(id: &str) -> &'static str {
    LANGUAGES.iter().find(|(own, ..)| *own == id).map_or("plaintext", |(_, monaco, _)| monaco)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Note {
    code: Option<String>,
    failed: bool,
}

/// Give it a `key` that changes when `code` should be replaced from outside.
#[component]
pub fn CodeEditor(
    code: Signal<String>,
    language: Signal<String>,
    #[props(default)] children: Element,
) -> Element {
    let app = use_app();
    let id = use_id();
    let mut code = code;
    let mut language = language;
    let mut plain = use_signal(|| false);
    let mut frame = use_signal(|| None::<Eval>);

    let holder = id.clone();
    let start = move |_| {
        let mut eval = js::open(
            "editor",
            [json!({
                "id": holder, "base": MONACO, "code": code.peek().clone(),
                "language": monaco_language(&language.peek()), "dark": app.is_dark(),
            })],
        );
        frame.set(Some(eval));
        spawn(async move {
            while let Ok(note) = eval.recv::<Note>().await {
                if let Some(text) = note.code {
                    code.set(text);
                }
                if note.failed {
                    plain.set(true);
                }
            }
        });
    };
    let closing = id.clone();
    use_drop(move || js::stop(&closing));

    rsx! {
        div { class: "flex h-full min-h-72 flex-col overflow-hidden rounded-lg border border-line bg-surface",
            div { class: "flex flex-wrap items-center gap-2 border-b border-line px-3 py-2",
                div { class: "w-36",
                    Select {
                        name: "Programming language",
                        options: language_options(),
                        value: language(),
                        onchange: move |choice: String| {
                            if let Some(eval) = frame() {
                                let _ = eval.send(json!({ "language": monaco_language(&choice) }));
                            }
                            language.set(choice);
                        },
                    }
                }
                Button {
                    look: Look::Quiet,
                    small: true,
                    icon: if plain() { Icon::Code } else { Icon::Type },
                    onclick: move |_| plain.toggle(),
                    if plain() { "Code editor" } else { "Plain text" }
                }
                div { class: "ml-auto flex gap-2", {children} }
            }
            if plain() {
                div { class: "flex-1 overflow-y-auto p-2",
                    TextArea { name: "Code", mono: true, rows: 18, value: code(), oninput: move |text| code.set(text) }
                }
            } else {
                div { id: "{id}", class: "min-h-0 flex-1", onmounted: start }
            }
        }
    }
}

/// Code that is only read.
#[component]
pub fn CodeBlock(code: String, #[props(default)] language: String) -> Element {
    rsx! {
        figure { class: "overflow-hidden rounded-lg border border-line",
            if !language.is_empty() {
                figcaption { class: "border-b border-line bg-raised px-3 py-1.5 font-mono text-xs text-soft", "{language}" }
            }
            pre { class: "max-h-96 overflow-auto bg-canvas p-3 font-mono text-xs leading-relaxed", "{code}" }
        }
    }
}
