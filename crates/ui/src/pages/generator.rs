//! The AI generator: a description becomes a complete interview, which is refined and changed
//! here and saved only when it is accepted.

use std::ops::Range;

use dioxus::core::Task;
use dioxus::html::ScrollBehavior;
use dioxus::prelude::*;
use evalora_domain::api::{
    DocumentText, GenerateRequest, Interview, InterviewInput, InterviewSettings, ReadLink, StatusRequest,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{FollowUpDepth, InterviewStatus, Tone};
use futures::future::{Either, select};
use uuid::Uuid;

use super::builder::{
    AntiCheatingSwitch, ChannelSwitches, LanguageSelect, MinutesInput, explain, new_settings, tidy,
};
use super::question_cards::{CriteriaCards, QuestionCards};
use crate::api::{Body, Failure, Outcome};
use crate::components::{
    Badge, Button, Card, FilePicker, Fresh, Glyph, Icon, Look, Menu, MenuItem, Pick, Problem, SectionTitle,
    Shade, Spinner, TextArea, count, use_menu,
};
use crate::js;
use crate::route::Route;
use crate::state::{App, use_action, use_app};

/// Openings to adapt. The parts in brackets are the ones to change, and are highlighted.
const TEMPLATES: &[(&str, Icon, &str)] = &[
    (
        "Tech Hiring",
        Icon::Code,
        "Assess [Senior Software Engineer] candidates with [8] questions covering [open-ended, coding, multiple-choice, and whiteboard] types, focusing on [practical problem-solving and technical depth].",
    ),
    (
        "Behavioral",
        Icon::Users,
        "Conduct a [behavioral interview] with [6] questions mixing [open-ended and single-choice] formats to evaluate [leadership, teamwork, and conflict resolution].",
    ),
    (
        "User Research",
        Icon::Search,
        "Conduct [user research interviews] with [6] [open-ended] questions to understand [product usage patterns, pain points, and unmet user needs].",
    ),
    (
        "Screening Call",
        Icon::Briefcase,
        "Design a [screening call] with [5] questions mixing [open-ended, single-choice, and coding] to quickly evaluate [technical fundamentals and communication skills].",
    ),
    (
        "Case Study",
        Icon::Brain,
        "Design a [case study interview] with [4] questions including [whiteboard, multiple-choice, and open-ended] problem analysis.",
    ),
    (
        "Expert Interview",
        Icon::Message,
        "Conduct an [expert interview] with [5] [open-ended and scenario] questions to explore [domain expertise, industry trends, and strategic recommendations] for the [AI industry].",
    ),
];

/// Text with highlighted parts, which move along when the text around them changes.
#[derive(Clone, Debug, Default, PartialEq)]
struct Prompt {
    text: String,
    marks: Vec<Range<usize>>,
}

impl Prompt {
    fn template(source: &str) -> Self {
        let mut prompt = Self::default();
        for (index, piece) in source.split(['[', ']']).enumerate() {
            let start = prompt.text.len();
            prompt.text.push_str(piece);
            // Every second piece was in brackets.
            if index % 2 == 1 {
                prompt.marks.push(start..prompt.text.len());
            }
        }
        prompt
    }

    /// Takes the text after an edit and finds out which part of it changed.
    fn edit(&mut self, text: String) {
        let same = |pairs: &mut dyn Iterator<Item = (char, char)>| {
            pairs.take_while(|(old, new)| old == new).map(|(old, _)| old.len_utf8()).sum::<usize>()
        };
        let start = same(&mut self.text.chars().zip(text.chars()));
        let tail = same(&mut self.text[start..].chars().rev().zip(text[start..].chars().rev()));
        let (old_end, new_end) = (self.text.len() - tail, text.len() - tail);
        for mark in &mut self.marks {
            if mark.end <= start {
                continue;
            }
            // Where a position of the old text is in the new one.
            let moved = |at: usize, inside: usize| match at {
                at if at >= old_end => at - old_end + new_end,
                at if at <= start => at,
                _ => inside,
            };
            *mark = if *mark == (start..old_end) {
                // What was typed instead of exactly this part is highlighted too.
                start..new_end
            } else if mark.start >= start && mark.end <= old_end {
                // It is gone together with the text around it.
                start..start
            } else {
                moved(mark.start, new_end)..moved(mark.end, start)
            };
        }
        self.marks.retain(|mark| mark.start < mark.end);
        self.text = text;
    }

    /// The text in order, each part with whether it is highlighted.
    fn pieces(&self) -> Vec<(bool, &str)> {
        let mut pieces = Vec::new();
        let mut done = 0;
        for mark in &self.marks {
            pieces.push((false, &self.text[done..mark.start]));
            pieces.push((true, &self.text[mark.clone()]));
            done = mark.end;
        }
        pieces.push((false, &self.text[done..]));
        pieces
    }
}

/// A job description or resume whose text goes along with the prompt.
#[derive(Clone, Default, PartialEq)]
enum Paper {
    #[default]
    None,
    Reading,
    Ready {
        name: String,
        text: String,
    },
    Failed(String),
}

impl Paper {
    fn text(&self) -> String {
        match self {
            Self::Ready { text, .. } => text.clone(),
            _ => String::new(),
        }
    }

    fn take(&mut self, name: String, result: Outcome<DocumentText>) {
        *self = match result {
            Ok(document) => Self::Ready { name, text: document.text },
            Err(failure) => {
                let detail = failure.fields.into_values().next();
                Self::Failed(detail.unwrap_or(failure.message))
            }
        };
    }
}

/// One run of the AI at a time: what it has written so far, and for how long it has been at it.
#[derive(Clone, Copy, PartialEq)]
struct Writer {
    text: Signal<String>,
    seconds: Signal<u32>,
    task: Signal<Option<Task>>,
    failure: Signal<Option<Failure>>,
}

fn use_writer() -> Writer {
    Writer {
        text: use_signal(String::new),
        seconds: use_signal(|| 0),
        task: use_signal(|| None),
        failure: use_signal(|| None),
    }
}

impl Writer {
    fn start(mut self, app: App, request: GenerateRequest, ondone: impl FnOnce(InterviewInput) + 'static) {
        self.stop();
        if let Err(fields) = request.validate() {
            return self.failure.set(Some(Failure::invalid(fields)));
        }
        self.failure.set(None);
        self.text.set(String::new());
        self.seconds.set(0);
        let work = async move {
            let writing = app.api.stream_draft(app.org(), &request, |text| self.text.set(text.to_owned()));
            let clock = async {
                loop {
                    js::sleep(1_000).await;
                    self.seconds += 1;
                }
            };
            let result = match select(std::pin::pin!(writing), std::pin::pin!(clock)).await {
                Either::Left((result, _)) => result,
                Either::Right((never, _)) => never,
            };
            self.task.set(None);
            match result {
                Ok(draft) => ondone(draft),
                Err(failure) => self.failure.set(Some(failure)),
            }
        };
        self.task.set(Some(spawn(work)));
    }

    /// Closing the connection also stops the AI.
    fn stop(mut self) {
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }

    fn is_busy(self) -> bool {
        self.task.read().is_some()
    }

    /// What the button says while the AI works.
    fn stage(self, waiting: &'static str) -> &'static str {
        match (self.text.read().is_empty(), *self.seconds.read()) {
            (true, 0) => waiting,
            (true, _) => "Thinking...",
            _ => "Writing...",
        }
    }
}

/// The title and the questions in JSON that is still being written.
fn outline(json: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut key = "";
    let mut rest = json;
    while let Some(start) = rest.find('"') {
        let body = &rest[start + 1..];
        let mut escaped = false;
        let end = body.find(|c| {
            let ends = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            ends
        });
        let (value, after) = end.map_or((body, ""), |end| (&body[..end], &body[end + 1..]));
        if after.trim_start().starts_with(':') {
            key = value;
        } else {
            if matches!(key, "title" | "text") {
                let text = serde_json::from_str(&format!("\"{value}\"")).unwrap_or_else(|_| value.to_owned());
                lines.push(text);
            }
            key = "";
        }
        rest = after;
    }
    lines
}

#[component]
pub fn Generator(project: Uuid) -> Element {
    let app = use_app();
    let mut prompt = use_signal(Prompt::default);
    let mut template = use_signal(|| None::<usize>);
    let job = use_signal(Paper::default);
    let resume = use_signal(Paper::default);
    let mut settings = use_signal(new_settings);
    let mut language = use_signal(|| "en".to_owned());
    let writer = use_writer();
    // Counts the results, so that each gets a card of its own.
    let mut result = use_signal(|| None::<(u32, InterviewInput)>);
    let mut round = use_signal(|| 0_u32);

    let generate = use_callback(move |()| {
        let request = GenerateRequest {
            project_id: project,
            brief: prompt.peek().text.clone(),
            kind: None,
            job_description: job.peek().text(),
            resume_text: resume.peek().text(),
            target_minutes: settings.peek().target_minutes,
            language: language.peek().clone(),
            settings: Some(settings.peek().clone()),
            revise: None,
        };
        result.set(None);
        writer.start(app, request, move |draft| {
            round += 1;
            result.set(Some((*round.peek(), draft)));
        });
    });
    let failure = writer.failure.read().clone();
    let error = |name: &str| failure.as_ref().and_then(|failure| failure.fields.get(name)).cloned();
    let is_empty = prompt.read().text.trim().is_empty();
    let is_reading = [job, resume].iter().any(|paper| *paper.read() == Paper::Reading);
    let value = settings();
    rsx! {
        form {
            onsubmit: move |event| {
                event.prevent_default();
                generate(());
            },
            Card {
                h2 { class: "flex items-center gap-2 text-lg",
                    Glyph { icon: Icon::Sparkles, size: 20 }
                    "AI Interview Generator"
                }
                p { class: "mt-1 text-soft", "Describe your goal in natural language and AI will create a complete interview structure for you." }
                div { class: "mt-5 grid gap-5",
                    div { class: "grid gap-2",
                        label { r#for: "interview-prompt", class: "font-medium", "What kind of interview do you need?" }
                        PromptBox { prompt, job, resume, onedit: move |()| template.set(None) }
                        if let Some(error) = error("brief") {
                            p { class: "text-xs text-danger", "{error}" }
                        }
                        div { class: "flex flex-wrap gap-1.5",
                            for (index , (name , icon , source)) in TEMPLATES.iter().copied().enumerate() {
                                button {
                                    key: "{name}",
                                    r#type: "button",
                                    "aria-pressed": template() == Some(index),
                                    class: "inline-flex items-center gap-1 rounded-full border border-line px-2.5 py-0.5 text-xs font-medium text-soft transition-colors hover:border-accent/40 hover:text-ink aria-pressed:border-accent aria-pressed:bg-tint aria-pressed:text-accent",
                                    onclick: move |_| {
                                        prompt.set(Prompt::template(source));
                                        template.set(Some(index));
                                    },
                                    Glyph { icon, size: 12 }
                                    "{name}"
                                }
                            }
                        }
                    }
                    div { class: "grid items-start gap-4 sm:grid-cols-3",
                        MinutesInput { label: "Duration (min)", hint: "", value: value.target_minutes, error: error("target_minutes"), onchange: move |minutes| settings.write().target_minutes = minutes }
                        LanguageSelect { value: language(), onchange: move |choice| language.set(choice) }
                        Pick { label: "Tone", value: value.ai_tone, onchange: move |tone: Tone| settings.write().ai_tone = tone }
                        Pick { label: "Follow-up Depth", value: value.follow_up_depth, onchange: move |depth: FollowUpDepth| settings.write().follow_up_depth = depth }
                    }
                    div { class: "grid gap-2",
                        p { class: "font-medium", "Communication Channels" }
                        ChannelSwitches { settings: value.clone(), onchange: move |value| settings.set(value) }
                    }
                    div { class: "grid gap-2",
                        p { class: "font-medium", "Anti-Cheating Mode" }
                        AntiCheatingSwitch { on: value.anti_cheating_enabled, onchange: move |on| settings.write().anti_cheating_enabled = on }
                    }
                    button { r#type: "submit", class: "magic", disabled: is_empty || is_reading || writer.is_busy(),
                        if writer.is_busy() {
                            Spinner {}
                            {writer.stage("Generating...")}
                        } else {
                            Glyph { icon: Icon::Sparkles }
                            "Generate Interview"
                        }
                    }
                    WriterProblem { writer }
                }
            }
        }
        if writer.is_busy() {
            div { class: "mt-6", Progress { writer } }
        }
        if let Some((round, draft)) = result() {
            Fresh { on: "{round}",
                Review { draft, settings, language, onagain: move |()| generate(()) }
            }
        }
    }
}

/// Why the AI could not write, with the way to its settings when those are the reason.
#[component]
fn WriterProblem(writer: Writer) -> Element {
    let app = use_app();
    let message = writer.failure.read().as_ref().map(|failure| failure.message.clone());
    let is_setup = message.as_ref().is_some_and(|message| message.contains("provider"));
    rsx! {
        Problem { message }
        if is_setup && app.can(Permission::ManageOrganization) {
            Link { to: Route::settings("ai"), class: "text-accent underline underline-offset-4", "Open AI provider settings" }
        }
    }
}

/// The description. A copy of the text lies under the field, shows the highlights and makes the
/// field as tall as the text.
#[component]
fn PromptBox(
    prompt: Signal<Prompt>,
    job: Signal<Paper>,
    resume: Signal<Paper>,
    onedit: EventHandler<()>,
) -> Element {
    let value = prompt();
    rsx! {
        div { class: "relative rounded-md border border-line bg-canvas transition-colors focus-within:border-accent hover:border-line-strong",
            div { class: "flex flex-wrap items-center gap-2 px-3 pt-2.5 empty:hidden",
                PaperChip { paper: job, icon: Icon::Briefcase, reading: "Extracting JD..." }
                PaperChip { paper: resume, icon: Icon::Document, reading: "Extracting resume..." }
            }
            div { class: "relative",
                div { class: "prompt-text min-h-32", "aria-hidden": "true",
                    for (index , (is_marked , text)) in value.pieces().into_iter().enumerate() {
                        span { key: "{index}", class: if is_marked { "rounded-sm bg-accent/15 text-accent" }, "{text}" }
                    }
                    // Without it, a line that was just started would not count.
                    "\u{200b}"
                }
                textarea {
                    id: "interview-prompt",
                    class: "prompt-text absolute inset-0 size-full resize-none overflow-hidden bg-transparent text-transparent caret-ink outline-none placeholder:text-soft/70",
                    placeholder: "e.g. I want to assess senior React developers for our fintech startup, focusing on system design and problem-solving skills...",
                    value: "{value.text}",
                    oninput: move |event| {
                        prompt.write().edit(event.value());
                        onedit.call(());
                    },
                }
            }
            div { class: "absolute right-3 bottom-2 flex items-center gap-1.5",
                PaperMenu { paper: job, icon: Icon::Briefcase, name: "JD", takes_links: true }
                PaperMenu { paper: resume, icon: Icon::Document, name: "Resume" }
            }
        }
    }
}

#[component]
fn PaperChip(paper: Signal<Paper>, icon: Icon, reading: &'static str) -> Element {
    let chip = "inline-flex items-center gap-2 rounded-lg bg-raised px-3 py-1.5 text-xs";
    let mut paper = paper;
    match paper() {
        Paper::None => rsx! {},
        Paper::Reading => rsx! {
            span { class: "{chip} text-soft", role: "status",
                Spinner {}
                "{reading}"
            }
        },
        Paper::Ready { name, .. } => rsx! {
            span { class: "{chip} font-medium",
                Glyph { icon: if name.starts_with("http") { Icon::Link } else { icon }, size: 14, class: "text-soft" }
                span { class: "max-w-48 truncate", title: "{name}", "{name}" }
                button {
                    r#type: "button",
                    class: "rounded-full p-0.5 text-soft hover:text-ink",
                    "aria-label": "Remove {name}",
                    onclick: move |_| paper.set(Paper::None),
                    Glyph { icon: Icon::Close, size: 12 }
                }
            }
        },
        Paper::Failed(message) => rsx! {
            span { class: "text-xs text-danger", role: "alert", "{message}" }
        },
    }
}

/// Adds or removes a job description or a resume.
#[component]
fn PaperMenu(
    paper: Signal<Paper>,
    icon: Icon,
    name: &'static str,
    #[props(default)] takes_links: bool,
) -> Element {
    let app = use_app();
    let mut paper = paper;
    let mut link = use_signal(String::new);
    // Started here and not in the menu, so that it goes on when the menu closes.
    let read_link = use_callback(move |()| {
        let url = link.take().trim().to_owned();
        if url.is_empty() {
            return;
        }
        paper.set(Paper::Reading);
        spawn(async move {
            let request = ReadLink { url: url.clone() };
            let result = app.api.post(&format!("/orgs/{}/documents/link", app.org()), &request).await;
            paper.write().take(url, result);
        });
    });
    let read_file = use_callback(move |(name, bytes): (String, Vec<u8>)| {
        paper.set(Paper::Reading);
        spawn(async move {
            let body = Body::File { name: name.clone(), bytes };
            let path = format!("/orgs/{}/documents/text", app.org());
            let result = app.api.call(reqwest::Method::POST, &path, body).await;
            paper.write().take(name, result);
        });
    });
    let has_text = matches!(&*paper.read(), Paper::Ready { .. });
    let color = if has_text { "bg-tint text-accent" } else { "text-soft hover:text-ink" };
    rsx! {
        Menu {
            label: "{name}",
            class: "rounded-full px-2.5 py-1 text-xs font-medium {color}",
            trigger: rsx! {
                if *paper.read() == Paper::Reading { Spinner {} } else { Glyph { icon, size: 14 } }
                "{name}"
            },
            if has_text {
                MenuItem { icon: Icon::Close, danger: true, onclick: move |()| paper.set(Paper::None), "Remove {name}" }
            } else {
                PaperSource { takes_links, link, onlink: move |()| read_link(()), onfile: read_file }
            }
        }
    }
}

#[component]
fn PaperSource(
    takes_links: bool,
    link: Signal<String>,
    onlink: EventHandler<()>,
    onfile: EventHandler<(String, Vec<u8>)>,
) -> Element {
    let menu = use_menu();
    let mut link = link;
    let send = move || {
        menu.close();
        onlink.call(());
    };
    rsx! {
        div { class: if takes_links { "w-64 p-1" } else { "w-44" },
            if takes_links {
                label { r#for: "job-link", class: "mb-1.5 block px-1 text-xs font-medium text-soft", "Paste JD link" }
                div { class: "flex items-center gap-1.5 rounded-md border border-line bg-canvas px-2 py-1.5 focus-within:border-accent",
                    Glyph { icon: Icon::Link, size: 14, class: "text-soft" }
                    input {
                        id: "job-link",
                        class: "min-w-0 flex-1 bg-transparent outline-none placeholder:text-soft/70",
                        placeholder: "https://...",
                        autofocus: true,
                        value: "{link}",
                        oninput: move |event| link.set(event.value()),
                        onkeydown: move |event| {
                            if event.key() == Key::Enter {
                                // The form around it would start the AI.
                                event.prevent_default();
                                send();
                            }
                        },
                    }
                    if !link.read().trim().is_empty() {
                        button { r#type: "button", class: "text-accent", "aria-label": "Read the link", onclick: move |_| send(),
                            Glyph { icon: Icon::ChevronRight }
                        }
                    }
                }
                div { class: "my-2 flex items-center gap-2 text-xs text-soft before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line", "or" }
            }
            FilePicker {
                label: "Upload PDF",
                accept: "application/pdf,.pdf",
                in_menu: true,
                onfile: move |file| {
                    menu.close();
                    onfile.call(file);
                },
            }
        }
    }
}

/// What the AI is doing right now.
#[component]
fn Progress(writer: Writer) -> Element {
    let lines = outline(&writer.text.read());
    let seconds = *writer.seconds.read();
    let is_thinking = writer.text.read().is_empty();
    rsx! {
        section {
            class: "grid gap-3 rounded-lg border border-dashed border-line bg-surface p-4 animate-in",
            onmounted: move |event| async move {
                let _ = event.scroll_to(ScrollBehavior::Smooth).await;
            },
            div { class: "flex items-center gap-2 text-xs font-medium text-soft",
                if is_thinking { Spinner {} } else { Glyph { icon: Icon::Check, size: 14 } }
                span { role: "status", if is_thinking { "Thinking..." } else { "Thinking complete" } }
                span { class: "ml-auto font-normal tabular-nums", "{seconds / 60}:{seconds % 60:02}" }
                Button { look: Look::Quiet, small: true, icon: Icon::Stop, onclick: move |_| writer.stop(), "Stop" }
            }
            if is_thinking && seconds >= 15 {
                p { class: "text-xs text-soft", "Free models can take a few minutes. You can leave this open and do something else." }
            }
            if !is_thinking {
                div {
                    p { class: "mb-1.5 flex items-center gap-2 text-xs font-medium text-soft",
                        Spinner {}
                        "Writing interview..."
                    }
                    // Reversed, so that it stays at its end while it grows.
                    div { class: "flex max-h-40 flex-col-reverse overflow-y-auto rounded-md bg-raised/60 px-3 py-2",
                        ol { class: "grid gap-1 text-xs leading-relaxed text-soft",
                            for (index , line) in lines.into_iter().enumerate() {
                                li { key: "{index}", class: "[overflow-wrap:anywhere]",
                                    if index > 0 { "{index}. " }
                                    "{line}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The result. It exists only here until it is accepted, and follows the settings in the form.
#[component]
fn Review(
    draft: InterviewInput,
    settings: ReadSignal<InterviewSettings>,
    language: ReadSignal<String>,
    onagain: EventHandler<()>,
) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let saving = use_action();
    let writer = use_writer();
    let mut draft = use_signal(|| draft);
    let mut wish = use_signal(String::new);
    let mut version = use_signal(|| 0_u32);
    // The AI picked a name and a personality. Everything else is up to the form.
    let current = move || {
        let mut value = tidy(draft.peek().clone());
        value.language = language.peek().clone();
        value.settings = InterviewSettings {
            ai_name: value.settings.ai_name.clone(),
            ai_persona: value.settings.ai_persona.clone(),
            ..settings.peek().clone()
        };
        value
    };
    let refine = move |_| {
        let current = current();
        let request = GenerateRequest {
            project_id: current.project_id,
            brief: wish.peek().clone(),
            kind: Some(current.kind),
            job_description: current.job_description.clone(),
            resume_text: String::new(),
            target_minutes: current.settings.target_minutes,
            language: current.language.clone(),
            settings: Some(current.settings.clone()),
            revise: Some(Box::new(current)),
        };
        writer.start(app, request, move |refined| {
            draft.set(refined);
            version += 1;
            wish.set(String::new());
            app.done("Questions updated.");
        });
    };
    let accept = move |_| {
        let input = current();
        if let Err(fields) = input.validate() {
            return saving.reject(Failure::invalid(fields));
        }
        saving.run(async move {
            let made: Interview = app.api.post(&format!("/orgs/{}/interviews", app.org()), &input).await?;
            // It is saved by now. If this fails, it stays a draft that can be published there.
            let publish = StatusRequest { status: InterviewStatus::Published };
            match app.api.put::<Interview>(&format!("/interviews/{}/status", made.id), &publish).await {
                Ok(_) => app.done("Interview created!"),
                Err(failure) => app.fail(&failure),
            }
            navigator.push(Route::interview(made.id, "sessions"));
            Ok(())
        });
    };
    let value = draft();
    let chosen = settings();
    let is_busy = writer.is_busy();
    rsx! {
        section {
            class: "mt-6 grid gap-6 rounded-lg border border-line bg-surface p-5 animate-in",
            onmounted: move |event| async move {
                let _ = event.scroll_to(ScrollBehavior::Smooth).await;
            },
            header {
                h2 { class: "text-xl [overflow-wrap:anywhere]", "{value.title}" }
                if !value.objective.is_empty() {
                    p { class: "mt-1 text-soft", "{value.objective}" }
                }
                div { class: "mt-3 flex flex-wrap gap-1.5",
                    for channel in chosen.channels() {
                        Badge { key: "{channel}", shade: Shade::Solid, "{channel.label()}" }
                    }
                    Badge { shade: Shade::Outline, "{chosen.ai_tone.label()}" }
                    if let Some(minutes) = chosen.target_minutes {
                        Badge { "~{minutes} min" }
                    }
                    Badge { {count(value.questions.len() as i64, "question")} }
                }
            }
            Fresh { on: "{version}",
                div {
                    SectionTitle { icon: Icon::Ordered, "Questions ({value.questions.len()})" }
                    QuestionCards { draft, errors: saving.errors(), readonly: is_busy }
                }
                div { class: "border-t border-line pt-5",
                    SectionTitle { icon: Icon::Target, "Assessment Criteria ({value.criteria.len()})" }
                    CriteriaCards { draft, errors: saving.errors(), readonly: is_busy }
                }
            }
            div { class: "border-t border-line pt-5",
                div { class: "grid gap-2 rounded-lg border border-line bg-raised/40 p-4",
                    SectionTitle { icon: Icon::Message, "Refine with AI" }
                    p { class: "-mt-2 text-xs text-soft", "Describe what you'd like to change and AI will update the questions." }
                    TextArea {
                        name: "What to change",
                        rows: 2,
                        placeholder: "e.g. \"Make the questions harder\", \"Add more behavioral questions\", \"Remove the ice-breaker\"...",
                        disabled: is_busy,
                        value: wish(),
                        oninput: move |text| wish.set(text),
                    }
                    div {
                        Button { small: true, icon: Icon::Sparkles, busy: is_busy, disabled: wish.read().trim().is_empty(), onclick: refine,
                            if is_busy { {writer.stage("Refining...")} } else { "Refine Questions" }
                        }
                    }
                    WriterProblem { writer }
                    if is_busy {
                        Progress { writer }
                    }
                }
            }
            div { class: "grid gap-4 border-t border-line pt-4",
                Problem { message: explain(saving) }
                div { class: "flex flex-wrap gap-3",
                    Button { icon: Icon::Check, busy: (saving.busy)(), disabled: is_busy || value.questions.is_empty(), onclick: accept, "Accept & Create" }
                    Button { look: Look::Secondary, icon: Icon::Refresh, disabled: is_busy || (saving.busy)(), onclick: move |_| onagain.call(()), "Regenerate All" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(prompt: &Prompt) -> Vec<&str> {
        assert_eq!(prompt.pieces().iter().map(|(_, text)| *text).collect::<String>(), prompt.text);
        prompt.pieces().into_iter().filter(|(is_marked, _)| *is_marked).map(|(_, text)| text).collect()
    }

    #[test]
    fn templates_mark_what_to_change() {
        for (_, _, source) in TEMPLATES {
            let prompt = Prompt::template(source);
            assert_eq!(prompt.marks.len(), source.matches('[').count());
            assert!(!prompt.text.contains(['[', ']']));
        }
        assert_eq!(marked(&Prompt::template("A [b c] d [e]")), ["b c", "e"]);
    }

    #[test]
    fn highlights_follow_the_text() {
        let start = Prompt::template("Ask [6] of [leads] now");
        let edited = |text: &str| {
            let mut prompt = start.clone();
            prompt.edit(text.to_owned());
            prompt
        };
        // Before, inside, instead of and across highlighted parts.
        assert_eq!(marked(&edited("Please ask 6 of leads now")), ["6", "leads"]);
        assert_eq!(marked(&edited("Ask 6 of tech léads now")), ["6", "tech léads"]);
        assert_eq!(marked(&edited("Ask 12 of leads now")), ["12", "leads"]);
        assert_eq!(marked(&edited("Ask 6 now")), ["6"]);
        assert_eq!(marked(&edited("Ask 6 of leads, now")), ["6", "leads"]);
        assert_eq!(marked(&edited("Ask 6 of leads now!")), ["6", "leads"]);
        assert!(marked(&edited("")).is_empty());
        assert!(marked(&edited("Something else")).is_empty());
    }

    #[test]
    fn no_edit_breaks_the_highlights() {
        let start = Prompt::template("[é1] [two]three [4]");
        let places: Vec<usize> =
            (0..=start.text.len()).filter(|at| start.text.is_char_boundary(*at)).collect();
        for (index, from) in places.iter().enumerate() {
            for to in &places[index..] {
                for typed in ["", "é", " ", "two", "é1 two", "[4]"] {
                    let mut prompt = start.clone();
                    prompt.edit(format!("{}{typed}{}", &start.text[..*from], &start.text[*to..]));
                    marked(&prompt);
                    prompt.edit(start.text.clone());
                    marked(&prompt);
                }
            }
        }
    }

    #[test]
    fn unfinished_json_already_has_an_outline() {
        let json = r#"{"title": "A \"B\"", "questions": [{"kind": "coding", "text": "One: two", "options": [{"label": "text"}]}, {"text": "Thr"#;
        assert_eq!(outline(json), ["A \"B\"", "One: two", "Thr"]);
        assert_eq!(outline(r#"{"title": "Half \"#), ["Half \\"]);
        assert!(outline("").is_empty());
    }
}
