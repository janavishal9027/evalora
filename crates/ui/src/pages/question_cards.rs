//! An interview's questions and assessment criteria as cards that are edited in place.

use std::collections::HashSet;

use dioxus::prelude::*;
use evalora_domain::api::{Criterion, InterviewInput, Page, Question, QuestionInput};
use evalora_domain::{QuestionKind, ValidationErrors};

use super::builder::{QuestionForm, errors_under, kind_icon, tidy_question};
use crate::api::with_query;
use crate::components::{
    Badge, Button, CodeBlock, Confirm, Dialog, Empty, Glyph, Icon, Look, SearchBox, Select, Shade, TextArea,
    TextInput, count,
};
use crate::state::{use_app, use_fetch};

const DASHED: &str = "flex h-8 w-full items-center justify-center gap-1.5 rounded-md border border-dashed \
    border-line text-xs font-medium transition-colors hover:border-line-strong hover:bg-raised";

/// Shown when the pointer or the keyboard is on the card, and always on touch screens.
const CARD_ACTIONS: &str = "flex shrink-0 flex-col gap-1 opacity-0 transition-opacity group-hover:opacity-100 \
    group-focus-within:opacity-100 pointer-coarse:opacity-100";

const fn kind_color(kind: QuestionKind) -> &'static str {
    match kind {
        QuestionKind::OpenEnded => "--kind:#3b82f6",
        QuestionKind::SingleChoice => "--kind:#f59e0b",
        QuestionKind::MultipleChoice => "--kind:#8b5cf6",
        QuestionKind::Coding => "--kind:#22a06b",
        QuestionKind::SystemDesign => "--kind:#f97316",
        QuestionKind::Whiteboard => "--kind:#ef6a4a",
        QuestionKind::Behavioral => "--kind:#10b981",
        QuestionKind::Scenario => "--kind:#06b6d4",
    }
}

#[component]
pub fn KindBadge(kind: QuestionKind) -> Element {
    rsx! {
        span {
            class: "kind inline-flex h-6 items-center gap-1 rounded-full border px-2.5 text-xs font-medium whitespace-nowrap",
            style: kind_color(kind),
            Glyph { icon: kind_icon(kind), size: 12 }
            "{kind.label()}"
        }
    }
}

/// What the person does with a question besides changing its text.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Done,
    Up,
    Down,
    Copy,
}

/// The questions of a draft. `onchange` runs after each finished change, never while typing.
#[component]
pub fn QuestionCards(
    draft: Signal<InterviewInput>,
    #[props(default)] errors: ValidationErrors,
    #[props(default)] readonly: bool,
    #[props(default)] onchange: EventHandler<()>,
) -> Element {
    let mut draft = draft;
    // The card being edited. One past the last is a new question.
    let mut open = use_signal(|| None::<usize>);
    let mut dragged = use_signal(|| None::<usize>);
    let mut target = use_signal(|| None::<usize>);
    let mut removing = use_signal(|| None::<usize>);
    let mut importing = use_signal(|| false);
    let questions = draft.read().questions.clone();
    let total = questions.len();
    let mut shift = move |from: usize, to: usize| {
        let mut value = draft.write();
        if from != to && from < value.questions.len() && to < value.questions.len() {
            let question = value.questions.remove(from);
            value.questions.insert(to, question);
            drop(value);
            open.set(None);
            onchange.call(());
        }
    };
    let mut finish = move |index: usize, question: QuestionInput, step: Step| {
        {
            let mut value = draft.write();
            match value.questions.get_mut(index) {
                Some(stored) => *stored = question.clone(),
                None => value.questions.push(question.clone()),
            }
            if step == Step::Copy {
                value.questions.insert(index + 1, QuestionInput { id: None, ..question });
            }
        }
        open.set(None);
        match step {
            Step::Up if index > 0 => shift(index, index - 1),
            Step::Down if index + 1 < total => shift(index, index + 1),
            _ => onchange.call(()),
        }
    };
    let own: HashSet<String> = questions.iter().map(|question| question.text.trim().to_owned()).collect();
    rsx! {
        if total == 0 && open().is_none() {
            Empty { icon: Icon::Interviews, title: "No questions yet", text: "Add your first question to get started." }
        }
        ol { class: "grid gap-1.5 empty:hidden",
            for (index , question) in questions.into_iter().enumerate() {
                li {
                    key: "{index}",
                    class: "group rounded-lg border p-3 transition-colors",
                    class: if errors.keys().any(|key| key.starts_with(&format!("questions[{index}]."))) { "border-danger" } else if target() == Some(index) && dragged() != Some(index) { "border-accent bg-tint" } else { "border-line hover:border-accent/40" },
                    class: if dragged() == Some(index) { "opacity-50" },
                    draggable: !readonly && open() != Some(index),
                    ondragstart: move |_| dragged.set(Some(index)),
                    ondragover: move |event| {
                        event.prevent_default();
                        if *target.peek() != Some(index) {
                            target.set(Some(index));
                        }
                    },
                    ondragend: move |_| {
                        dragged.set(None);
                        target.set(None);
                    },
                    ondrop: move |event| {
                        event.prevent_default();
                        target.set(None);
                        if let Some(from) = dragged.take() {
                            shift(from, index);
                        }
                    },
                    if open() == Some(index) {
                        QuestionEditor {
                            index,
                            last: index + 1 == total,
                            question,
                            errors: errors_under(&errors, &format!("questions[{index}].")),
                            onfinish: move |(question, step)| finish(index, question, step),
                            oncancel: move |()| open.set(None),
                            onremove: move |()| removing.set(Some(index)),
                        }
                    } else {
                        QuestionView {
                            index,
                            question,
                            readonly,
                            onedit: move |()| open.set(Some(index)),
                            onremove: move |()| removing.set(Some(index)),
                        }
                    }
                }
            }
        }
        if open() == Some(total) {
            div { class: "mt-1.5 rounded-lg border border-line p-3",
                QuestionEditor {
                    index: total,
                    last: true,
                    is_new: true,
                    question: QuestionInput::default(),
                    onfinish: move |(question, step)| finish(total, question, step),
                    oncancel: move |()| open.set(None),
                }
            }
        }
        if !readonly {
            div { class: "mt-3 flex gap-2",
                button { r#type: "button", class: DASHED, onclick: move |_| open.set(Some(total)),
                    Glyph { icon: Icon::Plus, size: 14 }
                    "Add New"
                }
                button { r#type: "button", class: DASHED, onclick: move |_| importing.set(true),
                    Glyph { icon: Icon::Copy, size: 14 }
                    "Import Existing"
                }
            }
        }
        if let Some(index) = removing() {
            Confirm {
                title: "Delete question?",
                text: "This will permanently remove this question. This action cannot be undone.",
                action: "Delete",
                onclose: move |()| removing.set(None),
                onconfirm: move |()| {
                    if index < draft.peek().questions.len() {
                        draft.write().questions.remove(index);
                    }
                    removing.set(None);
                    open.set(None);
                    onchange.call(());
                },
            }
        }
        if importing() {
            ImportQuestions {
                own,
                onclose: move |()| importing.set(false),
                onimport: move |questions: Vec<QuestionInput>| {
                    draft.write().questions.extend(questions);
                    importing.set(false);
                    onchange.call(());
                },
            }
        }
    }
}

#[component]
fn Number(index: usize) -> Element {
    rsx! {
        span { class: "grid size-6 shrink-0 place-items-center rounded-full bg-tint text-xs font-medium text-accent", "{index + 1}" }
    }
}

#[component]
fn QuestionView(
    index: usize,
    question: QuestionInput,
    readonly: bool,
    onedit: EventHandler<()>,
    onremove: EventHandler<()>,
) -> Element {
    let hidden = question.options.len().saturating_sub(4);
    let is_code = question.kind == QuestionKind::Coding && !question.starter_code.trim().is_empty();
    rsx! {
        div { class: "flex gap-3",
            if !readonly {
                span { class: "mt-1 cursor-grab text-soft/50 transition-colors group-hover:text-soft active:cursor-grabbing pointer-coarse:hidden", title: "Drag to reorder",
                    Glyph { icon: Icon::Grip }
                }
            }
            Number { index }
            // The pencil does the same for the keyboard and screen readers.
            div { class: if readonly { "min-w-0 flex-1" } else { "min-w-0 flex-1 cursor-pointer" }, onclick: move |_| if !readonly { onedit.call(()) },
                p { class: "text-base leading-snug font-medium [overflow-wrap:anywhere]", "{question.text}" }
                if !question.description.is_empty() {
                    p { class: "prose-text mt-1 text-soft", "{question.description}" }
                }
                if question.kind.is_choice() {
                    div { class: "mt-1.5 flex flex-wrap items-center gap-1",
                        for (position , option) in question.options.iter().take(4).enumerate() {
                            span { key: "{position}", class: "kind rounded px-1.5 py-0.5 text-xs [overflow-wrap:anywhere]", style: kind_color(question.kind), "{option.label}" }
                        }
                        if hidden > 0 {
                            span { class: "text-xs text-soft", "+{hidden} more" }
                        }
                    }
                }
                if is_code {
                    div { class: "mt-2",
                        CodeBlock { code: question.starter_code.clone(), language: question.starter_language.clone() }
                    }
                }
                div { class: "mt-2 flex flex-wrap items-center gap-2",
                    KindBadge { kind: question.kind }
                    Badge { shade: Shade::Outline, if question.is_required { "Required" } else { "Optional" } }
                }
            }
            if !readonly {
                CardActions { what: "question {index + 1}", onedit, onremove }
            }
        }
    }
}

/// The pencil and the bin at the right of a card.
#[component]
fn CardActions(what: String, onedit: EventHandler<()>, onremove: EventHandler<()>) -> Element {
    rsx! {
        div { class: CARD_ACTIONS,
            button {
                r#type: "button",
                class: "rounded p-1 text-soft transition-colors hover:text-ink",
                title: "Edit",
                "aria-label": "Edit {what}",
                onclick: move |_| onedit.call(()),
                Glyph { icon: Icon::Edit, size: 13 }
            }
            button {
                r#type: "button",
                class: "rounded p-1 text-soft transition-colors hover:text-danger",
                title: "Delete",
                "aria-label": "Delete {what}",
                onclick: move |_| onremove.call(()),
                Glyph { icon: Icon::Trash, size: 13 }
            }
        }
    }
}

/// Edits a copy, so that Cancel leaves the question as it was.
#[component]
fn QuestionEditor(
    index: usize,
    last: bool,
    question: QuestionInput,
    #[props(default)] errors: ValidationErrors,
    #[props(default)] is_new: bool,
    onfinish: EventHandler<(QuestionInput, Step)>,
    oncancel: EventHandler<()>,
    #[props(default)] onremove: EventHandler<()>,
) -> Element {
    let mut local = use_signal(|| question);
    let mut problems = use_signal(|| errors);
    let mut finish = move |step: Step| {
        let mut question = local.peek().clone();
        tidy_question(&mut question);
        match question.validate() {
            Ok(()) => onfinish.call((question, step)),
            Err(errors) => problems.set(errors),
        }
    };
    rsx! {
        div { class: "flex items-start gap-3",
            Number { index }
            div { class: "min-w-0 flex-1",
                QuestionForm {
                    question: local(),
                    errors: problems(),
                    onchange: move |question: QuestionInput| {
                        // A problem goes away as soon as it is fixed.
                        if !problems.peek().is_empty() {
                            problems.set(question.validate().err().unwrap_or_default());
                        }
                        local.set(question);
                    },
                }
            }
        }
        div { class: "mt-4 flex flex-wrap items-center gap-2",
            if !is_new {
                Button { look: Look::Quiet, small: true, icon: Icon::Up, label: "Move up", disabled: index == 0, onclick: move |_| finish(Step::Up) }
                Button { look: Look::Quiet, small: true, icon: Icon::Down, label: "Move down", disabled: last, onclick: move |_| finish(Step::Down) }
                Button { look: Look::Quiet, small: true, icon: Icon::Copy, label: "Duplicate", onclick: move |_| finish(Step::Copy) }
            }
            div { class: "ml-auto flex flex-wrap gap-2",
                if !is_new {
                    Button { look: Look::Danger, small: true, icon: Icon::Trash, onclick: move |_| onremove.call(()), "Delete" }
                }
                Button { look: Look::Secondary, small: true, icon: Icon::Close, onclick: move |_| oncancel.call(()), "Cancel" }
                Button { small: true, icon: Icon::Check, onclick: move |_| finish(Step::Done), "Done" }
            }
        }
    }
}

/// Copies questions from the library and from other interviews.
#[component]
fn ImportQuestions(
    /// The texts this interview already has.
    own: HashSet<String>,
    onclose: EventHandler<()>,
    onimport: EventHandler<Vec<QuestionInput>>,
) -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    // The questions themselves, because a later search no longer lists them.
    let mut picked = use_signal(Vec::<QuestionInput>::new);
    let page = use_fetch::<Page<Question>>(move || {
        with_query(&format!("/orgs/{}/questions", app.org()), &[("search", &search.read()), ("limit", "50")])
    });
    let chosen = picked.read().len();
    rsx! {
        Dialog { title: "Import Existing Questions", wide: true, onclose,
            p { class: "mb-4 text-soft", "Select questions from your other interviews to add to this one." }
            SearchBox { placeholder: "Search questions...", onsearch: move |text| search.set(text) }
            div { class: "mt-3 max-h-[50dvh] min-h-40 overflow-y-auto rounded-lg border border-line",
                {page.view(move |list| {
                    let mut seen = own.clone();
                    let items: Vec<Question> = list.items.into_iter()
                        .filter(|question| seen.insert(question.content.text.trim().to_owned()))
                        .collect();
                    rsx! {
                        if items.is_empty() {
                            p { class: "py-14 text-center text-soft",
                                if search.read().is_empty() { "No questions available to import." } else { "No questions match your search." }
                            }
                        }
                        ul { class: "divide-y divide-line",
                            for question in items {
                                li { key: "{question.id()}",
                                    label { class: "flex cursor-pointer items-start gap-3 px-3 py-2.5 transition-colors hover:bg-raised",
                                        input {
                                            r#type: "checkbox",
                                            class: "mt-1 size-4 shrink-0 accent-(--accent)",
                                            checked: picked.read().iter().any(|other| other.id == question.content.id),
                                            onchange: {
                                                let content = question.content.clone();
                                                move |event: FormEvent| {
                                                    let mut picked = picked.write();
                                                    picked.retain(|other| other.id != content.id);
                                                    if event.checked() {
                                                        picked.push(content.clone());
                                                    }
                                                }
                                            },
                                        }
                                        span { class: "min-w-0 flex-1",
                                            span { class: "block leading-snug font-medium [overflow-wrap:anywhere]", "{question.content.text}" }
                                            span { class: "mt-1.5 flex flex-wrap items-center gap-2",
                                                KindBadge { kind: question.content.kind }
                                                span { class: "text-xs text-soft", {question.interview_title.clone().unwrap_or_else(|| "Question library".into())} }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                })}
            }
            div { class: "mt-5 flex justify-end gap-2",
                Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                Button {
                    icon: Icon::Copy,
                    disabled: chosen == 0,
                    onclick: move |_| {
                        // Copies, so editing them leaves the originals as they are.
                        let copies: Vec<_> = picked.take().into_iter().map(|question| QuestionInput { id: None, ..question }).collect();
                        app.done(format!("{} imported", count(copies.len() as i64, "question")));
                        onimport.call(copies);
                    },
                    if chosen == 0 { "Import" } else { "Import ({chosen})" }
                }
            }
        }
    }
}

/// What the report scores besides the answers. `onchange` runs after each finished change.
#[component]
pub fn CriteriaCards(
    draft: Signal<InterviewInput>,
    #[props(default)] errors: ValidationErrors,
    #[props(default)] readonly: bool,
    #[props(default)] onchange: EventHandler<()>,
) -> Element {
    let mut draft = draft;
    // The row being edited. One past the last is a new criterion.
    let mut open = use_signal(|| None::<usize>);
    let mut removing = use_signal(|| None::<usize>);
    let criteria = draft.read().criteria.clone();
    let total = criteria.len();
    let mut finish = move |index: usize, criterion: Criterion| {
        {
            let mut value = draft.write();
            match value.criteria.get_mut(index) {
                Some(stored) => *stored = criterion,
                None => value.criteria.push(criterion),
            }
        }
        open.set(None);
        onchange.call(());
    };
    rsx! {
        if total == 0 && open().is_none() {
            p { class: "py-2 text-soft", "No assessment criteria defined. Add criteria to evaluate participants." }
        }
        ul { class: "grid gap-1.5 empty:hidden",
            for (index , criterion) in criteria.into_iter().enumerate() {
                li {
                    key: "{index}",
                    class: "group rounded-md border px-3 py-2 transition-colors",
                    class: if errors.keys().any(|key| key.starts_with(&format!("criteria[{index}]."))) { "border-danger" } else { "border-line hover:border-accent/40" },
                    if open() == Some(index) {
                        CriterionEditor {
                            criterion,
                            onfinish: move |criterion| finish(index, criterion),
                            oncancel: move |()| open.set(None),
                            onremove: move |()| removing.set(Some(index)),
                        }
                    } else {
                        div { class: "flex items-start gap-2",
                            div { class: if readonly { "min-w-0 flex-1" } else { "min-w-0 flex-1 cursor-pointer" }, onclick: move |_| if !readonly { open.set(Some(index)) },
                                p { class: "font-medium [overflow-wrap:anywhere]",
                                    "{criterion.name}"
                                    if criterion.weight > 1 {
                                        span { class: "ml-2 text-xs font-normal text-soft", "counts {criterion.weight}×" }
                                    }
                                }
                                if !criterion.description.is_empty() {
                                    p { class: "text-xs text-soft [overflow-wrap:anywhere]", "{criterion.description}" }
                                }
                            }
                            if !readonly {
                                CardActions { what: "criterion {index + 1}", onedit: move |()| open.set(Some(index)), onremove: move |()| removing.set(Some(index)) }
                            }
                        }
                    }
                }
            }
        }
        if open() == Some(total) {
            div { class: "mt-1.5 rounded-md border border-line px-3 py-2",
                CriterionEditor {
                    criterion: Criterion { name: String::new(), description: String::new(), weight: 1 },
                    is_new: true,
                    onfinish: move |criterion| finish(total, criterion),
                    oncancel: move |()| open.set(None),
                }
            }
        }
        if !readonly {
            button { r#type: "button", class: "mt-3 {DASHED}", onclick: move |_| open.set(Some(total)),
                Glyph { icon: Icon::Plus, size: 14 }
                "Add Criterion"
            }
        }
        if let Some(index) = removing() {
            Confirm {
                title: "Delete criterion?",
                text: "This will permanently remove this assessment criterion. This action cannot be undone.",
                action: "Delete",
                onclose: move |()| removing.set(None),
                onconfirm: move |()| {
                    if index < draft.peek().criteria.len() {
                        draft.write().criteria.remove(index);
                    }
                    removing.set(None);
                    open.set(None);
                    onchange.call(());
                },
            }
        }
    }
}

#[component]
fn CriterionEditor(
    criterion: Criterion,
    #[props(default)] is_new: bool,
    onfinish: EventHandler<Criterion>,
    oncancel: EventHandler<()>,
    #[props(default)] onremove: EventHandler<()>,
) -> Element {
    let mut local = use_signal(|| criterion);
    let mut problem = use_signal(|| None::<String>);
    let weights = (1..=10)
        .map(|weight| {
            (weight.to_string(), if weight == 1 { "Counts once".into() } else { format!("Counts {weight}×") })
        })
        .collect::<Vec<_>>();
    let value = local();
    rsx! {
        div { class: "grid gap-2",
            div { class: "flex flex-wrap items-start gap-2",
                div { class: "min-w-48 flex-1", TextInput { name: "Name of the criterion", placeholder: "Criterion name...", error: problem(), value: value.name, oninput: move |text| { problem.set(None); local.write().name = text; } } }
                div { class: "w-36", Select { name: "Weight in the score", value: value.weight.to_string(), options: weights, onchange: move |text: String| local.write().weight = text.parse().unwrap_or(1) } }
            }
            TextArea { name: "What the criterion measures", rows: 2, placeholder: "What this criterion measures...", value: value.description, oninput: move |text| local.write().description = text }
            div { class: "flex flex-wrap justify-end gap-2",
                if !is_new {
                    Button { look: Look::Danger, small: true, icon: Icon::Trash, onclick: move |_| onremove.call(()), "Delete" }
                }
                Button { look: Look::Secondary, small: true, icon: Icon::Close, onclick: move |_| oncancel.call(()), "Cancel" }
                Button {
                    small: true,
                    icon: Icon::Check,
                    onclick: move |_| {
                        let criterion = local.peek().clone();
                        if criterion.name.trim().is_empty() {
                            return problem.set(Some("Give it a name.".into()));
                        }
                        onfinish.call(criterion);
                    },
                    "Done"
                }
            }
        }
    }
}
