//! The forms that edit an interview and its questions. New drafts, saved
//! interviews and the question library all use them.

use dioxus::prelude::*;
use evalora_domain::api::{ChoiceOption, Criterion, InterviewInput, Page, Question, QuestionInput, TestCase};
use evalora_domain::{Difficulty, FollowUpDepth, InterviewKind, QuestionKind, Tone, ValidationErrors};

use crate::api::with_query;
use crate::components::{
    Badge, Button, Card, Dialog, Empty, Glyph, Icon, Look, Menu, MenuItem, Pick, SearchBox, Select, Shaded,
    Switch, TagInput, TextArea, TextInput, known_language, language_options,
};
use crate::state::{use_app, use_editing, use_fetch};

const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("ar", "Arabic"),
    ("zh", "Chinese"),
    ("nl", "Dutch"),
    ("fr", "French"),
    ("de", "German"),
    ("hi", "Hindi"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ru", "Russian"),
    ("es", "Spanish"),
    ("ta", "Tamil"),
    ("te", "Telugu"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
];

#[component]
pub fn LanguageSelect(value: String, onchange: EventHandler<String>) -> Element {
    let mut options: Vec<_> =
        LANGUAGES.iter().map(|(id, name)| ((*id).to_owned(), (*name).to_owned())).collect();
    if !options.iter().any(|(id, _)| *id == value) {
        options.push((value.clone(), value.clone()));
    }
    rsx! { Select { label: "Interview language", value, options, onchange } }
}

/// Minutes as text, where empty means no target.
#[component]
pub fn MinutesInput(
    value: Option<i32>,
    onchange: EventHandler<Option<i32>>,
    #[props(default)] error: Option<String>,
) -> Element {
    rsx! {
        TextInput {
            label: "Target length (minutes)",
            kind: "number",
            hint: "Guides pacing. The interview is never cut off.",
            error,
            value: value.map(|minutes| minutes.to_string()).unwrap_or_default(),
            oninput: move |text: String| onchange.call(text.trim().parse().ok()),
        }
    }
}

/// Drops the blank lines and rows that editing leaves behind.
pub fn tidy(mut draft: InterviewInput) -> InterviewInput {
    draft.questions.iter_mut().for_each(tidy_question);
    draft
        .criteria
        .retain(|criterion| !criterion.name.trim().is_empty() || !criterion.description.trim().is_empty());
    draft
}

pub fn tidy_question(question: &mut QuestionInput) {
    question.follow_up_prompts.retain(|prompt| !prompt.trim().is_empty());
    if question.kind.is_choice() {
        question.options.retain(|option| !option.label.trim().is_empty());
    } else {
        question.options.clear();
    }
    if question.kind != QuestionKind::Coding {
        question.test_cases.clear();
        question.starter_code.clear();
        question.starter_language.clear();
    }
}

pub const fn kind_icon(kind: QuestionKind) -> Icon {
    match kind {
        QuestionKind::OpenEnded | QuestionKind::Behavioral => Icon::Interviews,
        QuestionKind::SingleChoice | QuestionKind::MultipleChoice => Icon::List,
        QuestionKind::Coding => Icon::Code,
        QuestionKind::SystemDesign | QuestionKind::Whiteboard => Icon::Board,
        QuestionKind::Scenario => Icon::Lightbulb,
    }
}

/// The list of questions, edited in place and saved together.
#[component]
pub fn QuestionList(
    draft: Signal<InterviewInput>,
    errors: ValidationErrors,
    #[props(default)] readonly: bool,
) -> Element {
    let mut draft = draft;
    let mut open = use_signal(|| None::<usize>);
    let mut dragged = use_signal(|| None::<usize>);
    let mut from_library = use_signal(|| false);
    let questions = draft.read().questions.clone();
    let last = questions.len().saturating_sub(1);
    let mut shift = move |from: usize, to: usize| {
        let mut draft = draft.write();
        if from < draft.questions.len() && to < draft.questions.len() {
            let question = draft.questions.remove(from);
            draft.questions.insert(to, question);
            open.set(None);
        }
    };
    let invalid: Vec<bool> = (0..questions.len())
        .map(|i| errors.keys().any(|key| key.starts_with(&format!("questions[{i}]."))))
        .collect();
    rsx! {
        if questions.is_empty() {
            Empty { icon: Icon::Question, title: "No questions yet", text: "Add your own, or bring some in from the question library." }
        }
        ol { class: "grid gap-3",
            for (index , question) in questions.into_iter().enumerate() {
                li {
                    key: "{index}",
                    class: if invalid[index] { "rounded-lg border border-danger bg-surface" } else { "rounded-lg border border-line bg-surface" },
                    class: if dragged() == Some(index) { "opacity-50" },
                    ondragover: move |event| event.prevent_default(),
                    ondrop: move |event| {
                        event.prevent_default();
                        if let Some(from) = dragged.take() {
                            shift(from, index);
                        }
                    },
                    div { class: "flex items-start gap-3 p-4",
                        if !readonly {
                            span {
                                class: "mt-1 hidden cursor-grab text-soft md:block",
                                title: "Drag to reorder",
                                draggable: true,
                                ondragstart: move |_| dragged.set(Some(index)),
                                ondragend: move |_| dragged.set(None),
                                Glyph { icon: Icon::Grip }
                            }
                        }
                        span { class: "grid size-6 shrink-0 place-items-center rounded-full bg-tint text-xs font-semibold text-accent", "{index + 1}" }
                        button {
                            r#type: "button",
                            class: "min-w-0 flex-1 text-left",
                            "aria-expanded": open() == Some(index),
                            onclick: move |_| open.set(if open() == Some(index) { None } else { Some(index) }),
                            span { class: "block font-medium [overflow-wrap:anywhere]",
                                if question.text.is_empty() { span { class: "text-soft", "New question" } } else { "{question.text}" }
                            }
                            span { class: "mt-2 flex flex-wrap gap-1.5",
                                Badge { icon: kind_icon(question.kind), "{question.kind.label()}" }
                                Badge { shade: question.difficulty.shade(), "{question.difficulty.label()}" }
                                if !question.section.is_empty() {
                                    Badge { "{question.section}" }
                                }
                            }
                        }
                        if !readonly {
                            Menu { label: "Actions for question {index + 1}", class: "size-8 justify-center text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
                                if index > 0 {
                                    MenuItem { icon: Icon::Up, onclick: move |()| shift(index, index - 1), "Move up" }
                                }
                                if index < last {
                                    MenuItem { icon: Icon::Down, onclick: move |()| shift(index, index + 1), "Move down" }
                                }
                                MenuItem {
                                    icon: Icon::Copy,
                                    onclick: move |()| {
                                        let mut draft = draft.write();
                                        let copy = QuestionInput { id: None, ..draft.questions[index].clone() };
                                        draft.questions.insert(index + 1, copy);
                                    },
                                    "Duplicate"
                                }
                                MenuItem {
                                    icon: Icon::Trash,
                                    danger: true,
                                    onclick: move |()| {
                                        draft.write().questions.remove(index);
                                        open.set(None);
                                    },
                                    "Remove"
                                }
                            }
                        }
                    }
                    if open() == Some(index) {
                        div { class: "border-t border-line p-4",
                            QuestionForm {
                                question,
                                errors: errors_under(&errors, &format!("questions[{index}].")),
                                readonly,
                                onchange: move |question| draft.write().questions[index] = question,
                            }
                        }
                    }
                }
            }
        }
        if !readonly {
            div { class: "mt-4 flex flex-wrap gap-2",
                Button {
                    look: Look::Secondary,
                    icon: Icon::Plus,
                    onclick: move |_| {
                        let mut draft = draft.write();
                        draft.questions.push(QuestionInput::default());
                        open.set(Some(draft.questions.len() - 1));
                    },
                    "Add question"
                }
                Button { look: Look::Secondary, icon: Icon::Bank, onclick: move |_| from_library.set(true), "From the library" }
            }
        }
        if from_library() {
            LibraryPicker {
                onclose: move |()| from_library.set(false),
                onpick: move |question: QuestionInput| draft.write().questions.push(QuestionInput { id: None, ..question }),
            }
        }
    }
}

/// The part of an interview's errors that belongs to one row.
fn errors_under(errors: &ValidationErrors, prefix: &str) -> ValidationErrors {
    errors
        .iter()
        .filter_map(|(key, text)| Some((key.strip_prefix(prefix)?.to_owned(), text.clone())))
        .collect()
}

#[component]
fn LibraryPicker(onclose: EventHandler<()>, onpick: EventHandler<QuestionInput>) -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let mut added = use_signal(Vec::new);
    let page = use_fetch::<Page<Question>>(move || {
        with_query(
            &format!("/orgs/{}/questions", app.org()),
            &[("library", "true"), ("search", &search.read()), ("limit", "50")],
        )
    });
    rsx! {
        Dialog { title: "Add from the library", wide: true, onclose,
            SearchBox { placeholder: "Search the library", onsearch: move |text| search.set(text) }
            div { class: "mt-4 min-h-40",
                {page.view(move |list| rsx! {
                    if list.items.is_empty() {
                        Empty { icon: Icon::Bank, title: "Nothing here yet", text: "Save questions to the library from the Questions page." }
                    }
                    ul { class: "divide-y divide-line",
                        for (id , question) in list.items.into_iter().map(|question| (question.id(), question)) {
                            li { key: "{id}", class: "flex items-center gap-3 py-3",
                                div { class: "min-w-0 flex-1",
                                    p { class: "[overflow-wrap:anywhere]", "{question.content.text}" }
                                    p { class: "mt-1 text-xs text-soft", "{question.content.kind.label()} · {question.content.difficulty.label()}" }
                                }
                                Button {
                                    look: Look::Secondary,
                                    small: true,
                                    disabled: added.read().contains(&id),
                                    icon: if added.read().contains(&id) { Icon::Check } else { Icon::Plus },
                                    onclick: move |_| {
                                        added.write().push(id);
                                        // A copy, so editing it leaves the library as it is.
                                        onpick.call(QuestionInput { id: None, ..question.content.clone() });
                                    },
                                    if added.read().contains(&id) { "Added" } else { "Add" }
                                }
                            }
                        }
                    }
                })}
            }
        }
    }
}

#[component]
pub fn QuestionForm(
    question: QuestionInput,
    errors: ValidationErrors,
    onchange: EventHandler<QuestionInput>,
    #[props(default)] readonly: bool,
) -> Element {
    let edit = use_editing(&question, onchange);
    let error = |name: &str| errors.get(name).cloned();
    let single = question.kind == QuestionKind::SingleChoice;
    rsx! {
        fieldset { class: "grid gap-4", disabled: readonly,
            div { class: "grid gap-4 sm:grid-cols-3",
                Pick { label: "Type", value: question.kind, onchange: move |kind: QuestionKind| edit.change(|q| {
                    q.kind = kind;
                    if kind.is_choice() && q.options.is_empty() {
                        q.options = vec![ChoiceOption::default(), ChoiceOption::default()];
                    }
                }) }
                Pick { label: "Difficulty", value: question.difficulty, onchange: move |level: Difficulty| edit.change(|q| q.difficulty = level) }
                TextInput { label: "Section", placeholder: "Such as “System design”", error: error("section"), value: question.section.clone(), oninput: move |text| edit.change(|q| q.section = text) }
            }
            TextArea { label: "Question", rows: 3, error: error("text"), value: question.text.clone(), oninput: move |text| edit.change(|q| q.text = text) }
            TextArea { label: "Details for the candidate", rows: 2, hint: "Shown under the question. Context, constraints or an example.", error: error("description"), value: question.description.clone(), oninput: move |text| edit.change(|q| q.description = text) }

            if question.kind.is_choice() {
                div { class: "grid gap-2",
                    p { class: "font-medium", if single { "Options (mark the correct one)" } else { "Options (mark every correct one)" } }
                    for (index , option) in question.options.iter().cloned().enumerate() {
                        div { key: "{index}", class: "flex items-center gap-2",
                            input {
                                r#type: if single { "radio" } else { "checkbox" },
                                class: "size-4 accent-(--accent)",
                                checked: option.is_correct,
                                "aria-label": "Option {index + 1} is correct",
                                onchange: move |event| {
                                    let correct = event.checked();
                                    edit.change(|q| {
                                        if single {
                                            q.options.iter_mut().for_each(|option| option.is_correct = false);
                                        }
                                        q.options[index].is_correct = correct;
                                    });
                                },
                            }
                            div { class: "flex-1",
                                TextInput { name: "Option {index + 1}", value: option.label, oninput: move |text| edit.change(|q| q.options[index].label = text) }
                            }
                            Button { look: Look::Quiet, icon: Icon::Trash, label: "Remove option {index + 1}", onclick: move |_| edit.change(|q| { q.options.remove(index); }) }
                        }
                    }
                    if let Some(message) = error("options") {
                        p { class: "text-xs text-danger", "{message}" }
                    }
                    div { Button { look: Look::Secondary, small: true, icon: Icon::Plus, onclick: move |_| edit.change(|q| q.options.push(ChoiceOption::default())), "Add option" } }
                }
            }

            if question.kind == QuestionKind::Coding {
                div { class: "grid gap-4 sm:grid-cols-3",
                    Select { label: "Starting language", value: known_language(&question.starter_language), options: language_options(), onchange: move |language| edit.change(|q| q.starter_language = language) }
                }
                TextArea { label: "Starter code", mono: true, rows: 6, error: error("starter_code"), value: question.starter_code.clone(), oninput: move |text| edit.change(|q| q.starter_code = text) }
                div { class: "grid gap-3",
                    div {
                        p { class: "font-medium", "Test cases" }
                        p { class: "text-xs text-soft", "The program reads the input from standard input. Its output has to match, apart from trailing spaces." }
                    }
                    for (index , case) in question.test_cases.iter().cloned().enumerate() {
                        div { key: "{index}", class: "grid gap-3 rounded-md border border-line p-3 sm:grid-cols-2",
                            TextArea { label: "Input", mono: true, rows: 2, value: case.input, oninput: move |text| edit.change(|q| q.test_cases[index].input = text) }
                            TextArea { label: "Expected output", mono: true, rows: 2, value: case.expected_output, oninput: move |text| edit.change(|q| q.test_cases[index].expected_output = text) }
                            div { class: "flex items-center justify-between gap-3 sm:col-span-2",
                                Switch { label: "Hidden", text: "Candidates see only whether it passed.", on: case.is_hidden, onchange: move |on| edit.change(|q| q.test_cases[index].is_hidden = on) }
                                Button { look: Look::Quiet, icon: Icon::Trash, label: "Remove test case {index + 1}", onclick: move |_| edit.change(|q| { q.test_cases.remove(index); }) }
                            }
                        }
                    }
                    if let Some(message) = error("test_cases") {
                        p { class: "text-xs text-danger", "{message}" }
                    }
                    div { Button { look: Look::Secondary, small: true, icon: Icon::Plus, onclick: move |_| edit.change(|q| q.test_cases.push(TestCase::default())), "Add test case" } }
                }
            }

            div { class: "grid gap-4 border-t border-line pt-4",
                p { class: "flex items-center gap-2 text-xs text-soft", Glyph { icon: Icon::Lock, size: 14 } "Only your team and the AI interviewer see what follows." }
                TextArea { label: "What a strong answer covers", error: error("expected_answer"), value: question.expected_answer.clone(), oninput: move |text| edit.change(|q| q.expected_answer = text) }
                TextArea { label: "Scoring rubric", rows: 3, hint: "How to tell a weak, good and excellent answer apart.", error: error("rubric"), value: question.rubric.clone(), oninput: move |text| edit.change(|q| q.rubric = text) }
                TextArea { label: "Follow-up ideas", rows: 3, hint: "One per line. The interviewer uses them when they fit.", error: error("follow_up_prompts"), value: question.follow_up_prompts.join("\n"), oninput: move |text: String| edit.change(|q| q.follow_up_prompts = text.split('\n').map(str::to_owned).collect()) }
            }
        }
    }
}

/// Everything about an interview except its questions.
#[component]
pub fn InterviewForm(
    draft: Signal<InterviewInput>,
    errors: ValidationErrors,
    #[props(default)] readonly: bool,
) -> Element {
    let app = use_app();
    let mut draft = draft;
    let value = draft();
    let settings = value.settings.clone();
    let error = |name: &str| errors.get(name).cloned();
    let projects = app
        .projects
        .read()
        .iter()
        .map(|project| (project.id.to_string(), project.name.clone()))
        .collect::<Vec<_>>();
    rsx! {
        fieldset { class: "grid items-start gap-6 lg:grid-cols-2", disabled: readonly,
            Card { title: "General",
                div { class: "grid gap-4",
                    TextInput { label: "Title", error: error("title"), value: value.title, oninput: move |text| draft.write().title = text }
                    div { class: "grid gap-4 sm:grid-cols-2",
                        Pick { label: "Interview type", value: value.kind, onchange: move |kind: InterviewKind| draft.write().kind = kind }
                        Select { label: "Project", value: value.project_id.to_string(), options: projects, onchange: move |id: String| if let Ok(id) = id.parse() { draft.write().project_id = id } }
                    }
                    TextArea { label: "Description", rows: 2, hint: "Shown to candidates before they start.", error: error("description"), value: value.description, oninput: move |text| draft.write().description = text }
                    TextArea { label: "Instructions for candidates", rows: 3, error: error("instructions"), value: value.instructions, oninput: move |text| draft.write().instructions = text }
                    TextArea { label: "Objective", rows: 3, hint: "What you want to learn. Only the AI and your team see it.", error: error("objective"), value: value.objective, oninput: move |text| draft.write().objective = text }
                }
            }
            Card { title: "Role",
                div { class: "grid gap-4",
                    div { class: "grid gap-4 sm:grid-cols-2",
                        TextInput { label: "Job position", error: error("job_title"), value: value.job_title, oninput: move |text| draft.write().job_title = text }
                        TextInput { label: "Experience level", placeholder: "Such as “3 years”", error: error("experience_level"), value: value.experience_level, oninput: move |text| draft.write().experience_level = text }
                    }
                    TagInput { label: "Required skills", error: error("skills"), tags: value.skills, onchange: move |skills| draft.write().skills = skills }
                    TextArea { label: "Job description", rows: 8, error: error("job_description"), value: value.job_description, oninput: move |text| draft.write().job_description = text }
                }
            }
            Card { title: "AI interviewer",
                div { class: "grid gap-4",
                    div { class: "grid gap-4 sm:grid-cols-2",
                        TextInput { label: "Name", error: error("ai_name"), value: settings.ai_name.clone(), oninput: move |text| draft.write().settings.ai_name = text }
                        Pick { label: "Communication style", value: settings.ai_tone, onchange: move |tone: Tone| draft.write().settings.ai_tone = tone }
                    }
                    TextArea { label: "Personality", rows: 2, placeholder: "Such as “a curious staff engineer who likes concrete examples”", error: error("ai_persona"), value: settings.ai_persona.clone(), oninput: move |text| draft.write().settings.ai_persona = text }
                    Pick { label: "Follow-up depth", value: settings.follow_up_depth, onchange: move |depth: FollowUpDepth| draft.write().settings.follow_up_depth = depth }
                    div { class: "grid gap-4 sm:grid-cols-2",
                        LanguageSelect { value: value.language, onchange: move |language| draft.write().language = language }
                        MinutesInput { value: settings.target_minutes, error: error("target_minutes"), onchange: move |minutes| draft.write().settings.target_minutes = minutes }
                    }
                }
            }
            Card { title: "Channels and access",
                div { class: "divide-y divide-line",
                    Switch { icon: Icon::Interviews, label: "Chat", text: "Candidates type their answers.", on: settings.chat_enabled, disabled: readonly, onchange: move |on| draft.write().settings.chat_enabled = on }
                    Switch { icon: Icon::Mic, label: "Voice", text: "A spoken conversation.", on: settings.voice_enabled, disabled: readonly, onchange: move |on| draft.write().settings.voice_enabled = on }
                    Switch { icon: Icon::Camera, label: "Video", text: "A spoken conversation with the camera on. Your team can watch live.", on: settings.video_enabled, disabled: readonly, onchange: move |on| draft.write().settings.video_enabled = on }
                    Switch { icon: Icon::Lock, label: "Invite only", text: "Turns off the public link. Each candidate needs their own.", on: settings.invite_only, disabled: readonly, onchange: move |on| draft.write().settings.invite_only = on }
                }
                if let Some(message) = error("channels") {
                    p { class: "mt-2 text-xs text-danger", "{message}" }
                }
            }
            Card { title: "Recording and integrity", text: "Candidates see what is monitored and have to agree before they start.",
                div { class: "divide-y divide-line",
                    Switch { icon: Icon::Sessions, label: "Record the candidate", text: "Audio for voice interviews, audio and video for video interviews.", on: settings.recording_enabled, disabled: readonly, onchange: move |on| draft.write().settings.recording_enabled = on }
                    Switch { icon: Icon::Shield, label: "Integrity events", text: "Notes when the candidate leaves the page or pastes text. These are hints for a person to weigh, not proof.", on: settings.integrity_enabled, disabled: readonly, onchange: move |on| draft.write().settings.integrity_enabled = on }
                    Switch { icon: Icon::Expand, label: "Ask for full screen", text: "Not every device supports it, so candidates can continue without.", on: settings.require_fullscreen, disabled: readonly || !settings.integrity_enabled, onchange: move |on| draft.write().settings.require_fullscreen = on }
                }
            }
            Card { title: "Evaluation criteria", text: "What the report scores, besides each answer. Higher weights count for more.",
                div { class: "grid gap-3",
                    for (index , criterion) in value.criteria.iter().cloned().enumerate() {
                        CriterionRow {
                            key: "{index}",
                            index,
                            criterion,
                            errors: errors_under(&errors, &format!("criteria[{index}].")),
                            onchange: move |criterion| draft.write().criteria[index] = criterion,
                            onremove: move |()| { draft.write().criteria.remove(index); },
                        }
                    }
                    div { Button { look: Look::Secondary, small: true, icon: Icon::Plus, onclick: move |_| draft.write().criteria.push(Criterion { name: String::new(), description: String::new(), weight: 1 }), "Add criterion" } }
                }
            }
        }
    }
}

#[component]
fn CriterionRow(
    index: usize,
    criterion: Criterion,
    errors: ValidationErrors,
    onchange: EventHandler<Criterion>,
    onremove: EventHandler<()>,
) -> Element {
    let edit = use_editing(&criterion, onchange);
    let weights = (1..=10).map(|weight| (weight.to_string(), format!("Weight {weight}"))).collect::<Vec<_>>();
    rsx! {
        div { class: "grid gap-2 rounded-md border border-line p-3",
            div { class: "flex items-start gap-2",
                div { class: "flex-1", TextInput { name: "Criterion {index + 1}", placeholder: "Such as “Problem solving”", error: errors.get("name").cloned(), value: criterion.name, oninput: move |text| edit.change(|c| c.name = text) } }
                div { class: "w-28", Select { name: "Weight of criterion {index + 1}", value: criterion.weight.to_string(), options: weights, onchange: move |text: String| edit.change(|c| c.weight = text.parse().unwrap_or(1)) } }
                Button { look: Look::Quiet, icon: Icon::Trash, label: "Remove criterion {index + 1}", onclick: move |_| onremove.call(()) }
            }
            TextArea { name: "What criterion {index + 1} means", rows: 2, placeholder: "What to look for", value: criterion.description, oninput: move |text| edit.change(|c| c.description = text) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn tidying_drops_leftovers_of_other_types() {
        let mut draft = InterviewInput::blank(Uuid::nil());
        draft.criteria = vec![Criterion { name: " ".into(), description: String::new(), weight: 1 }];
        draft.questions = vec![QuestionInput {
            follow_up_prompts: vec!["Why?".into(), " ".into()],
            options: vec![ChoiceOption::default()],
            starter_code: "x".into(),
            ..Default::default()
        }];
        let draft = tidy(draft);
        assert!(draft.criteria.is_empty());
        let question = &draft.questions[0];
        assert_eq!(question.follow_up_prompts, ["Why?"]);
        assert!(question.options.is_empty() && question.starter_code.is_empty());
    }

    #[test]
    fn row_errors_lose_their_prefix() {
        let errors = ValidationErrors::from([
            ("questions[1].text".to_owned(), "a".to_owned()),
            ("questions[11].text".to_owned(), "b".to_owned()),
        ]);
        assert_eq!(
            errors_under(&errors, "questions[1]."),
            ValidationErrors::from([("text".into(), "a".into())])
        );
    }
}
