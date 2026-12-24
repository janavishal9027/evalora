//! Buttons, cards, badges and the states every list has.

use chrono::{DateTime, Local, Utc};
use dioxus::prelude::*;
use evalora_domain::{
    Decision, Difficulty, InterviewStatus, InvitationStatus, Recommendation, ReportStatus, SessionStatus,
};

use super::{Glyph, Icon};
use crate::route::Route;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    Primary,
    Secondary,
    Quiet,
    Danger,
    /// The accent colour as a border, for the second most important action.
    Outline,
}

impl Look {
    const fn class(self) -> &'static str {
        match self {
            Self::Primary => "bg-accent text-on-accent hover:bg-accent-strong",
            Self::Secondary => {
                "border border-line bg-surface text-ink hover:border-line-strong hover:bg-raised"
            }
            Self::Quiet => "text-soft hover:bg-raised hover:text-ink",
            Self::Outline => "border border-accent text-accent hover:bg-tint",
            Self::Danger => "border border-danger/40 bg-danger-tint text-danger hover:border-danger",
        }
    }
}

const BUTTON: &str = "inline-flex items-center justify-center gap-2 rounded-md font-medium \
    transition-colors disabled:opacity-50 select-none whitespace-nowrap";

fn button_size(small: bool, icon_only: bool) -> &'static str {
    match (small, icon_only) {
        (false, false) => "h-9 px-4",
        (true, false) => "h-8 px-3 text-xs",
        (false, true) => "size-9",
        (true, true) => "size-8",
    }
}

#[component]
pub fn Button(
    #[props(default)] look: Look,
    #[props(default)] icon: Option<Icon>,
    #[props(default)] small: bool,
    #[props(default)] busy: bool,
    #[props(default)] disabled: bool,
    /// Submits the surrounding form.
    #[props(default)]
    submit: bool,
    /// Needed when the button shows only an icon.
    #[props(default)]
    label: Option<String>,
    #[props(default)] onclick: EventHandler<MouseEvent>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let size = button_size(small, label.is_some());
    rsx! {
        button {
            class: "{BUTTON} {size} {look.class()} {class}",
            r#type: if submit { "submit" } else { "button" },
            disabled: disabled || busy,
            "aria-busy": busy,
            "aria-label": label.clone(),
            title: label,
            onclick: move |event| onclick.call(event),
            if busy {
                Spinner {}
            } else if let Some(icon) = icon {
                Glyph { icon }
            }
            {children}
        }
    }
}

#[component]
pub fn LinkButton(
    to: Route,
    #[props(default)] look: Look,
    #[props(default)] icon: Option<Icon>,
    #[props(default)] small: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        Link { to, class: "{BUTTON} {button_size(small, false)} {look.class()} {class}",
            if let Some(icon) = icon {
                Glyph { icon }
            }
            {children}
        }
    }
}

#[component]
pub fn Spinner() -> Element {
    rsx! {
        span {
            class: "size-4 shrink-0 animate-spin rounded-full border-2 border-current border-r-transparent",
            role: "status",
            "aria-label": "Loading",
        }
    }
}

#[component]
pub fn Card(
    #[props(default)] title: String,
    #[props(default)] text: String,
    #[props(default)] class: String,
    #[props(default = VNode::empty())] actions: Element,
    children: Element,
) -> Element {
    rsx! {
        section { class: "rounded-lg border border-line bg-surface p-5 {class}",
            if !title.is_empty() {
                div { class: "mb-4 flex items-start justify-between gap-4",
                    div {
                        h2 { class: "text-base", "{title}" }
                        if !text.is_empty() {
                            p { class: "mt-1 text-soft", "{text}" }
                        }
                    }
                    {actions}
                }
            }
            {children}
        }
    }
}

/// The heading of a part of a card or page, usually with a number.
#[component]
pub fn SectionTitle(icon: Icon, children: Element) -> Element {
    rsx! {
        h3 { class: "mb-3 flex items-center gap-1.5 font-sans font-medium tracking-normal",
            Glyph { icon }
            {children}
        }
    }
}

#[component]
pub fn PageHeader(
    title: String,
    #[props(default)] text: String,
    /// Shown under the title.
    #[props(default = VNode::empty())]
    badges: Element,
    children: Element,
) -> Element {
    rsx! {
        document::Title { "{title} · Evalora" }
        header { class: "mb-6 flex flex-wrap items-start justify-between gap-4",
            div { class: "min-w-0",
                h1 { class: "text-2xl [overflow-wrap:anywhere]", "{title}" }
                if !text.is_empty() {
                    p { class: "mt-1 max-w-2xl text-soft", "{text}" }
                }
                div { class: "mt-2 flex flex-wrap gap-1.5 empty:hidden", {badges} }
            }
            div { class: "no-print flex flex-wrap items-center gap-2", {children} }
        }
    }
}

#[component]
pub fn StatCard(icon: Icon, label: String, value: String, #[props(default)] note: String) -> Element {
    rsx! {
        div { class: "flex items-center gap-4 rounded-lg border border-line bg-surface p-5",
            span { class: "grid size-11 shrink-0 place-items-center rounded-lg bg-tint text-accent",
                Glyph { icon, size: 20 }
            }
            div { class: "min-w-0",
                p { class: "text-soft", "{label}" }
                p { class: "font-display text-2xl leading-tight font-semibold", "{value}" }
                if !note.is_empty() {
                    p { class: "text-xs text-soft", "{note}" }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Shade {
    #[default]
    Plain,
    Accent,
    Good,
    Warn,
    Bad,
    /// Only a border, for facts that need no emphasis.
    Outline,
    /// Filled with the accent colour, for what is switched on.
    Solid,
}

#[component]
pub fn Badge(
    #[props(default)] shade: Shade,
    #[props(default)] icon: Option<Icon>,
    children: Element,
) -> Element {
    let class = match shade {
        Shade::Plain => "border-line bg-raised text-ink",
        Shade::Accent => "border-accent/30 bg-tint text-accent",
        Shade::Good => "border-good/30 bg-good-tint text-good",
        Shade::Warn => "border-warn/30 bg-warn-tint text-warn",
        Shade::Bad => "border-danger/30 bg-danger-tint text-danger",
        Shade::Outline => "border-line text-ink",
        Shade::Solid => "border-accent bg-accent text-on-accent",
    };
    rsx! {
        span { class: "inline-flex h-6 items-center gap-1 rounded-full border px-2.5 text-xs font-medium whitespace-nowrap {class}",
            if let Some(icon) = icon {
                Glyph { icon, size: 12 }
            }
            {children}
        }
    }
}

/// Colors for the states that appear in several lists.
pub trait Shaded {
    fn shade(self) -> Shade;
}

impl Shaded for InterviewStatus {
    fn shade(self) -> Shade {
        match self {
            Self::Draft => Shade::Warn,
            Self::Published => Shade::Good,
            Self::Archived => Shade::Plain,
        }
    }
}

impl Shaded for SessionStatus {
    fn shade(self) -> Shade {
        match self {
            Self::InProgress => Shade::Accent,
            Self::Completed => Shade::Good,
            Self::Abandoned => Shade::Warn,
        }
    }
}

impl Shaded for InvitationStatus {
    fn shade(self) -> Shade {
        match self {
            Self::Invited | Self::NotStarted => Shade::Plain,
            Self::InProgress => Shade::Accent,
            Self::Completed | Self::Reviewed => Shade::Good,
            Self::Rejected => Shade::Bad,
        }
    }
}

impl Shaded for ReportStatus {
    fn shade(self) -> Shade {
        match self {
            Self::Pending | Self::Running => Shade::Accent,
            Self::Ready => Shade::Good,
            Self::Failed => Shade::Warn,
        }
    }
}

impl Shaded for Decision {
    fn shade(self) -> Shade {
        match self {
            Self::Advance => Shade::Good,
            Self::Hold => Shade::Warn,
            Self::Reject => Shade::Bad,
        }
    }
}

impl Shaded for Recommendation {
    fn shade(self) -> Shade {
        match self {
            Self::StrongYes | Self::Yes => Shade::Good,
            Self::Mixed => Shade::Warn,
            Self::No => Shade::Bad,
        }
    }
}

impl Shaded for Difficulty {
    fn shade(self) -> Shade {
        match self {
            Self::Easy => Shade::Good,
            Self::Medium => Shade::Plain,
            Self::Hard => Shade::Accent,
        }
    }
}

/// Used for "nothing here yet" and for "this went wrong".
#[component]
pub fn Empty(icon: Icon, title: String, #[props(default)] text: String, children: Element) -> Element {
    rsx! {
        div { class: "flex flex-col items-center rounded-lg border border-dashed border-line px-6 py-14 text-center",
            span { class: "mb-4 grid size-12 place-items-center rounded-full bg-raised text-soft",
                Glyph { icon, size: 22 }
            }
            h2 { class: "text-base", "{title}" }
            if !text.is_empty() {
                p { class: "mt-1 max-w-md text-soft", "{text}" }
            }
            div { class: "mt-5 flex flex-wrap justify-center gap-2 empty:hidden", {children} }
        }
    }
}

#[component]
pub fn Skeleton(#[props(default = 4)] rows: usize) -> Element {
    rsx! {
        div { class: "grid gap-3", role: "status", "aria-label": "Loading",
            for index in 0..rows {
                div { key: "{index}", class: "h-16 animate-shimmer rounded-lg bg-raised" }
            }
        }
    }
}

/// A message inside a page, next to what it is about.
#[component]
pub fn Notice(
    #[props(default)] shade: Shade,
    #[props(default)] icon: Option<Icon>,
    children: Element,
) -> Element {
    let (class, usual) = match shade {
        Shade::Plain => ("border-line bg-raised", Icon::Info),
        Shade::Accent => ("border-accent/30 bg-tint", Icon::Info),
        Shade::Good => ("border-good/30 bg-good-tint", Icon::Check),
        Shade::Warn => ("border-warn/30 bg-warn-tint", Icon::Alert),
        Shade::Bad => ("border-danger/40 bg-danger-tint", Icon::Alert),
        Shade::Outline | Shade::Solid => ("border-line", Icon::Info),
    };
    rsx! {
        div {
            class: "flex items-start gap-3 rounded-lg border px-4 py-3 {class}",
            role: if shade == Shade::Bad { "alert" } else { "note" },
            Glyph { icon: icon.unwrap_or(usual), class: "mt-0.5" }
            div { class: "min-w-0 flex-1 [overflow-wrap:anywhere]", {children} }
        }
    }
}

/// Shows an action's failure where the action is.
#[component]
pub fn Problem(message: Option<String>) -> Element {
    rsx! {
        if let Some(message) = message {
            Notice { shade: Shade::Bad, "{message}" }
        }
    }
}

#[component]
pub fn Avatar(name: String, #[props(default)] large: bool) -> Element {
    let initials: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let size = if large { "size-14 text-lg" } else { "size-8 text-xs" };
    rsx! {
        span { class: "grid shrink-0 place-items-center rounded-full bg-raised font-semibold text-ink {size}", "aria-hidden": "true", "{initials}" }
    }
}

#[derive(Clone, PartialEq)]
pub struct Tab {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: Icon,
}

pub const fn tab(id: &'static str, label: &'static str, icon: Icon) -> Tab {
    Tab { id, label, icon }
}

#[component]
pub fn Tabs(
    tabs: Vec<Tab>,
    selected: String,
    onselect: EventHandler<&'static str>,
    /// Shares the whole width between the tabs.
    #[props(default)]
    wide: bool,
) -> Element {
    let (all, each) = if wide { ("w-full", "flex-1 justify-center") } else { ("w-fit", "") };
    rsx! {
        div { class: "no-print mb-6 flex max-w-full gap-1 overflow-x-auto rounded-lg bg-raised p-1 [scrollbar-width:none] {all}", role: "tablist",
            for tab in tabs {
                button {
                    key: "{tab.id}",
                    r#type: "button",
                    role: "tab",
                    "aria-selected": tab.id == selected,
                    class: "inline-flex h-8 items-center gap-2 rounded-md px-3 font-medium whitespace-nowrap text-soft transition-colors hover:text-ink aria-selected:bg-surface aria-selected:text-ink aria-selected:shadow-sm {each}",
                    onclick: move |_| onselect.call(tab.id),
                    Glyph { icon: tab.icon }
                    "{tab.label}"
                }
            }
        }
    }
}

pub const PAGE: i64 = 20;

/// Previous and next for lists of [`PAGE`] items.
#[component]
pub fn Pager(offset: Signal<i64>, total: i64) -> Element {
    let start = offset();
    if total <= PAGE && start == 0 {
        return rsx! {};
    }
    rsx! {
        nav { class: "mt-4 flex items-center justify-between text-soft", "aria-label": "Pages",
            span { "{(start + 1).min(total)}–{(start + PAGE).min(total)} of {total}" }
            div { class: "flex gap-2",
                Button { look: Look::Secondary, small: true, icon: Icon::ChevronLeft, disabled: start == 0, onclick: move |_| offset.set((start - PAGE).max(0)), "Previous" }
                Button { look: Look::Secondary, small: true, icon: Icon::ChevronRight, disabled: start + PAGE >= total, onclick: move |_| offset.set(start + PAGE), "Next" }
            }
        }
    }
}

/// A score out of ten. No score is shown as a dash, never as zero.
#[component]
pub fn ScoreRing(
    score: Option<f64>,
    #[props(default = 88)] size: u32,
    #[props(default)] label: String,
) -> Element {
    let share = score.unwrap_or(0.0).clamp(0.0, 10.0) / 10.0 * 100.0;
    let color = match score {
        Some(score) if score >= 7.0 => "text-good",
        Some(score) if score >= 4.0 => "text-warn",
        Some(_) => "text-danger",
        None => "text-soft",
    };
    rsx! {
        div { class: "flex flex-col items-center gap-1",
            div { class: "relative grid place-items-center {color}", style: "width:{size}px;height:{size}px",
                svg { class: "absolute inset-0 -rotate-90", view_box: "0 0 36 36", "aria-hidden": "true",
                    circle { cx: "18", cy: "18", r: "15.9", fill: "none", stroke: "var(--raised)", stroke_width: "3" }
                    if score.is_some() {
                        circle {
                            cx: "18", cy: "18", r: "15.9", fill: "none", stroke: "currentColor", stroke_width: "3",
                            stroke_linecap: "round", stroke_dasharray: "{share} 100", path_length: "100",
                        }
                    }
                }
                span { class: "font-display text-xl font-semibold text-ink", {score_text(score)} }
            }
            if !label.is_empty() {
                span { class: "text-xs text-soft", "{label}" }
            }
        }
    }
}

pub fn score_text(score: Option<f64>) -> String {
    score.map_or_else(|| "–".into(), |score| format!("{score:.1}"))
}

/// "1 question", "2 questions".
pub fn count(number: i64, noun: &str) -> String {
    if number == 1 { format!("1 {noun}") } else { format!("{number} {noun}s") }
}

pub fn duration(seconds: i64) -> String {
    match seconds {
        ..=0 => "0m".into(),
        1..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", (seconds + 30) / 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// Starts its content again, with nothing kept from before, when `on` changes: another person,
/// question or link. Dioxus compares keys only between the items of a list, so a key on a single
/// component would keep the old one's text and data.
#[component]
pub fn Fresh(on: String, children: Element) -> Element {
    rsx! {
        for on in [on] {
            Fragment { key: "{on}", {children.clone()} }
        }
    }
}

pub fn date(time: DateTime<Utc>) -> String {
    time.with_timezone(&Local).format("%b %-d, %Y").to_string()
}

pub fn date_time(time: DateTime<Utc>) -> String {
    time.with_timezone(&Local).format("%b %-d, %Y, %H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders twice for one subject and once for the next. Returns what was shown each time.
    fn shown(app: fn() -> Element) -> Vec<usize> {
        SHOWN.take();
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        for _ in 0..2 {
            dom.mark_dirty(ScopeId::APP);
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
        SHOWN.take()
    }

    thread_local! {
        static SHOWN: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    #[component]
    fn Kept(render: usize) -> Element {
        let first = use_hook(|| render);
        SHOWN.with_borrow_mut(|shown| shown.push(first));
        rsx! {}
    }

    #[test]
    fn a_changed_subject_starts_the_content_again() {
        fn fresh() -> Element {
            let render = dioxus::core::generation();
            rsx! { Fresh { on: "{render / 2}", Kept { render } } }
        }
        assert_eq!(shown(fresh), [0, 0, 2]);
    }

    /// The reason for `Fresh`. If this fails, Dioxus has changed and `Fresh` may not be needed.
    #[test]
    fn a_key_alone_keeps_the_old_content() {
        fn keyed() -> Element {
            let render = dioxus::core::generation();
            rsx! { Kept { key: "{render / 2}", render } }
        }
        assert_eq!(shown(keyed), [0, 0, 0]);
    }

    #[test]
    fn text_forms() {
        assert_eq!((count(1, "question"), count(0, "question")), ("1 question".into(), "0 questions".into()));
        assert_eq!([0, 45, 360, 3_720].map(duration), ["0m", "45s", "6m", "1h 2m"]);
        assert_eq!((score_text(None), score_text(Some(7.0))), ("–".into(), "7.0".into()));
    }
}
