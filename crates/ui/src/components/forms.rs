//! Labelled form controls. Each reports changes as plain values.

use dioxus::prelude::*;
use evalora_domain::Variants;

use super::{Glyph, Icon, use_id};

/// Label, hint and error around a control.
#[component]
fn Field(id: String, label: String, hint: String, error: Option<String>, children: Element) -> Element {
    rsx! {
        div { class: "grid content-start gap-1.5",
            if !label.is_empty() {
                label { r#for: "{id}", class: "font-medium", "{label}" }
            }
            {children}
            if let Some(error) = error {
                p { id: "{id}-note", class: "text-xs text-danger", "{error}" }
            } else if !hint.is_empty() {
                p { id: "{id}-note", class: "text-xs text-soft", "{hint}" }
            }
        }
    }
}

#[component]
pub fn TextInput(
    #[props(default)] label: String,
    value: String,
    oninput: EventHandler<String>,
    #[props(default = "text".into())] kind: String,
    #[props(default)] placeholder: String,
    #[props(default)] hint: String,
    #[props(default)] error: Option<String>,
    #[props(default)] autocomplete: String,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    /// Read by screen readers when there is no visible label.
    #[props(default)]
    name: Option<String>,
) -> Element {
    let id = use_id();
    rsx! {
        Field { id: id.clone(), label, hint, error: error.clone(),
            input {
                id: "{id}",
                class: "control",
                r#type: "{kind}",
                value: "{value}",
                placeholder: "{placeholder}",
                autocomplete: "{autocomplete}",
                required,
                disabled,
                "aria-label": name,
                "aria-invalid": error.is_some(),
                "aria-describedby": "{id}-note",
                oninput: move |event| oninput.call(event.value()),
            }
        }
    }
}

#[component]
pub fn TextArea(
    #[props(default)] label: String,
    value: String,
    oninput: EventHandler<String>,
    #[props(default = 4)] rows: u32,
    #[props(default)] placeholder: String,
    #[props(default)] hint: String,
    #[props(default)] error: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] mono: bool,
    #[props(default)] name: Option<String>,
) -> Element {
    let id = use_id();
    rsx! {
        Field { id: id.clone(), label, hint, error: error.clone(),
            textarea {
                id: "{id}",
                class: if mono { "control resize-y font-mono text-xs" } else { "control resize-y leading-relaxed" },
                rows: "{rows}",
                value: "{value}",
                placeholder: "{placeholder}",
                disabled,
                "aria-label": name,
                "aria-invalid": error.is_some(),
                "aria-describedby": "{id}-note",
                oninput: move |event| oninput.call(event.value()),
            }
        }
    }
}

#[component]
pub fn Select(
    #[props(default)] label: String,
    value: String,
    /// Value and visible text.
    options: Vec<(String, String)>,
    onchange: EventHandler<String>,
    #[props(default)] hint: String,
    #[props(default)] error: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] name: Option<String>,
    #[props(default)] icon: Option<Icon>,
) -> Element {
    let id = use_id();
    rsx! {
        Field { id: id.clone(), label, hint, error: error.clone(),
            div { class: "relative",
                if let Some(icon) = icon {
                    span { class: "pointer-events-none absolute inset-y-0 left-3 flex items-center text-soft", Glyph { icon } }
                }
                select {
                    id: "{id}",
                    class: if icon.is_some() { "control pl-9" } else { "control" },
                    disabled,
                    "aria-label": name,
                    "aria-invalid": error.is_some(),
                    "aria-describedby": "{id}-note",
                    onchange: move |event| onchange.call(event.value()),
                    for (option , text) in options {
                        option { key: "{option}", value: "{option}", selected: option == value, "{text}" }
                    }
                }
            }
        }
    }
}

/// A [`Select`] over one of the domain's enumerations.
#[component]
pub fn Pick<T: Variants>(
    #[props(default)] label: String,
    value: T,
    onchange: EventHandler<T>,
    #[props(default)] hint: String,
    #[props(default)] disabled: bool,
) -> Element {
    let options = T::VARIANTS
        .iter()
        .map(|option| (option.text().to_owned(), option.name().to_owned()))
        .collect::<Vec<_>>();
    rsx! {
        Select {
            label, hint, disabled, options,
            value: value.text(),
            onchange: move |text: String| {
                if let Some(option) = T::VARIANTS.iter().find(|option| option.text() == text) {
                    onchange.call(*option);
                }
            },
        }
    }
}

/// A filter over an enumeration, where empty text means "all".
#[component]
pub fn FilterBy<T: Variants>(
    all: String,
    value: Signal<Option<T>>,
    #[props(default)] onchange: EventHandler<()>,
) -> Element {
    let mut options = vec![(String::new(), all.clone())];
    options.extend(T::VARIANTS.iter().map(|option| (option.text().to_owned(), option.name().to_owned())));
    let mut value = value;
    rsx! {
        div { class: "w-44",
            Select {
                name: all,
                options,
                value: value().map(T::text).unwrap_or_default(),
                onchange: move |text: String| {
                    value.set(T::VARIANTS.iter().copied().find(|option| option.text() == text));
                    onchange.call(());
                },
            }
        }
    }
}

#[component]
pub fn Switch(
    label: String,
    #[props(default)] text: String,
    #[props(default)] icon: Option<Icon>,
    on: bool,
    onchange: EventHandler<bool>,
    #[props(default)] disabled: bool,
) -> Element {
    let id = use_id();
    rsx! {
        div { class: "flex items-center gap-3 py-2.5",
            if let Some(icon) = icon {
                Glyph { icon, class: "text-soft" }
            }
            div { class: "min-w-0 flex-1",
                label { r#for: "{id}", class: "font-medium", "{label}" }
                if !text.is_empty() {
                    p { class: "text-xs text-soft", "{text}" }
                }
            }
            button {
                id: "{id}",
                r#type: "button",
                role: "switch",
                "aria-checked": on,
                disabled,
                class: "h-6 w-11 shrink-0 rounded-full bg-line-strong p-0.5 transition-colors disabled:opacity-50 aria-checked:bg-accent",
                onclick: move |_| onchange.call(!on),
                span { class: if on { "block size-5 translate-x-5 rounded-full bg-canvas shadow transition-transform" } else { "block size-5 rounded-full bg-canvas shadow transition-transform" } }
            }
        }
    }
}

#[component]
pub fn Checkbox(
    on: bool,
    onchange: EventHandler<bool>,
    #[props(default)] name: Option<String>,
    children: Element,
) -> Element {
    rsx! {
        label { class: "flex cursor-pointer items-start gap-3",
            input {
                r#type: "checkbox",
                class: "mt-0.5 size-4 shrink-0 accent-(--accent)",
                checked: on,
                "aria-label": name,
                onchange: move |event| onchange.call(event.checked()),
            }
            span { class: "min-w-0", {children} }
        }
    }
}

/// Free text that searches once typing pauses.
#[component]
pub fn SearchBox(placeholder: String, onsearch: EventHandler<String>) -> Element {
    let mut typed = use_signal(|| 0_u32);
    rsx! {
        div { class: "relative min-w-52 flex-1",
            Glyph { icon: Icon::Search, class: "pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-soft" }
            input {
                class: "control pl-9",
                r#type: "search",
                placeholder: "{placeholder}",
                "aria-label": "{placeholder}",
                oninput: move |event| {
                    let turn = typed() + 1;
                    typed.set(turn);
                    spawn(async move {
                        crate::js::sleep(300).await;
                        if typed() == turn {
                            onsearch.call(event.value());
                        }
                    });
                },
            }
        }
    }
}

/// Short texts such as skills. Enter or a comma adds one.
#[component]
pub fn TagInput(
    label: String,
    tags: Vec<String>,
    onchange: EventHandler<Vec<String>>,
    #[props(default)] placeholder: String,
    #[props(default)] error: Option<String>,
) -> Element {
    let id = use_id();
    let mut text = use_signal(String::new);
    let current = use_hook(|| CopyValue::new(Vec::<String>::new()));
    let mut latest = current;
    latest.set(tags.clone());
    let add = move || {
        let mut tags = current.peek().clone();
        for tag in text.peek().split(',').map(str::trim).filter(|tag| !tag.is_empty()) {
            if !tags.iter().any(|existing| existing.eq_ignore_ascii_case(tag)) {
                tags.push(tag.to_owned());
            }
        }
        text.set(String::new());
        onchange.call(tags);
    };
    let mut on_key = add;
    let mut on_blur = add;
    rsx! {
        Field { id: id.clone(), label, hint: "Press Enter to add.", error,
            div { class: "control flex flex-wrap gap-1.5",
                for (index , tag) in tags.iter().cloned().enumerate() {
                    span { key: "{tag}", class: "inline-flex items-center gap-1 rounded-full bg-raised py-0.5 pr-1 pl-2.5 text-xs",
                        "{tag}"
                        button {
                            r#type: "button",
                            class: "rounded-full p-0.5 text-soft hover:text-ink",
                            "aria-label": "Remove {tag}",
                            onclick: move |_| {
                                let mut tags = current.peek().clone();
                                tags.remove(index);
                                onchange.call(tags);
                            },
                            Glyph { icon: Icon::Close, size: 12 }
                        }
                    }
                }
                input {
                    id: "{id}",
                    class: "min-w-24 flex-1 bg-transparent outline-none",
                    value: "{text}",
                    placeholder: "{placeholder}",
                    oninput: move |event| text.set(event.value()),
                    onkeydown: move |event| {
                        if event.key() == Key::Enter || event.key() == Key::Character(",".into()) {
                            event.prevent_default();
                            on_key();
                        }
                    },
                    onblur: move |_| {
                        if !text.peek().trim().is_empty() {
                            on_blur();
                        }
                    },
                }
            }
        }
    }
}

/// A period up to now, in days. No value means all time.
#[component]
pub fn DaysFilter(value: Signal<Option<i32>>, #[props(default)] onchange: EventHandler<()>) -> Element {
    let mut value = value;
    let mut options = vec![(String::new(), "All Time".to_owned())];
    options.extend([1, 3, 7, 14, 30, 90].map(|days: i32| {
        (days.to_string(), if days == 1 { "Past 1 day".into() } else { format!("Past {days} days") })
    }));
    rsx! {
        div { class: "w-40",
            Select {
                name: "Time",
                icon: Icon::Calendar,
                options,
                value: value().map(|days| days.to_string()).unwrap_or_default(),
                onchange: move |text: String| {
                    value.set(text.parse().ok());
                    onchange.call(());
                },
            }
        }
    }
}

/// A styled button that opens the system's file picker.
#[component]
pub fn FilePicker(
    label: String,
    accept: String,
    #[props(default)] busy: bool,
    /// Takes several files at once and reports them one by one.
    #[props(default)]
    multiple: bool,
    /// Looks like the other items of a menu.
    #[props(default)]
    in_menu: bool,
    onfile: EventHandler<(String, Vec<u8>)>,
) -> Element {
    let id = use_id();
    let look = if in_menu {
        "flex w-full px-2.5 py-1.5"
    } else {
        "inline-flex h-9 justify-center border border-line bg-surface px-4 font-medium hover:border-line-strong"
    };
    rsx! {
        label {
            r#for: "{id}",
            class: "items-center gap-2 rounded-md transition-colors hover:bg-raised focus-within:outline-2 focus-within:outline-accent {look}",
            if busy {
                super::Spinner {}
            } else {
                Glyph { icon: Icon::Upload }
            }
            "{label}"
            input {
                id: "{id}",
                r#type: "file",
                class: "sr-only",
                accept: "{accept}",
                multiple,
                disabled: busy,
                onchange: move |event| {
                    spawn(async move {
                        for file in event.files() {
                            if let Ok(bytes) = file.read_bytes().await {
                                onfile.call((file.name(), bytes.to_vec()));
                            }
                        }
                    });
                },
            }
        }
    }
}
