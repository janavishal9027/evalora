//! The forms that edit an interview and its questions. New drafts, saved
//! interviews and the question library all use them.

use dioxus::prelude::*;
use evalora_domain::api::{ChoiceOption, InterviewInput, InterviewSettings, QuestionInput, TestCase};
use evalora_domain::{Difficulty, FollowUpDepth, InterviewKind, QuestionKind, Tone, ValidationErrors};

use crate::components::{
    Button, Card, Glyph, Icon, Look, Pick, Select, Switch, TagInput, TextArea, TextInput, known_language,
    language_options,
};
use crate::state::{Action, use_app, use_editing};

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
    rsx! { Select { label: "Language", value, options, onchange } }
}

/// Minutes as text, where empty means no target.
#[component]
pub fn MinutesInput(
    label: String,
    #[props(default)] placeholder: String,
    #[props(default = "Guides pacing. The interview is never cut off.".into())] hint: String,
    value: Option<i32>,
    onchange: EventHandler<Option<i32>>,
    #[props(default)] error: Option<String>,
) -> Element {
    rsx! {
        TextInput {
            label,
            placeholder,
            kind: "number",
            hint,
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
        QuestionKind::OpenEnded => Icon::Interviews,
        QuestionKind::Behavioral => Icon::Users,
        QuestionKind::SingleChoice => Icon::Choice,
        QuestionKind::MultipleChoice => Icon::Checklist,
        QuestionKind::Coding => Icon::Code,
        QuestionKind::SystemDesign | QuestionKind::Whiteboard => Icon::Board,
        QuestionKind::Scenario => Icon::Lightbulb,
    }
}

/// The settings of a new interview: every channel, and only for people who are invited.
pub fn new_settings() -> InterviewSettings {
    InterviewSettings {
        ai_tone: Tone::Friendly,
        target_minutes: Some(20),
        video_enabled: true,
        invite_only: true,
        recording_enabled: true,
        ..Default::default()
    }
}

/// An action's failure together with the first field it is about.
pub fn explain(action: Action) -> Option<String> {
    let message = action.message()?;
    let errors = action.errors();
    let first = errors.iter().next().map(|(field, text)| format!(" {}: {text}", describe_field(field)));
    Some(message + &first.unwrap_or_default())
}

/// Turns `questions[2].text` into words.
fn describe_field(field: &str) -> String {
    let words = field.replace(['_', '.'], " ");
    let numbered = words.split_once('[').and_then(|(list, rest)| {
        let (index, name) = rest.split_once(']')?;
        let position = index.parse::<usize>().ok()? + 1;
        Some(format!("{} {position}{name}", list.trim_end_matches('s')))
    });
    let text = numbered.unwrap_or(words);
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// The part of an interview's errors that belongs to one row.
pub fn errors_under(errors: &ValidationErrors, prefix: &str) -> ValidationErrors {
    errors
        .iter()
        .filter_map(|(key, text)| Some((key.strip_prefix(prefix)?.to_owned(), text.clone())))
        .collect()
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
    let hidden = ["section", "expected_answer", "rubric", "follow_up_prompts"];
    let has_hidden_error = hidden.iter().any(|name| errors.contains_key(*name));
    rsx! {
        fieldset { class: "grid gap-4", disabled: readonly,
            TextArea { label: "Question text", rows: 2, placeholder: "Enter the question...", error: error("text"), value: question.text.clone(), oninput: move |text| edit.change(|q| q.text = text) }
            div { class: "grid gap-4 sm:grid-cols-[11rem_1fr]",
                Pick { label: "Type", value: question.kind, onchange: move |kind: QuestionKind| edit.change(|q| set_kind(q, kind)) }
                TextArea { label: "Description (optional)", rows: 1, placeholder: "Helper text for the interviewee...", error: error("description"), value: question.description.clone(), oninput: move |text| edit.change(|q| q.description = text) }
            }

            if question.kind.is_choice() {
                div { class: "grid gap-2",
                    p { class: "font-medium", "Options" }
                    p { class: "text-xs text-soft", if single { "Mark the correct one. Candidates don't see the mark." } else { "Mark every correct one. Candidates don't see the marks." } }
                    for (index , option) in question.options.iter().cloned().enumerate() {
                        div { key: "{index}", class: "flex items-center gap-2",
                            input {
                                r#type: if single { "radio" } else { "checkbox" },
                                class: "size-4 accent-(--accent)",
                                checked: option.is_correct,
                                title: "Correct",
                                "aria-label": "Option {letter(index)} is correct",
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
                            span { class: "grid size-5 shrink-0 place-items-center rounded-full bg-raised text-[0.625rem] font-medium text-soft", "{letter(index)}" }
                            div { class: "flex-1",
                                TextInput { name: "Option {letter(index)}", placeholder: "Option {letter(index)}", value: option.label, oninput: move |text| edit.change(|q| q.options[index].label = text) }
                            }
                            Button { look: Look::Quiet, small: true, icon: Icon::Close, label: "Remove option {letter(index)}", onclick: move |_| edit.change(|q| { q.options.remove(index); }) }
                        }
                    }
                    if let Some(message) = error("options") {
                        p { class: "text-xs text-danger", "{message}" }
                    }
                    Button { look: Look::Secondary, small: true, icon: Icon::Plus, class: "w-full border-dashed", onclick: move |_| edit.change(|q| q.options.push(ChoiceOption::default())), "Add Option" }
                }
            }

            if question.kind == QuestionKind::Coding {
                div { class: "grid gap-2",
                    div { class: "flex items-center justify-between gap-3",
                        p { class: "font-medium", "Starter Code" }
                        div { class: "w-36", Select { name: "Language of the starter code", value: known_language(&question.starter_language), options: language_options(), onchange: move |language| edit.change(|q| q.starter_language = language) } }
                    }
                    TextArea { name: "Starter code", mono: true, rows: 7, error: error("starter_code"), value: question.starter_code.clone(), oninput: move |text| edit.change(|q| q.starter_code = text) }
                }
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
                    Button { look: Look::Secondary, small: true, icon: Icon::Plus, class: "w-full border-dashed", onclick: move |_| edit.change(|q| q.test_cases.push(TestCase::default())), "Add Test Case" }
                }
            }

            Switch { label: "Required", text: "Candidates can skip an optional question.", on: question.is_required, disabled: readonly, onchange: move |on| edit.change(|q| q.is_required = on) }

            details { class: "group/more rounded-md border border-line", open: has_hidden_error,
                summary { class: "flex items-center gap-2 px-3 py-2 font-medium select-none",
                    Glyph { icon: Icon::Lock, size: 14, class: "text-soft" }
                    span { class: "min-w-0 flex-1", "Scoring and follow-ups"
                        span { class: "ml-2 text-xs font-normal text-soft", "Only your team and the AI interviewer see this." }
                    }
                    Glyph { icon: Icon::ChevronDown, class: "text-soft transition-transform group-open/more:rotate-180" }
                }
                div { class: "grid gap-4 border-t border-line p-3",
                    div { class: "grid gap-4 sm:grid-cols-2",
                        Pick { label: "Difficulty", value: question.difficulty, onchange: move |level: Difficulty| edit.change(|q| q.difficulty = level) }
                        TextInput { label: "Section", placeholder: "Such as “System design”", error: error("section"), value: question.section.clone(), oninput: move |text| edit.change(|q| q.section = text) }
                    }
                    TextArea { label: "What a strong answer covers", error: error("expected_answer"), value: question.expected_answer.clone(), oninput: move |text| edit.change(|q| q.expected_answer = text) }
                    TextArea { label: "Scoring rubric", rows: 3, hint: "How to tell a weak, good and excellent answer apart.", error: error("rubric"), value: question.rubric.clone(), oninput: move |text| edit.change(|q| q.rubric = text) }
                    TextArea { label: "Follow-up ideas", rows: 3, hint: "One per line. The interviewer uses them when they fit.", error: error("follow_up_prompts"), value: question.follow_up_prompts.join("\n"), oninput: move |text: String| edit.change(|q| q.follow_up_prompts = text.split('\n').map(str::to_owned).collect()) }
                }
            }
        }
    }
}

/// A, B, C, as candidates see the options.
fn letter(index: usize) -> char {
    (b'A' + u8::try_from(index).unwrap_or(25).min(25)) as char
}

fn set_kind(question: &mut QuestionInput, kind: QuestionKind) {
    question.kind = kind;
    if kind.is_choice() && question.options.is_empty() {
        question.options = vec![ChoiceOption::default(), ChoiceOption::default()];
    }
    if kind == QuestionKind::SingleChoice {
        let mut correct = question.options.iter_mut().filter(|option| option.is_correct);
        correct.next();
        correct.for_each(|option| option.is_correct = false);
    }
}

/// How candidates can take the interview. Chat or voice always stays on, and video needs voice.
#[component]
pub fn ChannelSwitches(
    settings: InterviewSettings,
    #[props(default)] disabled: bool,
    onchange: EventHandler<InterviewSettings>,
) -> Element {
    let edit = use_editing(&settings, onchange);
    rsx! {
        div { class: "divide-y divide-line rounded-lg border border-line px-3 py-0.5",
            Switch { icon: Icon::Interviews, label: "Chat", text: "Text messaging", on: settings.chat_enabled, disabled: disabled || !settings.voice_enabled, onchange: move |on| edit.change(|s| s.chat_enabled = on) }
            Switch { icon: Icon::Mic, label: "Voice", text: "Speech conversation", on: settings.voice_enabled, disabled: disabled || !settings.chat_enabled, onchange: move |on| edit.change(|s| {
                s.voice_enabled = on;
                s.video_enabled &= on;
            }) }
            Switch { icon: Icon::Camera, label: "Video", text: "Camera & screen recording", on: settings.video_enabled, disabled: disabled || !settings.voice_enabled, onchange: move |on| edit.change(|s| s.video_enabled = on) }
        }
    }
}

#[component]
pub fn AntiCheatingSwitch(
    on: bool,
    #[props(default)] disabled: bool,
    onchange: EventHandler<bool>,
) -> Element {
    rsx! {
        div { class: "rounded-lg border border-line px-3 py-0.5",
            Switch { icon: Icon::Shield, label: "Enable Anti-Cheating", text: "Requires camera, mic & screen sharing. Monitors tab switches, blocks external paste, and detects multiple screens", on, disabled, onchange }
            if on {
                div { class: "mb-3 rounded-md bg-warn-tint px-3 py-2 text-xs text-warn",
                    p { class: "font-medium", "When enabled, interviewees will experience:" }
                    ul { class: "mt-1 list-inside list-disc space-y-0.5",
                        li { "Camera, microphone, and screen sharing will be mandatory (cannot be skipped)" }
                        li { "Tab switching and window focus loss will be tracked and flagged" }
                        li { "Pasting content from outside the interview page will be blocked" }
                        li { "Multiple monitor setups will be detected and warned against" }
                        li { "A Windows computer is needed, because phones and tablets can't share their screen" }
                    }
                    p { class: "mt-1.5", "Candidates will be informed of these restrictions before starting. These are hints for a person to weigh. They can't prove or rule out cheating." }
                }
            }
        }
    }
}

/// The settings of an interview, in the order in which they matter. Questions and criteria are
/// edited as cards.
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
        fieldset { class: "grid gap-6", disabled: readonly,
            Card { title: "General",
                div { class: "grid gap-4",
                    TextInput { label: "Title", error: error("title"), value: value.title, oninput: move |text| draft.write().title = text }
                    TextArea { label: "Description", rows: 2, hint: "Shown to candidates before they start.", error: error("description"), value: value.description, oninput: move |text| draft.write().description = text }
                    TextArea { label: "Objective", rows: 2, placeholder: "What do you want to learn from this interview?", hint: "Only the AI and your team see it.", error: error("objective"), value: value.objective, oninput: move |text| draft.write().objective = text }
                    TextArea { label: "Instructions for candidates", rows: 2, error: error("instructions"), value: value.instructions, oninput: move |text| draft.write().instructions = text }
                    div { class: "grid gap-4 sm:grid-cols-3",
                        MinutesInput { label: "Duration (minutes)", value: settings.target_minutes, error: error("target_minutes"), onchange: move |minutes| draft.write().settings.target_minutes = minutes }
                        Pick { label: "Interview type", value: value.kind, onchange: move |kind: InterviewKind| draft.write().kind = kind }
                        Select { label: "Project", value: value.project_id.to_string(), options: projects, onchange: move |id: String| if let Ok(id) = id.parse() { draft.write().project_id = id } }
                    }
                }
            }
            Card { title: "AI Configuration",
                div { class: "grid gap-4",
                    div { class: "grid gap-4 sm:grid-cols-2",
                        TextInput { label: "AI Name", error: error("ai_name"), value: settings.ai_name.clone(), oninput: move |text| draft.write().settings.ai_name = text }
                        Pick { label: "Tone", value: settings.ai_tone, onchange: move |tone: Tone| draft.write().settings.ai_tone = tone }
                        Pick { label: "Follow-up Depth", value: settings.follow_up_depth, onchange: move |depth: FollowUpDepth| draft.write().settings.follow_up_depth = depth }
                        LanguageSelect { value: value.language, onchange: move |language| draft.write().language = language }
                    }
                    TextArea { label: "Personality", rows: 2, placeholder: "Such as “a curious staff engineer who likes concrete examples”", error: error("ai_persona"), value: settings.ai_persona.clone(), oninput: move |text| draft.write().settings.ai_persona = text }
                }
            }
            Card { title: "Communication Channels", text: "Choose how participants interact during the interview. At least one channel must be enabled.",
                ChannelSwitches { settings: settings.clone(), disabled: readonly, onchange: move |settings| draft.write().settings = settings }
                if let Some(message) = error("channels") {
                    p { class: "mt-2 text-xs text-danger", "{message}" }
                }
            }
            Card { title: "Anti-Cheating Mode",
                AntiCheatingSwitch { on: settings.anti_cheating_enabled, disabled: readonly, onchange: move |on| draft.write().settings.anti_cheating_enabled = on }
            }
            Card { title: "Recording and integrity", text: "Candidates see what is monitored and have to agree before they start.",
                div { class: "divide-y divide-line",
                    Switch { icon: Icon::Sessions, label: "Record the candidate", text: "Audio in voice interviews, the camera in video interviews, and the screen when it is shared.", on: settings.recording_enabled, disabled: readonly, onchange: move |on| draft.write().settings.recording_enabled = on }
                    Switch { icon: Icon::Shield, label: "Integrity events", text: "Notes when the candidate leaves the page or pastes text. These are hints for a person to weigh, not proof.", on: settings.notes_events(), disabled: readonly || settings.anti_cheating_enabled, onchange: move |on| draft.write().settings.integrity_enabled = on }
                    Switch { icon: Icon::Expand, label: "Ask for full screen", text: "Not every device supports it, so candidates can continue without.", on: settings.require_fullscreen, disabled: readonly || !settings.notes_events(), onchange: move |on| draft.write().settings.require_fullscreen = on }
                }
            }
            Card { title: "Role", text: "Helps the AI to ask and judge at the right level.",
                div { class: "grid gap-4",
                    div { class: "grid gap-4 sm:grid-cols-2",
                        TextInput { label: "Job position", error: error("job_title"), value: value.job_title, oninput: move |text| draft.write().job_title = text }
                        TextInput { label: "Experience level", placeholder: "Such as “3 years”", error: error("experience_level"), value: value.experience_level, oninput: move |text| draft.write().experience_level = text }
                    }
                    TagInput { label: "Required skills", error: error("skills"), tags: value.skills, onchange: move |skills| draft.write().skills = skills }
                    TextArea { label: "Job description", rows: 6, error: error("job_description"), value: value.job_description, oninput: move |text| draft.write().job_description = text }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use evalora_domain::api::Criterion;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn fields_read_like_words() {
        assert_eq!(describe_field("questions[2].text"), "Question 3 text");
        assert_eq!(describe_field("target_minutes"), "Target minutes");
    }

    #[test]
    fn a_single_choice_keeps_one_correct_option() {
        let option = |is_correct| ChoiceOption { label: "x".into(), is_correct };
        let mut question =
            QuestionInput { options: vec![option(false), option(true), option(true)], ..Default::default() };
        set_kind(&mut question, QuestionKind::MultipleChoice);
        assert_eq!(question.options.iter().filter(|option| option.is_correct).count(), 2);
        set_kind(&mut question, QuestionKind::SingleChoice);
        assert_eq!(question.options, [option(false), option(true), option(false)]);
        assert_eq!((letter(0), letter(3)), ('A', 'D'));
    }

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
