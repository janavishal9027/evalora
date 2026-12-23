//! Every question in the organization: the reusable library and the ones in interviews.

use dioxus::prelude::*;
use evalora_domain::api::{
    CopyQuestion, InterviewSummary, NameRequest, Page, Question, QuestionCategory, QuestionInput,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{Difficulty, QuestionKind};
use uuid::Uuid;

use super::builder::{QuestionForm, kind_icon, tidy_question};
use crate::api::{Failure, with_query};
use crate::components::{
    Badge, Button, Confirm, Dialog, Empty, FilterBy, Glyph, Icon, Look, Menu, MenuItem, PAGE, PageHeader,
    Pager, Problem, SearchBox, Select, Shaded, Tabs, TextInput, tab,
};
use crate::route::Route;
use crate::state::{use_action, use_app, use_fetch};

#[component]
pub fn Questions() -> Element {
    let app = use_app();
    let mut library = use_signal(|| true);
    let mut search = use_signal(String::new);
    let mut offset = use_signal(|| 0_i64);
    let kind = use_signal(|| None::<QuestionKind>);
    let difficulty = use_signal(|| None::<Difficulty>);
    let mut category = use_signal(String::new);
    let mut editing = use_signal(|| None::<QuestionInput>);
    let mut managing = use_signal(|| false);
    let categories =
        use_fetch::<Vec<QuestionCategory>>(move || format!("/orgs/{}/question-categories", app.org()));
    let page = use_fetch::<Page<Question>>(move || {
        with_query(
            &format!("/orgs/{}/questions", app.org()),
            &[
                ("search", &search.read()),
                ("kind", kind().map(QuestionKind::as_str).unwrap_or_default()),
                ("difficulty", difficulty().map(Difficulty::as_str).unwrap_or_default()),
                ("category_id", &category.read()),
                ("library", if library() { "true" } else { "" }),
                ("limit", &PAGE.to_string()),
                ("offset", &offset().to_string()),
            ],
        )
    });
    let may_manage = app.can(Permission::ManageInterviews);
    let mut category_options = vec![(String::new(), "All categories".to_owned())];
    category_options.extend(
        categories
            .value()
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.id.to_string(), format!("{} ({})", c.name, c.questions))),
    );
    rsx! {
        PageHeader { title: "Questions", text: "Reusable questions, and the ones already in your interviews",
            if may_manage {
                Button { look: Look::Secondary, icon: Icon::Folder, onclick: move |_| managing.set(true), "Categories" }
                Button { icon: Icon::Plus, onclick: move |_| editing.set(Some(QuestionInput::default())), "New question" }
            }
        }
        Tabs {
            tabs: vec![tab("library", "Library", Icon::Bank), tab("all", "All questions", Icon::List)],
            selected: if library() { "library" } else { "all" },
            onselect: move |id| { library.set(id == "library"); offset.set(0); },
        }
        div { class: "mb-5 flex flex-wrap gap-2",
            SearchBox { placeholder: "Search questions", onsearch: move |text| { search.set(text); offset.set(0); } }
            FilterBy { all: "All types", value: kind, onchange: move |()| offset.set(0) }
            FilterBy { all: "Any difficulty", value: difficulty, onchange: move |()| offset.set(0) }
            div { class: "w-44", Select { name: "Category", value: category(), options: category_options, onchange: move |id| { category.set(id); offset.set(0); } } }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() {
                Empty { icon: Icon::Question, title: "No questions here", text: "Questions you add to the library can be reused in any interview." }
            }
            ul { class: "grid gap-3",
                for question in list.items {
                    li { key: "{question.id()}",
                        QuestionRow { question, may_manage, onedit: move |content| editing.set(Some(content)), onchange: move |()| { page.reload(); categories.reload(); } }
                    }
                }
            }
            Pager { offset, total: list.total }
        })}
        if let Some(question) = editing() {
            QuestionDialog { question, categories: categories.value().unwrap_or_default(), onclose: move |()| editing.set(None), onsave: move |()| { page.reload(); categories.reload(); } }
        }
        if managing() {
            Categories { categories: categories.value().unwrap_or_default(), onclose: move |()| managing.set(false), onchange: move |()| { categories.reload(); page.reload(); } }
        }
    }
}

#[component]
fn QuestionRow(
    question: Question,
    may_manage: bool,
    onedit: EventHandler<QuestionInput>,
    onchange: EventHandler<()>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let mut copying = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let id = question.id();
    let content = question.content.clone();
    let editable = QuestionInput { id: Some(id), ..content.clone() };
    let copy = move |interview_id: Option<Uuid>| {
        action.run(async move {
            match app
                .api
                .post::<Question>(&format!("/questions/{id}/copy"), &CopyQuestion { interview_id })
                .await
            {
                Ok(_) => {
                    app.done(if interview_id.is_some() {
                        "Added to the interview."
                    } else {
                        "Copied to the library."
                    });
                    onchange.call(());
                }
                Err(failure) => app.fail(&failure),
            }
            Ok(())
        });
    };
    rsx! {
        div { class: "flex items-start gap-3 rounded-lg border border-line bg-surface p-4",
            span { class: "mt-0.5 text-accent", Glyph { icon: kind_icon(content.kind) } }
            div { class: "min-w-0 flex-1",
                p { class: "font-medium [overflow-wrap:anywhere]", "{content.text}" }
                div { class: "mt-2 flex flex-wrap items-center gap-1.5",
                    Badge { "{content.kind.label()}" }
                    Badge { shade: content.difficulty.shade(), "{content.difficulty.label()}" }
                    if let Some(category) = question.category.clone() {
                        Badge { icon: Icon::Folder, "{category}" }
                    }
                    if let (Some(interview), Some(title)) = (question.interview_id, question.interview_title.clone()) {
                        Link { to: Route::interview(interview, ""), class: "ml-1 truncate text-xs text-soft underline-offset-4 hover:underline", "{title}" }
                    }
                }
            }
            if may_manage {
                Menu { label: "Actions", class: "size-8 justify-center text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
                    MenuItem { icon: Icon::Edit, onclick: move |()| onedit.call(editable.clone()), "Edit" }
                    MenuItem { icon: Icon::Plus, onclick: move |()| copying.set(true), "Add to an interview" }
                    MenuItem { icon: Icon::Copy, onclick: move |()| copy(None), if question.interview_id.is_some() { "Copy to the library" } else { "Duplicate" } }
                    MenuItem { icon: Icon::Trash, danger: true, onclick: move |()| deleting.set(true), "Delete" }
                }
            }
        }
        if copying() {
            InterviewPicker { onclose: move |()| copying.set(false), onpick: move |interview| { copying.set(false); copy(Some(interview)); } }
        }
        if deleting() {
            Confirm {
                title: "Delete this question?",
                text: "Answers that candidates already gave to it are kept in their reports.",
                action: "Delete question",
                busy: (action.busy)(),
                onclose: move |()| deleting.set(false),
                onconfirm: move |()| action.run(async move {
                    match app.api.delete(&format!("/questions/{id}")).await {
                        Ok(()) => { deleting.set(false); onchange.call(()); }
                        Err(failure) => app.fail(&failure),
                    }
                    Ok(())
                }),
            }
        }
    }
}

#[component]
fn InterviewPicker(onclose: EventHandler<()>, onpick: EventHandler<Uuid>) -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let page = use_fetch::<Page<InterviewSummary>>(move || {
        with_query(&format!("/orgs/{}/interviews", app.org()), &[("search", &search.read()), ("limit", "50")])
    });
    rsx! {
        Dialog { title: "Add to an interview", onclose,
            SearchBox { placeholder: "Search interviews", onsearch: move |text| search.set(text) }
            div { class: "mt-3 h-80 overflow-y-auto",
                {page.view(move |list| rsx! {
                    if list.items.is_empty() {
                        p { class: "py-8 text-center text-soft", "No interviews found." }
                    }
                    for interview in list.items {
                        button {
                            key: "{interview.id}",
                            r#type: "button",
                            class: "block w-full rounded-md px-3 py-2 text-left transition-colors hover:bg-raised",
                            onclick: move |_| onpick.call(interview.id),
                            "{interview.title}"
                        }
                    }
                })}
            }
        }
    }
}

#[component]
fn QuestionDialog(
    question: QuestionInput,
    categories: Vec<QuestionCategory>,
    onclose: EventHandler<()>,
    onsave: EventHandler<()>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let is_new = question.id.is_none();
    let mut draft = use_signal(|| question);
    let mut options = vec![(String::new(), "No category".to_owned())];
    options.extend(categories.into_iter().map(|category| (category.id.to_string(), category.name)));
    rsx! {
        Dialog { title: if is_new { "New question" } else { "Edit question" }, wide: true, onclose,
            div { class: "grid gap-4",
                Select {
                    label: "Category",
                    value: draft.read().category_id.map(|id| id.to_string()).unwrap_or_default(),
                    options,
                    onchange: move |id: String| draft.write().category_id = id.parse().ok(),
                }
                QuestionForm { question: draft(), errors: action.errors(), onchange: move |question| draft.set(question) }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button {
                        icon: Icon::Check,
                        busy: (action.busy)(),
                        onclick: move |_| {
                            let mut input = draft.peek().clone();
                            tidy_question(&mut input);
                            if let Err(fields) = input.validate() {
                                return action.reject(Failure::invalid(fields));
                            }
                            action.run(async move {
                                match input.id {
                                    Some(id) => app.api.put::<Question>(&format!("/questions/{id}"), &input).await?,
                                    None => app.api.post::<Question>(&format!("/orgs/{}/questions", app.org()), &input).await?,
                                };
                                app.done("Question saved.");
                                onsave.call(());
                                onclose.call(());
                                Ok(())
                            });
                        },
                        "Save question"
                    }
                }
            }
        }
    }
}

#[component]
fn Categories(
    categories: Vec<QuestionCategory>,
    onclose: EventHandler<()>,
    onchange: EventHandler<()>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let mut name = use_signal(String::new);
    rsx! {
        Dialog { title: "Categories", onclose,
            form {
                class: "flex items-end gap-2",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let input = NameRequest { name: name.peek().clone() };
                        app.api.post::<QuestionCategory>(&format!("/orgs/{}/question-categories", app.org()), &input).await?;
                        name.set(String::new());
                        onchange.call(());
                        Ok(())
                    });
                },
                div { class: "flex-1", TextInput { label: "New category", error: action.field("name"), value: name(), oninput: move |text| name.set(text) } }
                Button { submit: true, icon: Icon::Plus, busy: (action.busy)(), "Add" }
            }
            if action.errors().is_empty() {
                Problem { message: action.message() }
            }
            ul { class: "mt-4 divide-y divide-line",
                for category in categories {
                    li { key: "{category.id}", class: "flex items-center justify-between gap-3 py-2",
                        span { "{category.name}" span { class: "ml-2 text-xs text-soft", "{category.questions}" } }
                        Button {
                            look: Look::Quiet,
                            small: true,
                            icon: Icon::Trash,
                            label: "Delete category {category.name}. Its questions stay.",
                            onclick: move |_| action.run(async move {
                                app.api.delete(&format!("/orgs/{}/question-categories/{}", app.org(), category.id)).await?;
                                onchange.call(());
                                Ok(())
                            }),
                        }
                    }
                }
            }
        }
    }
}
