//! Monaco, with a plain text area for when it cannot load or is not wanted.

use dioxus::document::Eval;
use dioxus::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::{Button, Glyph, Icon, Look, Select, TextArea, use_id};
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

/// Put it in a `Fresh` when `code` should be replaced from outside.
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
                figcaption { class: "flex items-center gap-1.5 border-b border-line bg-raised px-3 py-1.5 text-[0.625rem] font-medium tracking-wide text-soft uppercase",
                    Glyph { icon: Icon::Code, size: 12 }
                    "{language}"
                }
            }
            pre { class: "max-h-96 overflow-auto bg-canvas p-3 font-mono text-xs leading-relaxed",
                for (index , (ink , text)) in inked(&code, &language.to_lowercase()).into_iter().enumerate() {
                    span { key: "{index}", class: ink.class(), "{text}" }
                }
            }
        }
    }
}

/// How a piece of code is colored.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Plain,
    Keyword,
    Text,
    Number,
    Comment,
}

impl Ink {
    const fn class(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Keyword => "text-accent",
            Self::Text => "text-good",
            Self::Number => "text-warn",
            Self::Comment => "text-soft italic",
        }
    }
}

/// The common keywords of the languages the sandbox runs.
const KEYWORDS: &[&str] = &[
    "abstract",
    "and",
    "as",
    "async",
    "await",
    "bool",
    "boolean",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "def",
    "default",
    "do",
    "done",
    "double",
    "elif",
    "else",
    "elsif",
    "end",
    "enum",
    "esac",
    "except",
    "export",
    "extends",
    "false",
    "False",
    "fi",
    "final",
    "finally",
    "float",
    "fn",
    "for",
    "from",
    "fun",
    "func",
    "function",
    "go",
    "if",
    "impl",
    "implements",
    "import",
    "in",
    "include",
    "int",
    "interface",
    "is",
    "lambda",
    "let",
    "long",
    "match",
    "mod",
    "module",
    "mut",
    "namespace",
    "new",
    "nil",
    "None",
    "not",
    "null",
    "or",
    "package",
    "pass",
    "private",
    "protected",
    "pub",
    "public",
    "raise",
    "require",
    "return",
    "self",
    "static",
    "std",
    "string",
    "struct",
    "super",
    "switch",
    "template",
    "then",
    "this",
    "throw",
    "trait",
    "true",
    "True",
    "try",
    "type",
    "typeof",
    "undefined",
    "use",
    "using",
    "val",
    "var",
    "virtual",
    "void",
    "when",
    "where",
    "while",
    "with",
    "yield",
];

/// Splits code into colored pieces. It only needs to look right, so it knows no grammar.
fn inked<'a>(code: &'a str, language: &str) -> Vec<(Ink, &'a str)> {
    let hashes = matches!(language, "python" | "ruby" | "bash");
    let run = |text: &str, belongs: fn(char) -> bool| text.find(|c| !belongs(c)).unwrap_or(text.len());
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let through = |text: &str, from: usize, end: &str| {
        text[from..].find(end).map_or(text.len(), |at| from + at + end.len())
    };
    let mut pieces = Vec::new();
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let line = rest.find('\n').unwrap_or(rest.len());
        let (ink, length) = if (hashes && first == '#') || (!hashes && rest.starts_with("//")) {
            (Ink::Comment, line)
        } else if !hashes && rest.starts_with("/*") {
            (Ink::Comment, through(rest, 2, "*/"))
        } else if rest.starts_with("\"\"\"") {
            (Ink::Text, through(rest, 3, "\"\"\""))
        } else if first == '`' {
            (Ink::Text, through(rest, 1, "`"))
        } else if first == '"' || (first == '\'' && language != "rust") {
            // A quote that is never closed colors its own line, not the rest of the code.
            (Ink::Text, 1 + closing(&rest[1..line], first).map_or(line - 1, |at| at + 1))
        } else if first.is_ascii_digit() {
            (Ink::Number, run(rest, |c| c.is_ascii_alphanumeric() || c == '.' || c == '_'))
        } else if word(first) {
            let length = run(rest, |c| c.is_alphanumeric() || c == '_');
            (if KEYWORDS.contains(&&rest[..length]) { Ink::Keyword } else { Ink::Plain }, length)
        } else {
            let more = rest.char_indices().skip(1).find(|(_, c)| word(*c) || "\"'`#/".contains(*c));
            (Ink::Plain, more.map_or(rest.len(), |(at, _)| at))
        };
        let (piece, after) = rest.split_at(length);
        pieces.push((ink, piece));
        rest = after;
    }
    pieces
}

/// Where a quoted text ends, skipping escaped characters.
fn closing(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    text.char_indices()
        .find(|(_, c)| {
            let ends = *c == quote && !escaped;
            escaped = *c == '\\' && !escaped;
            ends
        })
        .map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::{Ink, inked};

    fn colored(code: &str, language: &str) -> Vec<(Ink, String)> {
        let pieces = inked(code, language);
        assert_eq!(pieces.iter().map(|(_, text)| *text).collect::<String>(), code, "no character is lost");
        pieces
            .into_iter()
            .filter(|(ink, _)| *ink != Ink::Plain)
            .map(|(ink, text)| (ink, text.to_owned()))
            .collect()
    }

    #[test]
    fn code_is_colored_without_losing_any() {
        let python = "def f(n: int) -> int:\n    # héllo\n    return \"a\\\"b\" + 12\n";
        assert_eq!(
            colored(python, "python"),
            [
                (Ink::Keyword, "def"),
                (Ink::Keyword, "int"),
                (Ink::Keyword, "int"),
                (Ink::Comment, "# héllo"),
                (Ink::Keyword, "return"),
                (Ink::Text, "\"a\\\"b\""),
                (Ink::Number, "12"),
            ]
            .map(|(ink, text)| (ink, text.to_owned()))
        );
        let rust = "fn f<'a>(x: &'a str) {} // it's\n/* open";
        assert_eq!(
            colored(rust, "rust"),
            [(Ink::Keyword, "fn"), (Ink::Comment, "// it's"), (Ink::Comment, "/* open")]
                .map(|(ink, text)| (ink, text.to_owned()))
        );
        assert_eq!(colored("x = 'open\ny", "javascript"), [(Ink::Text, "'open".to_owned())]);
    }
}
