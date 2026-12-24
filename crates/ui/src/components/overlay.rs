//! Dialogs, menus and toasts.

use dioxus::prelude::*;

use super::{Button, Glyph, Icon, Look, use_id};
use crate::js;
use crate::state::{Tone, use_app};

/// A modal built on the browser's `<dialog>`, which traps focus and restores it.
#[component]
pub fn Dialog(
    title: String,
    onclose: EventHandler<()>,
    #[props(default)] wide: bool,
    children: Element,
) -> Element {
    let id = use_id();
    let width = if wide { "max-w-3xl" } else { "max-w-lg" };
    let own = id.clone();
    rsx! {
        dialog {
            id: "{id}",
            class: "max-h-[88dvh] w-[calc(100%-2rem)] overflow-y-auto rounded-xl border border-line bg-surface p-0 text-ink shadow-float backdrop:animate-in {width}",
            "aria-labelledby": "{id}-title",
            onmounted: move |_| js::tell("modal", [own.clone()]),
            oncancel: move |event| {
                event.prevent_default();
                onclose.call(());
            },
            header { class: "sticky top-0 z-10 flex items-center justify-between gap-4 border-b border-line bg-surface px-5 py-3",
                h2 { id: "{id}-title", class: "text-base", "{title}" }
                Button { look: Look::Quiet, small: true, icon: Icon::Close, label: "Close", onclick: move |_| onclose.call(()) }
            }
            div { class: "p-5", {children} }
        }
    }
}

/// A message that stays until its button is used, over everything else.
#[component]
pub fn Block(icon: Icon, title: String, children: Element) -> Element {
    let id = use_id();
    let own = id.clone();
    rsx! {
        dialog {
            id: "{id}",
            class: "w-[calc(100%-2rem)] max-w-md rounded-xl border border-line bg-surface p-6 text-center text-ink shadow-float backdrop:animate-in",
            "aria-labelledby": "{id}-title",
            "closedby": "none",
            onmounted: move |_| js::tell("modal", [own.clone()]),
            oncancel: move |event| event.prevent_default(),
            span { class: "mx-auto grid size-14 place-items-center rounded-full bg-warn-tint text-warn", Glyph { icon, size: 28 } }
            h2 { id: "{id}-title", class: "mt-4 text-lg", "{title}" }
            div { class: "mt-2 grid gap-5 text-soft", {children} }
        }
    }
}

/// Asks before something that cannot be undone.
#[component]
pub fn Confirm(
    title: String,
    text: String,
    action: String,
    #[props(default)] busy: bool,
    onconfirm: EventHandler<()>,
    onclose: EventHandler<()>,
) -> Element {
    rsx! {
        Dialog { title, onclose,
            p { class: "text-soft", "{text}" }
            div { class: "mt-6 flex justify-end gap-2",
                Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                Button { look: Look::Danger, busy, onclick: move |_| onconfirm.call(()), "{action}" }
            }
        }
    }
}

/// The menu around a component. Its own items close it by themselves.
#[derive(Clone, Copy)]
pub struct MenuOpen(Signal<bool>);

impl MenuOpen {
    pub fn close(mut self) {
        self.0.set(false);
    }
}

pub fn use_menu() -> MenuOpen {
    use_context()
}

/// A button that opens a list of actions.
#[component]
pub fn Menu(
    /// What the button shows.
    trigger: Element,
    label: String,
    #[props(default)] class: String,
    /// Opens above the button, for menus at the bottom of the screen.
    #[props(default)]
    up: bool,
    #[props(default)] left: bool,
    children: Element,
) -> Element {
    let mut open = use_signal(|| false);
    use_context_provider(|| MenuOpen(open));
    let side = if left { "left-0" } else { "right-0" };
    let edge = if up { "bottom-full mb-1" } else { "top-full mt-1" };
    rsx! {
        div {
            class: "relative",
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    open.set(false);
                }
            },
            button {
                r#type: "button",
                class: "inline-flex items-center gap-1.5 rounded-md transition-colors hover:bg-raised {class}",
                "aria-haspopup": "menu",
                "aria-expanded": open(),
                "aria-label": "{label}",
                onclick: move |event| {
                    event.stop_propagation();
                    event.prevent_default();
                    open.toggle();
                },
                {trigger}
            }
            if open() {
                // Catches the next click anywhere else.
                div { class: "fixed inset-0 z-30", onclick: move |event| { event.stop_propagation(); event.prevent_default(); open.set(false); } }
                div {
                    role: "menu",
                    class: "absolute z-40 max-h-80 min-w-48 overflow-y-auto rounded-lg border border-line bg-surface p-1 shadow-float animate-in {side} {edge}",
                    {children}
                }
            }
        }
    }
}

#[component]
pub fn MenuItem(
    #[props(default)] icon: Option<Icon>,
    #[props(default)] danger: bool,
    #[props(default)] selected: bool,
    onclick: EventHandler<()>,
    children: Element,
) -> Element {
    let menu = use_menu();
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            class: "flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors hover:bg-raised",
            class: if danger { "text-danger" },
            onclick: move |event| {
                event.stop_propagation();
                event.prevent_default();
                menu.close();
                onclick.call(());
            },
            if let Some(icon) = icon {
                Glyph { icon, class: if danger { "" } else { "text-soft" } }
            }
            span { class: "min-w-0 flex-1 truncate", {children} }
            if selected {
                Glyph { icon: Icon::Check, class: "text-accent" }
            }
        }
    }
}

#[component]
pub fn Toasts() -> Element {
    let mut toasts = use_app().toasts;
    // In an interview, the button that sends an answer is at the bottom right.
    let place =
        "right-4 bottom-4 [:root:has([data-answer])_&]:top-16 [:root:has([data-answer])_&]:bottom-auto";
    rsx! {
        div { class: "no-print pointer-events-none fixed z-50 grid w-[min(24rem,calc(100%-2rem))] gap-2 {place}", role: "status", "aria-live": "polite",
            for toast in toasts() {
                div { key: "{toast.id}", class: "pointer-events-auto flex items-start gap-3 rounded-lg border border-line bg-surface px-4 py-3 shadow-float animate-in",
                    if toast.tone == Tone::Good {
                        Glyph { icon: Icon::Check, class: "mt-0.5 text-good" }
                    } else {
                        Glyph { icon: Icon::Alert, class: "mt-0.5 text-danger" }
                    }
                    p { class: "min-w-0 flex-1 [overflow-wrap:anywhere]", "{toast.text}" }
                    button {
                        r#type: "button",
                        class: "text-soft hover:text-ink",
                        "aria-label": "Dismiss",
                        onclick: move |_| toasts.write().retain(|other| other.id != toast.id),
                        Glyph { icon: Icon::Close }
                    }
                }
            }
        }
    }
}
