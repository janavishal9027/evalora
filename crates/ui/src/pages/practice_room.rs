//! Practising one interview, with coaching after every answer.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dioxus::document::Eval;
use dioxus::prelude::*;
use evalora_domain::Channel;
use evalora_domain::api::{
    AnswerBankInput, Feedback, LiveQuestion, Page, PracticeAttempt, PracticeDetail, SavedAnswer,
    SubmitAttempt, SuggestAnswer, SuggestedAnswer, Transcript,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::builder::kind_icon;
use crate::api::{Body, Failure, Outcome, with_query};
use crate::components::{
    Badge, Button, Dialog, Fresh, Glyph, Icon, LinkButton, Look, Notice, Problem, ScoreRing, SearchBox,
    Shade, TextArea, count, score_text,
};
use crate::js;
use crate::route::Route;
use crate::shell::Splash;
use crate::state::{App, Fetch, use_action, use_app, use_fetch};

#[component]
pub fn PracticeRoom(id: ReadSignal<Uuid>) -> Element {
    let practice = use_fetch::<PracticeDetail>(move || format!("/practice-sessions/{id}"));
    let Some(detail) = practice.value() else {
        return rsx! {
            main { class: "mx-auto max-w-xl px-4 py-20", {practice.view(|_| rsx! { Splash {} })} }
        };
    };
    rsx! { Fresh { on: "{detail.summary.id}", Room { practice, detail } } }
}

/// The best attempt so far at a question.
fn best(attempts: &[PracticeAttempt], question: Uuid) -> Option<f64> {
    attempts
        .iter()
        .filter(|attempt| attempt.question_id == question)
        .filter_map(|attempt| attempt.score)
        .reduce(f64::max)
}

#[component]
fn Room(practice: Fetch<PracticeDetail>, detail: PracticeDetail) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let finishing = use_action();
    let id = detail.summary.id;
    // Continue at the first question without an answer.
    let mut index = use_signal(|| {
        let answered = |question: &LiveQuestion| detail.attempts.iter().any(|a| a.question_id == question.id);
        detail.questions.iter().position(|question| !answered(question)).unwrap_or(0)
    });
    let total = detail.questions.len();
    let position = index().min(total.saturating_sub(1));
    let Some(question) = detail.questions.get(position).cloned() else {
        return rsx! {
            main { class: "mx-auto max-w-xl px-4 py-20",
                Notice { "This interview has no questions any more." }
                LinkButton { to: Route::Practices {}, class: "mt-4", "Back to practices" }
            }
        };
    };
    let attempts: Vec<_> =
        detail.attempts.iter().filter(|attempt| attempt.question_id == question.id).cloned().collect();
    let answered =
        detail.questions.iter().filter(|q| detail.attempts.iter().any(|a| a.question_id == q.id)).count();
    rsx! {
        document::Title { "Practice · Evalora" }
        div { class: "flex h-dvh flex-col",
            header { class: "border-b border-line px-4 py-3 md:px-6",
                div { class: "flex flex-wrap items-center gap-2",
                    LinkButton { to: Route::Practices {}, look: Look::Quiet, small: true, icon: Icon::Back, "Practices" }
                    h1 { class: "min-w-0 flex-1 truncate text-base", "{detail.summary.interview_title}" }
                    if detail.coaching_available {
                        Badge { icon: Icon::Sparkles, "AI coach" }
                    }
                    Badge { icon: Icon::Practice, "Average {score_text(detail.summary.average_score)}" }
                    if !detail.summary.is_complete {
                        Button {
                            look: Look::Secondary,
                            small: true,
                            icon: Icon::Check,
                            busy: (finishing.busy)(),
                            onclick: move |_| finishing.run(async move {
                                match app.api.post::<()>(&format!("/practice-sessions/{id}/complete"), &()).await {
                                    Ok(()) => { app.done("Practice finished. You can still come back to it."); navigator.push(Route::Practices {}); }
                                    Err(failure) => app.fail(&failure),
                                }
                                Ok(())
                            }),
                            "Finish"
                        }
                    }
                }
                div { class: "mt-3 flex items-center gap-3",
                    div { class: "h-1.5 flex-1 rounded-full bg-raised", role: "progressbar", "aria-label": "Questions answered", "aria-valuemin": "0", "aria-valuemax": "{total}", "aria-valuenow": "{answered}",
                        div { class: "h-full rounded-full bg-accent transition-[width]", style: "width:{answered * 100 / total.max(1)}%" }
                    }
                    span { class: "text-xs text-soft tabular-nums", "Q{position + 1} / {total}" }
                }
                nav { class: "mt-3 flex gap-1.5 overflow-x-auto pb-1", "aria-label": "Questions",
                    for (number , item) in detail.questions.iter().enumerate() {
                        button {
                            key: "{item.id}",
                            r#type: "button",
                            "aria-current": number == position,
                            class: "flex h-7 shrink-0 items-center gap-1.5 rounded-full border border-line px-2.5 text-xs transition-colors hover:border-line-strong aria-[current=true]:border-accent aria-[current=true]:bg-tint aria-[current=true]:text-accent",
                            onclick: move |_| index.set(number),
                            "{number + 1}"
                            if let Some(score) = best(&detail.attempts, item.id) {
                                strong { "{score:.1}" }
                            }
                        }
                    }
                }
            }
            div { class: "grid min-h-0 flex-1 overflow-y-auto lg:grid-cols-[1fr_24rem] lg:overflow-hidden",
                section { class: "flex min-h-0 flex-col lg:overflow-hidden", "aria-label": "Question and answers",
                    Fresh { on: "{question.id}",
                        Attempts { practice, detail: detail.clone(), question: question.clone(), attempts,
                            onnext: move |()| if index() + 1 < total { index.set(index() + 1) },
                            is_last: position + 1 == total,
                        }
                    }
                }
                aside { class: "border-t border-line bg-surface/40 p-4 lg:overflow-y-auto lg:border-t-0 lg:border-l", "aria-label": "Suggested answer",
                    Fresh { on: "{question.id}",
                        Suggestion { id, question, available: detail.coaching_available }
                    }
                }
            }
        }
    }
}

#[component]
fn Attempts(
    practice: Fetch<PracticeDetail>,
    detail: PracticeDetail,
    question: LiveQuestion,
    attempts: Vec<PracticeAttempt>,
    onnext: EventHandler<()>,
    is_last: bool,
) -> Element {
    let app = use_app();
    let sending = use_action();
    let mut text = use_signal(String::new);
    let mut from_bank = use_signal(|| false);
    use_drop(|| {
        js::stop("dictate");
        js::stop("say");
    });
    let (id, question_id, org) = (detail.summary.id, question.id, detail.organization_id);
    let list = format!("attempts-{question_id}");
    let voice = detail.summary.channel == Channel::Voice;
    let read_aloud = {
        let (words, language, has_voice) =
            (question.text.clone(), detail.language.clone(), detail.text_to_speech);
        move || {
            let (words, language) = (words.clone(), language.clone());
            spawn(say(app, org, words, language, has_voice));
        }
    };
    use_effect({
        let read_aloud = read_aloud.clone();
        move || {
            if voice {
                read_aloud();
            }
        }
    });
    let submit = {
        let list = list.clone();
        move || {
            let list = list.clone();
            sending.run(async move {
                let answer = text.peek().trim().to_owned();
                if answer.is_empty() {
                    return Err(Failure::new("Write or record an answer first."));
                }
                app.api
                    .post::<PracticeAttempt>(
                        &format!("/practice-sessions/{id}/attempts"),
                        &SubmitAttempt { question_id, answer },
                    )
                    .await?;
                text.set(String::new());
                practice.set(app.api.get(&format!("/practice-sessions/{id}")).await?);
                js::sleep(60).await;
                js::tell("follow", [list]);
                Ok(())
            });
        }
    };
    let submit_form = submit.clone();
    rsx! {
        div { id: "{list}", class: "min-h-0 flex-1 space-y-5 p-4 md:p-6 lg:overflow-y-auto",
            div { class: "rounded-lg border border-line bg-surface p-5",
                div { class: "flex items-start gap-3",
                    span { class: "mt-1 text-accent", Glyph { icon: kind_icon(question.kind) } }
                    div { class: "min-w-0 flex-1",
                        p { class: "font-display text-lg leading-snug font-medium [overflow-wrap:anywhere]", "{question.text}" }
                        if !question.description.is_empty() {
                            p { class: "prose-text mt-2 text-soft", "{question.description}" }
                        }
                        if !question.options.is_empty() {
                            ul { class: "mt-3 list-[upper-alpha] space-y-1 pl-5",
                                for option in question.options.iter() {
                                    li { key: "{option}", "{option}" }
                                }
                            }
                        }
                    }
                    Button { look: Look::Quiet, icon: Icon::Speaker, label: "Read the question aloud", onclick: move |_| read_aloud() }
                }
            }
            for attempt in attempts {
                AttemptView { key: "{attempt.id}", attempt, question: question.text.clone() }
            }
            if (sending.busy)() {
                p { class: "flex items-center gap-2 text-soft", role: "status", crate::components::Spinner {} "Your coach is reading your answer…" }
            }
        }
        form {
            class: "border-t border-line p-3 md:p-4",
            onsubmit: move |event| { event.prevent_default(); submit_form(); },
            div { class: "mb-2 empty:hidden", Problem { message: sending.message() } }
            div { class: "rounded-lg border border-line bg-surface p-3",
                TextArea {
                    name: "Your answer",
                    rows: 3,
                    placeholder: if voice { "Record your answer, or type it" } else { "Type your answer" },
                    value: text(),
                    oninput: move |value| text.set(value),
                }
                div { class: "mt-2 flex flex-wrap items-center gap-2",
                    Dictation { org, language: detail.language.clone(), hears: detail.speech_to_text, ontext: move |heard: String| {
                        let mut text = text.write();
                        if !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(&heard);
                    } }
                    Button { look: Look::Quiet, small: true, icon: Icon::Bank, onclick: move |_| from_bank.set(true), "Answer bank" }
                    span { class: "flex-1" }
                    if !is_last {
                        Button { look: Look::Quiet, small: true, icon: Icon::Next, onclick: move |_| onnext.call(()), "Next question" }
                    }
                    Button { icon: Icon::Send, busy: (sending.busy)(), onclick: move |_| submit(), if detail.coaching_available { "Get feedback" } else { "Save answer" } }
                }
            }
            if !detail.coaching_available {
                p { class: "mt-2 text-xs text-soft", "Feedback and suggestions need an AI provider. Your answers are still saved." }
            }
        }
        if from_bank() {
            BankPicker { onclose: move |()| from_bank.set(false), onpick: move |answer| { text.set(answer); from_bank.set(false); } }
        }
    }
}

/// Reads text with the organization's voice, or the device's when there is none.
async fn say(app: App, org: Uuid, text: String, language: String, has_voice: bool) {
    let audio = if has_voice {
        let body = Body::Json(json!({ "text": text }));
        app.api.file(Method::POST, &format!("/orgs/{org}/speech/synthesize"), body).await.ok()
    } else {
        None
    };
    js::tell("say", (text, language, audio.map(|(_, bytes)| BASE64_STANDARD.encode(bytes))));
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Heard {
    heard: Option<String>,
    text: Option<String>,
    r#type: Option<String>,
    data: Option<String>,
    error: Option<String>,
}

/// Records while on, then hands over the words.
#[component]
fn Dictation(org: Uuid, language: String, hears: bool, ontext: EventHandler<String>) -> Element {
    let app = use_app();
    let mut recording = use_signal(|| None::<Eval>);
    let mut working = use_signal(|| false);
    let mut live = use_signal(String::new);
    let finish = move |outcome: Outcome<String>| {
        working.set(false);
        recording.set(None);
        live.set(String::new());
        match outcome {
            Ok(text) if text.trim().is_empty() => {
                app.fail(&Failure::new("Nothing was heard. Check your microphone and try again."))
            }
            Ok(text) => ontext.call(text),
            Err(failure) => app.fail(&failure),
        }
    };
    let start = move |_| {
        if let Some(eval) = recording() {
            working.set(true);
            let _ = eval.send("stop");
            return;
        }
        js::stop("say");
        let mut eval = js::open("dictate", [json!({ "language": language, "hears": hears })]);
        recording.set(Some(eval));
        let language = language.clone();
        let mut finish = finish;
        spawn(async move {
            while let Ok(message) = eval.recv::<Heard>().await {
                if let Some(text) = message.heard {
                    live.set(text);
                } else if let Some(error) = message.error {
                    return finish(Err(Failure::new(error)));
                } else if let Some(text) = message.text {
                    return finish(Ok(text));
                } else if let (Some(content_type), Some(data)) = (message.r#type, message.data) {
                    let bytes = BASE64_STANDARD.decode(data).unwrap_or_default();
                    let path =
                        with_query(&format!("/orgs/{org}/speech/transcribe"), &[("language", &language)]);
                    let heard = app
                        .api
                        .call::<Transcript>(Method::POST, &path, Body::Raw { content_type, bytes })
                        .await;
                    return finish(heard.map(|transcript| transcript.text));
                }
            }
        });
    };
    let on = recording().is_some();
    rsx! {
        Button {
            look: if on { Look::Danger } else { Look::Secondary },
            small: true,
            icon: if on { Icon::Stop } else { Icon::Mic },
            busy: working(),
            onclick: start,
            if on { "Stop recording" } else { "Record" }
        }
        if on && !live.read().is_empty() {
            span { class: "max-w-60 truncate text-xs text-soft", "{live}" }
        }
    }
}

#[component]
fn AttemptView(attempt: PracticeAttempt, question: String) -> Element {
    let mut saving = use_signal(|| false);
    rsx! {
        article { class: "space-y-3",
            div { class: "ml-auto max-w-[85%] rounded-lg bg-accent px-4 py-3 text-on-accent",
                p { class: "mb-1 text-xs opacity-80", "Attempt {attempt.attempt_number}" }
                p { class: "prose-text", "{attempt.answer_text}" }
            }
            if let Some(feedback) = attempt.feedback.clone() {
                FeedbackView { feedback }
            }
            div { class: "flex justify-end",
                Button { look: Look::Quiet, small: true, icon: Icon::Bank, onclick: move |_| saving.set(true), "Save to answer bank" }
            }
            if saving() {
                SaveToBank { question, answer: attempt.answer_text.clone(), attempt: attempt.id, onclose: move |()| saving.set(false) }
            }
        }
    }
}

#[component]
fn FeedbackView(feedback: Feedback) -> Element {
    rsx! {
        div { class: "rounded-lg border border-accent/40 bg-surface",
            div { class: "flex items-start gap-4 p-4",
                ScoreRing { score: feedback.score, size: 60 }
                div { class: "min-w-0 flex-1",
                    p { class: "font-display text-base font-semibold", "{feedback.verdict}" }
                    p { class: "mt-1 text-soft", "{feedback.summary}" }
                }
            }
            div { class: "grid gap-3 border-t border-line p-4 md:grid-cols-2",
                Points { title: "What worked", icon: Icon::Check, class: "border-good/30 bg-good-tint", items: feedback.strengths }
                Points { title: "Improve next", icon: Icon::Trend, class: "border-warn/30 bg-warn-tint", items: feedback.improvements }
                Points { title: "Missing from your answer", icon: Icon::Question, class: "border-line bg-raised", items: feedback.missing_signals }
                if !feedback.follow_up_question.is_empty() {
                    div { class: "rounded-md border border-line bg-raised p-3",
                        p { class: "mb-1 flex items-center gap-2 font-medium", Glyph { icon: Icon::Interviews } "A likely follow-up" }
                        p { "{feedback.follow_up_question}" }
                    }
                }
            }
        }
    }
}

#[component]
fn Points(title: String, icon: Icon, class: String, items: Vec<String>) -> Element {
    if items.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "rounded-md border p-3 {class}",
            p { class: "mb-1 flex items-center gap-2 font-medium", Glyph { icon } "{title}" }
            ul { class: "list-disc space-y-1 pl-5",
                for item in items {
                    li { key: "{item}", "{item}" }
                }
            }
        }
    }
}

#[component]
fn SaveToBank(question: String, answer: String, attempt: Uuid, onclose: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let mut text = use_signal(|| answer);
    rsx! {
        Dialog { title: "Save to answer bank", wide: true, onclose,
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    let input = AnswerBankInput { question_text: question.clone(), answer_text: text.peek().clone(), source_attempt_id: Some(attempt), ..Default::default() };
                    action.run(async move {
                        app.api.post::<SavedAnswer>("/answer-bank", &input).await?;
                        app.done("Saved to your answer bank.");
                        onclose.call(());
                        Ok(())
                    });
                },
                TextArea { label: "Answer", rows: 10, error: action.field("answer_text"), value: text(), oninput: move |value| text.set(value) }
                Problem { message: action.message() }
                div { class: "flex justify-end", Button { submit: true, icon: Icon::Check, busy: (action.busy)(), "Save" } }
            }
        }
    }
}

#[component]
fn BankPicker(onclose: EventHandler<()>, onpick: EventHandler<String>) -> Element {
    let mut search = use_signal(String::new);
    let page = use_fetch::<Page<SavedAnswer>>(move || {
        with_query("/answer-bank", &[("search", &search.read()), ("limit", "50")])
    });
    rsx! {
        Dialog { title: "Use a saved answer", wide: true, onclose,
            SearchBox { placeholder: "Search your answers", onsearch: move |text| search.set(text) }
            div { class: "mt-3 h-80 overflow-y-auto",
                {page.view(move |list| rsx! {
                    if list.items.is_empty() {
                        p { class: "py-8 text-center text-soft", "Nothing saved yet." }
                    }
                    for answer in list.items {
                        button {
                            key: "{answer.id}",
                            r#type: "button",
                            class: "block w-full rounded-md px-3 py-2.5 text-left transition-colors hover:bg-raised",
                            onclick: { let text = answer.answer_text.clone(); move |_| onpick.call(text.clone()) },
                            span { class: "block font-medium", "{answer.question_text}" }
                            span { class: "line-clamp-2 text-soft", "{answer.answer_text}" }
                        }
                    }
                })}
            }
        }
    }
}

#[component]
fn Suggestion(id: Uuid, question: LiveQuestion, available: bool) -> Element {
    let app = use_app();
    let action = use_action();
    let mut suggestion = use_signal(|| None::<SuggestedAnswer>);
    let question_id = question.id;
    let ask = move |instruction: &'static str| {
        action.run(async move {
            let request = SuggestAnswer { question_id, instruction: instruction.into() };
            suggestion.set(Some(app.api.post(&format!("/practice-sessions/{id}/suggest"), &request).await?));
            Ok(())
        });
    };
    rsx! {
        div { class: "mb-4 flex items-center gap-3",
            span { class: "grid size-9 place-items-center rounded-lg bg-tint text-accent", Glyph { icon: Icon::Lightbulb } }
            div {
                h2 { class: "text-base", "Suggested answer" }
                p { class: "text-xs text-soft", "Based on the background you added" }
            }
        }
        if let Some(value) = suggestion() {
            div { class: "rounded-lg border border-line bg-surface p-4",
                div { class: "mb-3 flex items-center justify-between",
                    Badge { {count(value.answer.split_whitespace().count() as i64, "word")} }
                    Button { look: Look::Quiet, small: true, icon: Icon::Copy, label: "Copy", onclick: { let text = value.answer.clone(); move |_| app.copy(text.clone(), "Answer") } }
                }
                if !value.outline.is_empty() {
                    ol { class: "mb-3 list-decimal space-y-1 border-b border-line pb-3 pl-5 text-soft",
                        for step in value.outline {
                            li { key: "{step}", "{step}" }
                        }
                    }
                }
                p { class: "prose-text", "{value.answer}" }
            }
            if !value.verify.is_empty() {
                div { class: "mt-3",
                    Notice { shade: Shade::Warn,
                        p { class: "font-medium", "Check before you say it:" }
                        ul { class: "list-disc pl-5",
                            for claim in value.verify {
                                li { key: "{claim}", "{claim}" }
                            }
                        }
                    }
                }
            }
            div { class: "mt-3 flex flex-wrap gap-2",
                for (label , instruction) in [("Shorter", "Make it shorter."), ("More detail", "Add technical detail."), ("Lead with the result", "Lead with the outcome."), ("Another version", "Write a different version.")] {
                    Button { key: "{label}", look: Look::Secondary, small: true, disabled: (action.busy)(), onclick: move |_| ask(instruction), "{label}" }
                }
            }
        } else {
            p { class: "mb-4 text-soft", "Try answering on your own first. Then compare with an example." }
            Button { look: Look::Secondary, icon: Icon::Sparkles, busy: (action.busy)(), disabled: !available, onclick: move |_| ask(""), "Show a suggested answer" }
        }
        div { class: "mt-3 empty:hidden", Problem { message: action.message() } }
    }
}
