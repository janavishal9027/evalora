//! The answer bank: a person's own prepared answers.

use dioxus::prelude::*;
use evalora_domain::api::{AnswerBankInput, DraftAnswer, Page, SavedAnswer, SuggestedAnswer};

use crate::api::{Failure, with_query};
use crate::components::{
    Badge, Button, Confirm, Dialog, Empty, Icon, Look, Notice, PAGE, PageHeader, Pager, Problem, SearchBox,
    Shade, TagInput, TextArea, TextInput, date,
};
use crate::state::{use_action, use_app, use_fetch};

#[component]
pub fn AnswerBank() -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let mut category = use_signal(String::new);
    let mut offset = use_signal(|| 0_i64);
    let mut editing = use_signal(|| None::<Option<SavedAnswer>>);
    let mut deleting = use_signal(|| None::<SavedAnswer>);
    let action = use_action();
    let page = use_fetch::<Page<SavedAnswer>>(move || {
        with_query(
            "/answer-bank",
            &[
                ("search", &search.read()),
                ("category", &category.read()),
                ("limit", &PAGE.to_string()),
                ("offset", &offset().to_string()),
            ],
        )
    });
    rsx! {
        PageHeader { title: "Answer Bank", text: "Your best answers, ready to reuse while you practise. Only you can see them.",
            Button { icon: Icon::Plus, onclick: move |_| editing.set(Some(None)), "New answer" }
        }
        div { class: "mb-5 flex flex-wrap items-center gap-2",
            SearchBox { placeholder: "Search questions, answers and skills", onsearch: move |text| { search.set(text); offset.set(0); } }
            if !category.read().is_empty() {
                Button { look: Look::Secondary, icon: Icon::Close, onclick: move |_| category.set(String::new()), "{category}" }
            }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() {
                Empty { icon: Icon::Bank, title: "No saved answers", text: "Write one, let AI draft one, or save a good answer while you practise." }
            }
            ul { class: "grid gap-4 lg:grid-cols-2",
                for answer in list.items {
                    li { key: "{answer.id}", class: "flex flex-col rounded-lg border border-line bg-surface p-5",
                        p { class: "font-medium [overflow-wrap:anywhere]", "{answer.question_text}" }
                        p { class: "prose-text mt-2 line-clamp-6 text-soft", "{answer.answer_text}" }
                        div { class: "mt-auto flex flex-wrap items-center gap-1.5 pt-4",
                            if !answer.category.is_empty() {
                                button {
                                    r#type: "button",
                                    title: "Show only this category",
                                    onclick: { let name = answer.category.clone(); move |_| { category.set(name.clone()); offset.set(0); } },
                                    Badge { shade: Shade::Accent, "{answer.category}" }
                                }
                            }
                            for skill in answer.skills.clone() {
                                Badge { key: "{skill}", "{skill}" }
                            }
                            span { class: "ml-auto text-xs text-soft", {date(answer.updated_at)} }
                            Button { look: Look::Quiet, small: true, icon: Icon::Copy, label: "Copy answer", onclick: { let text = answer.answer_text.clone(); move |_| app.copy(text.clone(), "Answer") } }
                            Button { look: Look::Quiet, small: true, icon: Icon::Edit, label: "Edit answer", onclick: { let answer = answer.clone(); move |_| editing.set(Some(Some(answer.clone()))) } }
                            Button { look: Look::Quiet, small: true, icon: Icon::Trash, label: "Delete answer", onclick: { let answer = answer.clone(); move |_| deleting.set(Some(answer.clone())) } }
                        }
                    }
                }
            }
            Pager { offset, total: list.total }
        })}
        if let Some(answer) = editing() {
            AnswerDialog { answer, onclose: move |()| editing.set(None), onsave: move |()| page.reload() }
        }
        if let Some(answer) = deleting() {
            Confirm {
                title: "Delete this answer?",
                text: "“{answer.question_text}”",
                action: "Delete answer",
                busy: (action.busy)(),
                onclose: move |()| deleting.set(None),
                onconfirm: move |()| action.run(async move {
                    match app.api.delete(&format!("/answer-bank/{}", answer.id)).await {
                        Ok(()) => { deleting.set(None); page.reload(); }
                        Err(failure) => app.fail(&failure),
                    }
                    Ok(())
                }),
            }
        }
    }
}

#[component]
fn AnswerDialog(answer: Option<SavedAnswer>, onclose: EventHandler<()>, onsave: EventHandler<()>) -> Element {
    let app = use_app();
    let saving = use_action();
    let drafting = use_action();
    let id = answer.as_ref().map(|answer| answer.id);
    let mut verify = use_signal(Vec::<String>::new);
    let mut form = use_signal(|| {
        answer.map_or_else(AnswerBankInput::default, |answer| AnswerBankInput {
            question_text: answer.question_text,
            answer_text: answer.answer_text,
            category: answer.category,
            skills: answer.skills,
            source_attempt_id: None,
        })
    });
    let value = form();
    rsx! {
        Dialog { title: if id.is_some() { "Edit answer" } else { "New answer" }, wide: true, onclose,
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    let input = form.peek().clone();
                    if let Err(fields) = input.validate() {
                        return saving.reject(Failure::invalid(fields));
                    }
                    saving.run(async move {
                        match id {
                            Some(id) => app.api.put::<SavedAnswer>(&format!("/answer-bank/{id}"), &input).await?,
                            None => app.api.post::<SavedAnswer>("/answer-bank", &input).await?,
                        };
                        app.done("Answer saved.");
                        onsave.call(());
                        onclose.call(());
                        Ok(())
                    });
                },
                TextArea { label: "Question", rows: 2, error: saving.field("question_text"), value: value.question_text, oninput: move |text| form.write().question_text = text }
                div { class: "grid gap-4 sm:grid-cols-2",
                    TextInput { label: "Category", placeholder: "Such as “Leadership”", error: saving.field("category"), value: value.category, oninput: move |text| form.write().category = text }
                    TagInput { label: "Skills", error: saving.field("skills"), tags: value.skills, onchange: move |skills| form.write().skills = skills }
                }
                TextArea { label: "Answer", rows: 10, error: saving.field("answer_text"), value: value.answer_text, oninput: move |text| form.write().answer_text = text }
                if !verify.read().is_empty() {
                    Notice { shade: Shade::Warn,
                        p { class: "font-medium", "Check these before you say them:" }
                        ul { class: "list-disc pl-5",
                            for claim in verify() {
                                li { key: "{claim}", "{claim}" }
                            }
                        }
                    }
                }
                Problem { message: drafting.message() }
                Problem { message: saving.message() }
                div { class: "flex flex-wrap justify-between gap-2",
                    Button {
                        look: Look::Secondary,
                        icon: Icon::Sparkles,
                        busy: (drafting.busy)(),
                        disabled: form.read().question_text.trim().is_empty(),
                        onclick: move |_| drafting.run(async move {
                            let request = { let form = form.peek(); DraftAnswer { organization_id: app.org(), question_text: form.question_text.clone(), skills: form.skills.clone() } };
                            let draft: SuggestedAnswer = app.api.post("/answer-bank/generate", &request).await?;
                            form.write().answer_text = draft.answer;
                            verify.set(draft.verify);
                            Ok(())
                        }),
                        "Draft with AI"
                    }
                    div { class: "flex gap-2",
                        Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                        Button { submit: true, icon: Icon::Check, busy: (saving.busy)(), "Save answer" }
                    }
                }
            }
        }
    }
}
