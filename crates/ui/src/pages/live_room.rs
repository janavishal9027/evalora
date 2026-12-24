//! The interview itself: chat, voice or video, with a place to answer on screen.

use std::rc::Rc;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dioxus::document::Eval;
use dioxus::prelude::*;
use evalora_domain::api::{
    Answer, ExecutionResult, LiveQuestion, LiveSession, ReportEvent, RunCode, TurnAction, TurnRequest,
};
use evalora_domain::whiteboard::Editor;
use evalora_domain::{Channel, IntegrityEvent, Phase, QuestionKind, RecordingKind, Speaker};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::builder::kind_icon;
use super::session::{ExecutionView, Transcript};
use crate::api::{Body, Failure, Outcome};
use crate::components::{
    Badge, Button, CodeBlock, CodeEditor, Confirm, Empty, Fresh, Glyph, Icon, LinkButton, Look, Notice,
    Problem, Shade, Spinner, Whiteboard, known_language, use_id,
};
use crate::js;
use crate::route::Route;
use crate::shell::{Logo, Splash};
use crate::state::{Action, App, Tone, use_action, use_app};

/// Loaded by an audio worklet, which cannot read minified module wrappers.
/// Runs on the audio thread, which loads it separately from the other scripts.
const CAPTURE: &str = include_str!("../capture.js");
/// Losing the connection loses at most this much of a recording.
const SEGMENT_SECONDS: u32 = 60;
const TRANSCRIPT: &str = "live-transcript";

#[component]
pub fn LiveRoom() -> Element {
    let app = use_app();
    let mut attempt = use_signal(|| 0_u32);
    let found = use_resource(move || async move {
        attempt();
        let token = js::ask::<Option<String>>("get", ["live"]).await.flatten()?;
        let back = js::ask::<Option<String>>("get", ["live.back"]).await.flatten().unwrap_or_default();
        let session = app.api.live::<LiveSession>(Method::GET, "/live", Some(&token), Body::Empty).await;
        Some((token, back, session))
    });
    let state = found.read().clone();
    match state {
        None => rsx! { Splash {} },
        Some(Some((token, back, Ok(session)))) => rsx! { Room { token, back, session } },
        Some(result) => {
            // Without a connection the interview is still there. Without a valid token it is not.
            let problem = result.and_then(|(_, _, session)| session.err());
            let problem = problem.filter(|failure| failure.code != "unauthorized");
            if problem.is_none() {
                js::tell("set", ("live", ()));
            }
            rsx! {
                document::Title { "Interview · Evalora" }
                main { class: "mx-auto max-w-lg px-4 py-24",
                    if let Some(failure) = problem {
                        Empty { icon: Icon::Interviews, title: "Your interview could not be loaded", text: failure.message,
                            Button { icon: Icon::Refresh, onclick: move |_| attempt += 1, "Try again" }
                        }
                    } else {
                        Empty { icon: Icon::Interviews, title: "No interview is open", text: "Open your invitation or interview link again to start or continue.",
                            LinkButton { to: Route::OpenLink {}, look: Look::Secondary, "Open a link" }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Default, Deserialize)]
struct Devices {
    camera: bool,
    microphone: bool,
    error: String,
}

/// What the voice connection reports. Unknown messages are ignored.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Heard {
    State {
        session: Box<LiveSession>,
    },
    Connection {
        state: String,
        #[serde(default)]
        again: bool,
    },
    Playback {
        playing: bool,
    },
    SpeechStarted,
    Transcript {
        text: String,
    },
    Thinking,
    Delta {
        text: String,
    },
    Unheard,
    Error {
        message: String,
    },
    #[serde(other)]
    Other,
}

/// Everything the parts of the room share.
#[derive(Clone, Copy, PartialEq)]
struct Talk {
    app: App,
    token: CopyValue<Rc<str>>,
    session: Signal<LiveSession>,
    /// The interviewer's words while they arrive.
    streaming: Signal<String>,
    /// The candidate's words until the server has stored them.
    said: Signal<String>,
    thinking: Signal<bool>,
    hearing: Signal<bool>,
    speaking: Signal<bool>,
    voice: Signal<Option<Eval>>,
    /// Empty while everything is fine.
    connection: Signal<String>,
    /// An on-screen answer that is not saved yet.
    unsaved: CopyValue<Option<(Uuid, Answer)>>,
    turn: Action,
}

impl Talk {
    async fn call<T: serde::de::DeserializeOwned>(
        self,
        method: Method,
        path: &str,
        body: Body,
    ) -> Outcome<T> {
        let (app, token) = (self.app, self.token.peek().clone());
        app.api.live(method, path, Some(&token), body).await
    }

    fn update(mut self, session: LiveSession) {
        self.session.set(session);
        self.streaming.set(String::new());
        self.said.set(String::new());
        self.thinking.set(false);
        self.follow();
    }

    fn follow(self) {
        spawn(async {
            js::sleep(40).await;
            js::tell("follow", [TRANSCRIPT]);
        });
    }

    /// Saves the on-screen answer, so the interviewer sees the newest one.
    async fn flush(mut self) -> Outcome<()> {
        let Some((question, answer)) = self.unsaved.write().take() else { return Ok(()) };
        let saved =
            self.call(Method::PUT, &format!("/live/answer?question={question}"), Body::json(&answer)).await;
        if saved.is_err() && self.unsaved.peek().is_none() {
            self.unsaved.set(Some((question, answer)));
        }
        saved
    }

    fn act(mut self, action: TurnAction, content: String) {
        let voice = *self.voice.peek();
        if !self.said.peek().is_empty() || *self.thinking.peek() {
            return;
        }
        self.turn.run(async move {
            self.flush().await?;
            if let Some(voice) = voice {
                let message = match action {
                    TurnAction::Next => json!({ "type": "next" }),
                    TurnAction::Previous => json!({ "type": "previous" }),
                    // The voice conversation needs words, even when the answer is on screen.
                    TurnAction::Reply if content.is_empty() => {
                        json!({ "type": "text", "content": "I've answered on screen." })
                    }
                    TurnAction::Reply => json!({ "type": "text", "content": content }),
                };
                return voice
                    .send(message)
                    .map_err(|_| Failure::new("The voice connection was lost. Send your answer again."));
            }
            self.thinking.set(true);
            self.said.set(content.clone());
            self.follow();
            let (app, token) = (self.app, self.token.peek().clone());
            let mut streaming = self.streaming;
            let request = TurnRequest { action, content };
            let result =
                app.api.stream_turn(&token, &request, move |words| streaming.write().push_str(words)).await;
            match result {
                Ok(session) => self.update(session),
                Err(failure) => {
                    // The server may have stored the turn before the connection broke.
                    let session = self.call::<LiveSession>(Method::GET, "/live", Body::Empty).await;
                    match session {
                        Ok(session) => self.update(session),
                        Err(_) => {
                            self.thinking.set(false);
                            self.streaming.set(String::new());
                            self.said.set(String::new());
                        }
                    }
                    return Err(failure);
                }
            }
            Ok(())
        });
    }

    /// Ends the interview now, with everything answered so far.
    async fn complete(self) -> Outcome<()> {
        self.flush().await?;
        let session = self.call::<LiveSession>(Method::POST, "/live/complete", Body::Empty).await?;
        let mut speaking = self.speaking;
        speaking.set(false);
        self.update(session);
        Ok(())
    }

    /// Notes an integrity signal, when the interview collects them.
    fn note(self, kind: IntegrityEvent, detail: &str) {
        if self.session.peek().interview.integrity_enabled {
            let event = ReportEvent { kind, detail: detail.to_owned() };
            spawn(async move {
                let _: Outcome<()> = self.call(Method::POST, "/live/events", Body::json(&event)).await;
            });
        }
    }

    fn completed(self) -> bool {
        self.session.read().phase == Phase::Completed
    }
}

#[component]
fn Room(token: String, back: String, session: LiveSession) -> Element {
    let app = use_app();
    let channel = session.channel;
    let turn = use_action();
    let talk = Talk {
        app,
        token: use_hook(|| CopyValue::new(token.into())),
        session: use_signal(|| session),
        streaming: use_signal(String::new),
        said: use_signal(String::new),
        thinking: use_signal(|| false),
        hearing: use_signal(|| false),
        speaking: use_signal(|| false),
        voice: use_signal(|| None),
        connection: use_signal(String::new),
        unsaved: use_hook(|| CopyValue::new(None)),
        turn,
    };
    let mut joined = use_signal(|| channel == Channel::Chat);
    let mut devices = use_signal(Devices::default);
    let recording = use_signal(|| false);
    let outside = use_signal(|| false);
    let observers = use_signal(|| 0_u32);
    use_drop(|| {
        for name in ["voice", "record", "broadcast", "monitor", "screen", "level"] {
            js::stop(name);
        }
        js::tell("closeMedia", ());
        js::tell("leaveFullscreen", ());
    });

    // Begin when the candidate is in the room, and wind down when the interview ends.
    use_effect(move || {
        if !joined() || talk.session.peek().phase == Phase::Completed {
            return;
        }
        let have = devices.peek();
        if talk.session.peek().interview.integrity_enabled {
            spawn(watch(talk, outside));
            if channel != Channel::Chat && !have.microphone {
                talk.note(IntegrityEvent::MicrophoneOff, "not available when joining");
            }
            if channel == Channel::Video && !have.camera {
                talk.note(IntegrityEvent::CameraOff, "not available when joining");
            }
        }
        if channel == Channel::Chat {
            if talk.session.peek().phase == Phase::Greeting {
                talk.act(TurnAction::Reply, String::new());
            }
            talk.follow();
            return;
        }
        spawn(converse(talk));
        if talk.session.peek().interview.recording_enabled && (have.camera || have.microphone) {
            spawn(record(talk, channel == Channel::Video && have.camera, recording));
        }
        if channel == Channel::Video {
            spawn(broadcast(talk, observers));
        }
    });
    use_effect(move || {
        if talk.completed() && !*talk.speaking.read() {
            // The last segment is uploaded after the recorder stops.
            for name in ["voice", "record", "broadcast", "monitor", "screen", "level"] {
                js::stop(name);
            }
            js::tell("leaveFullscreen", ());
            js::tell("set", ("live", ()));
            spawn(async move {
                while recording() {
                    js::sleep(200).await;
                }
                js::tell("closeMedia", ());
            });
        }
    });

    let title = talk.session.read().interview.title.clone();
    rsx! {
        document::Title { "{title} · Evalora" }
        if talk.completed() && !(talk.speaking)() {
            Finished { talk, back, saving: recording() }
        } else if !joined() {
            Lobby { talk, onjoin: move |have| { devices.set(have); joined.set(true); } }
        } else {
            Stage { talk, recording: recording(), outside, observers: observers(), onreconnect: move |()| { spawn(converse(talk)); } }
        }
    }
}

/// Runs the voice connection and applies what it reports.
async fn converse(mut talk: Talk) {
    let (app, token) = (talk.app, talk.token.peek().clone());
    let (language, hears) = {
        let session = talk.session.peek();
        (session.interview.language.clone(), session.speech_to_text)
    };
    let mut eval = js::open(
        "voice",
        [json!({
            "url": app.api.socket_url("/live/voice"), "token": &*token, "worklet": CAPTURE,
            "language": language, "hears": hears,
        })],
    );
    talk.voice.set(Some(eval));
    while let Ok(message) = eval.recv::<Heard>().await {
        match message {
            Heard::State { session } => {
                talk.update(*session);
                // A spoken answer can move the interview on before the screen's answer is saved.
                spawn(async move {
                    if let Err(failure) = talk.flush().await {
                        app.fail(&failure);
                    }
                });
            }
            Heard::Connection { state, again } => {
                if again {
                    talk.note(IntegrityEvent::Reconnected, "");
                }
                let offline = state == "offline";
                talk.connection.set(if state == "online" { String::new() } else { state });
                if offline {
                    // Typing still works without the socket, and a button starts this again.
                    js::stop("voice");
                    break;
                }
            }
            Heard::Playback { playing } => talk.speaking.set(playing),
            Heard::SpeechStarted => talk.hearing.set(true),
            Heard::Transcript { text } => {
                talk.hearing.set(false);
                let mut said = talk.said.write();
                if !said.is_empty() {
                    said.push(' ');
                }
                said.push_str(&text);
                drop(said);
                talk.follow();
            }
            Heard::Thinking => talk.thinking.set(true),
            Heard::Delta { text } => {
                talk.thinking.set(false);
                talk.streaming.write().push_str(&text);
                talk.follow();
            }
            Heard::Unheard => {
                app.toast(Tone::Bad, "Your interviewer can't hear you here. Type your answers instead.")
            }
            Heard::Error { message } => {
                talk.hearing.set(false);
                talk.thinking.set(false);
                app.toast(Tone::Bad, message);
            }
            Heard::Other => {}
        }
    }
    talk.voice.set(None);
    talk.thinking.set(false);
    talk.hearing.set(false);
    talk.speaking.set(false);
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Segment {
    r#type: String,
    data: String,
    done: bool,
    error: String,
}

/// Uploads the recording piece by piece. `active` stays on until the last piece is stored.
async fn record(talk: Talk, video: bool, mut active: Signal<bool>) {
    active.set(true);
    let app = talk.app;
    let kind = if video { RecordingKind::Video } else { RecordingKind::Audio };
    let path = format!("/live/recordings?kind={kind}");
    let mut eval = js::open("record", [json!({ "video": video, "seconds": SEGMENT_SECONDS })]);
    while let Ok(segment) = eval.recv::<Segment>().await {
        if segment.done {
            break;
        }
        if !segment.error.is_empty() {
            app.toast(Tone::Bad, segment.error);
            break;
        }
        let bytes = BASE64_STANDARD.decode(segment.data).unwrap_or_default();
        let content_type = segment.r#type.split(';').next().unwrap_or_default().to_owned();
        for wait in [500, 2_000, 8_000, 0] {
            let body = Body::Raw { content_type: content_type.clone(), bytes: bytes.clone() };
            match talk.call::<()>(Method::POST, &path, body).await {
                Ok(()) => break,
                Err(failure) if wait == 0 || failure.code != "offline" => {
                    app.toast(
                        Tone::Bad,
                        format!("Part of the recording could not be saved. {}", failure.message),
                    );
                    break;
                }
                Err(_) => js::sleep(wait).await,
            }
        }
    }
    active.set(false);
}

#[derive(Deserialize)]
struct Observers {
    observers: u32,
}

/// Lets the team watch, and counts who does.
async fn broadcast(talk: Talk, mut observers: Signal<u32>) {
    let (app, token) = (talk.app, talk.token.peek().clone());
    let mut eval =
        js::open("broadcast", [json!({ "url": app.api.socket_url("/live/signal"), "token": &*token })]);
    while let Ok(message) = eval.recv::<Observers>().await {
        observers.set(message.observers);
    }
}

/// Reports integrity signals. The start page listed them, and the candidate agreed.
async fn watch(talk: Talk, mut outside: Signal<bool>) {
    let fullscreen = talk.session.peek().interview.require_fullscreen;
    let mut eval = js::open("monitor", [json!({ "fullscreen": fullscreen })]);
    while let Ok(event) = eval.recv::<ReportEvent>().await {
        if event.kind == IntegrityEvent::FullscreenExit {
            outside.set(true);
        }
        talk.note(event.kind, &event.detail);
    }
}

/// Checks devices before the interview. Joining needs a click, or web views block sound.
#[component]
fn Lobby(talk: Talk, onjoin: EventHandler<Devices>) -> Element {
    let session = talk.session.read();
    let video = session.channel == Channel::Video;
    let view = use_id();
    let mut have = use_signal(|| None::<Devices>);
    let mut level = use_signal(|| 0.0_f64);
    let own = view.clone();
    let check = move || {
        let own = own.clone();
        have.set(None);
        spawn(async move {
            let devices = js::ask::<Devices>("openMedia", (video, true)).await.unwrap_or_default();
            let microphone = devices.microphone;
            have.set(Some(devices));
            js::tell("attach", [own]);
            if microphone {
                let mut eval = js::open("level", ());
                while let Ok(value) = eval.recv::<f64>().await {
                    level.set(value);
                }
            }
        });
    };
    let mut again = check.clone();
    use_hook(check);
    let state = have.read();
    let devices = state.as_ref();
    let status = |ok: bool, name: &str| {
        rsx! {
            li { class: "flex items-center gap-2",
                Glyph { icon: if ok { Icon::Check } else { Icon::Close }, class: if ok { "text-good" } else { "text-danger" } }
                "{name}: " if ok { "ready" } else { "not available" }
            }
        }
    };
    rsx! {
        main { class: "mx-auto max-w-xl px-4 py-10 md:py-16",
            Logo {}
            h1 { class: "mt-8 text-2xl", "Check your devices" }
            p { class: "mt-1 text-soft", "{session.interview.ai_name} will speak first. Answer out loud when they finish. You can interrupt, type instead, or ask for a question to be repeated." }
            div { class: "mt-6 rounded-lg border border-line bg-surface p-5",
                if video {
                    video { id: "{view}", class: "mb-4 aspect-video w-full -scale-x-100 rounded-md bg-black object-cover", muted: true, "playsinline": true, "aria-label": "Your camera" }
                }
                match devices {
                    None => rsx! { p { class: "flex items-center gap-2 text-soft", Spinner {} "Waiting for permission to use your devices…" } },
                    Some(devices) => rsx! {
                        ul { class: "grid gap-2",
                            {status(devices.microphone, "Microphone")}
                            if video { {status(devices.camera, "Camera")} }
                        }
                        if devices.microphone {
                            div { class: "mt-4 flex items-center gap-3",
                                Glyph { icon: Icon::Mic, class: "text-soft" }
                                div { class: "h-2 flex-1 overflow-hidden rounded-full bg-raised", role: "meter", "aria-label": "Microphone level", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": "{level() * 100.0:.0}",
                                    div { class: "h-full rounded-full bg-good transition-[width] duration-150", style: "width:{level() * 100.0:.0}%" }
                                }
                            }
                            p { class: "mt-1 text-xs text-soft", "Say something. The bar should move." }
                        }
                        if !devices.error.is_empty() {
                            div { class: "mt-4", Notice { shade: Shade::Warn, "{devices.error}" if !devices.microphone { " You can also join and type your answers." } } }
                        }
                    },
                }
            }
            if session.interview.recording_enabled {
                div { class: "mt-4", Notice { icon: Icon::Camera, "Recording starts when you join." } }
            }
            div { class: "mt-6 flex flex-wrap gap-3",
                Button {
                    icon: Icon::Phone,
                    disabled: devices.is_none(),
                    onclick: move |_| { js::stop("level"); if let Some(devices) = have.take() { onjoin.call(devices); } },
                    "Join interview"
                }
                if devices.is_some_and(|devices| !devices.error.is_empty()) {
                    Button { look: Look::Secondary, icon: Icon::Refresh, onclick: move |_| again(), "Try again" }
                }
            }
        }
    }
}

#[component]
fn Stage(
    talk: Talk,
    recording: bool,
    outside: Signal<bool>,
    observers: u32,
    onreconnect: EventHandler<()>,
) -> Element {
    let app = use_app();
    let mut outside = outside;
    let mut leaving = use_signal(|| false);
    let ending = use_action();
    let session = talk.session.read();
    let channel = session.channel;
    let question = session.question.clone();
    let on_screen = question.as_ref().filter(|question| answered_on_screen(question)).cloned();
    let spoken = channel != Channel::Chat;
    let split = spoken || on_screen.is_some();
    let number = (session.question_index + 1).min(session.question_count);
    let done = if session.phase == Phase::Asking { session.question_index } else { 0 };
    let connection = (talk.connection)();
    rsx! {
        div { class: "flex h-dvh flex-col",
            header { class: "border-b border-line px-4 py-3 md:px-6",
                div { class: "flex flex-wrap items-center gap-2",
                    h1 { class: "min-w-0 flex-1 truncate text-base", "{session.interview.title}" }
                    if recording {
                        Badge { shade: Shade::Bad, span { class: "size-2 animate-shimmer rounded-full bg-danger" } "Recording" }
                    }
                    if observers > 0 {
                        Badge { shade: Shade::Accent, icon: Icon::Eye, "The team is watching" }
                    }
                    if !connection.is_empty() {
                        if connection == "offline" {
                            Button { look: Look::Secondary, small: true, icon: Icon::Refresh, onclick: move |_| onreconnect.call(()), "Reconnect voice" }
                        } else {
                            Badge { shade: Shade::Warn, icon: Icon::Refresh, "Connecting…" }
                        }
                    }
                    if outside() {
                        Button {
                            look: Look::Secondary, small: true, icon: Icon::Expand,
                            onclick: move |_| { spawn(async move { if js::ask::<bool>("fullscreen", ()).await == Some(true) { outside.set(false); } }); },
                            "Back to full screen"
                        }
                    }
                    if session.phase == Phase::Asking {
                        span { class: "text-xs text-soft tabular-nums", "Question {number} of {session.question_count}" }
                    }
                    Button { look: Look::Secondary, small: true, icon: Icon::LogOut, onclick: move |_| leaving.set(true), "End" }
                }
                div { class: "mt-3 h-1 rounded-full bg-raised", role: "progressbar", "aria-label": "Interview progress", "aria-valuemin": "0", "aria-valuemax": "{session.question_count}", "aria-valuenow": "{done}",
                    div { class: "h-full rounded-full bg-accent transition-[width] duration-500", style: "width:{done * 100 / session.question_count.max(1)}%" }
                }
            }
            div { class: if split { "grid min-h-0 flex-1 grid-rows-[auto_1fr] overflow-y-auto lg:grid-cols-[1fr_25rem] lg:grid-rows-1 lg:overflow-hidden" } else { "mx-auto flex min-h-0 w-full max-w-3xl flex-1 flex-col" },
                if !split {
                    if let Some(question) = question.clone() {
                        div { class: "px-4 pt-4 md:px-6", QuestionCard { question } }
                    }
                }
                if split {
                    section { class: "min-h-0 space-y-4 p-4 md:p-6 lg:overflow-y-auto", "aria-label": "Question",
                        if spoken {
                            Interviewer { talk, video: channel == Channel::Video, compact: on_screen.is_some() }
                        }
                        if let Some(question) = question {
                            QuestionCard { question: question.clone() }
                            if let Some(question) = on_screen {
                                Fresh { on: "{question.id}",
                                    Workspace { talk, question, saved: session.answer.clone().unwrap_or_default() }
                                }
                            }
                        }
                    }
                }
                section { class: if split { "flex min-h-80 flex-col border-t border-line lg:min-h-0 lg:border-t-0 lg:border-l" } else { "flex min-h-0 flex-1 flex-col" }, "aria-label": "Conversation",
                    Conversation { talk }
                }
            }
        }
        if leaving() {
            Confirm {
                title: "End the interview?",
                text: "You can't return to it afterwards. Everything you have answered so far is sent.",
                action: "End interview",
                busy: (ending.busy)(),
                onclose: move |()| leaving.set(false),
                onconfirm: move |()| ending.run(async move {
                    if let Err(failure) = talk.complete().await {
                        app.fail(&failure);
                    }
                    leaving.set(false);
                    Ok(())
                }),
            }
        }
    }
}

/// Who is talking, and the candidate's camera and controls.
#[component]
fn Interviewer(talk: Talk, video: bool, compact: bool) -> Element {
    let app = use_app();
    let view = use_id();
    let mut muted = use_signal(|| false);
    let mut hidden = use_signal(|| false);
    let mut sharing = use_signal(|| false);
    let name = talk.session.read().interview.ai_name.clone();
    let (speaking, hearing, thinking) = ((talk.speaking)(), (talk.hearing)(), (talk.thinking)());
    let state = if speaking {
        "Speaking"
    } else if hearing {
        "Hearing you"
    } else if thinking {
        "Thinking"
    } else if muted() {
        "You are muted"
    } else {
        "Listening"
    };
    let asking = talk.session.read().phase == Phase::Asking;
    let first = talk.session.read().question_index == 0;
    let share = move |_| {
        if sharing() {
            js::stop("screen");
            return;
        }
        let mut eval = js::open("shareScreen", ());
        spawn(async move {
            while let Ok(state) = eval.recv::<String>().await {
                match state.as_str() {
                    "started" => sharing.set(true),
                    "ended" => {
                        sharing.set(false);
                        talk.note(IntegrityEvent::ScreenShareOff, "");
                    }
                    _ => app.toast(Tone::Bad, "Screen sharing did not start."),
                }
            }
        });
    };
    rsx! {
        div { class: "rounded-lg border border-line bg-surface p-5",
            div { class: if compact || !video { "flex flex-wrap items-center gap-5" } else { "grid items-center gap-5 md:grid-cols-2" },
                div { class: "flex flex-1 items-center gap-4",
                    span { class: "grid size-16 shrink-0 place-items-center rounded-full bg-tint text-accent", Glyph { icon: Icon::Bot, size: 28 } }
                    div {
                        p { class: "font-display text-lg font-semibold", "{name}" }
                        p { class: "text-xs text-soft", "AI interviewer" }
                        div { class: "mt-2 flex h-6 items-center gap-2 text-soft", role: "status",
                            if speaking || hearing {
                                span { class: "flex h-5 items-center gap-0.5", "aria-hidden": "true",
                                    for index in 0..5 {
                                        span { key: "{index}", class: if speaking { "h-full w-1 animate-wave rounded-full bg-accent" } else { "h-full w-1 animate-wave rounded-full bg-good" }, style: "animation-delay:{index * 120}ms" }
                                    }
                                }
                            } else if thinking {
                                Spinner {}
                            }
                            "{state}"
                        }
                    }
                }
                if video {
                    video {
                        id: "{view}",
                        class: if compact { "aspect-video w-44 -scale-x-100 rounded-md bg-black object-cover" } else { "aspect-video w-full -scale-x-100 rounded-md bg-black object-cover" },
                        muted: true,
                        "playsinline": true,
                        "aria-label": "Your camera",
                        onmounted: { let view = view.clone(); move |_| js::tell("attach", [view.clone()]) },
                    }
                }
            }
            div { class: "mt-5 flex flex-wrap gap-2 border-t border-line pt-4",
                Button {
                    look: if muted() { Look::Danger } else { Look::Secondary }, small: true,
                    icon: if muted() { Icon::MicOff } else { Icon::Mic },
                    onclick: move |_| {
                        let now = !muted();
                        muted.set(now);
                        js::tell("toggle", ("audio", !now));
                        if let Some(voice) = *talk.voice.peek() { let _ = voice.send(json!({ "mute": now })); }
                        if now { talk.note(IntegrityEvent::MicrophoneOff, "muted by the candidate"); }
                    },
                    if muted() { "Unmute" } else { "Mute" }
                }
                if video {
                    Button {
                        look: if hidden() { Look::Danger } else { Look::Secondary }, small: true,
                        icon: if hidden() { Icon::CameraOff } else { Icon::Camera },
                        onclick: move |_| {
                            let now = !hidden();
                            hidden.set(now);
                            js::tell("toggle", ("video", !now));
                            if now { talk.note(IntegrityEvent::CameraOff, "turned off by the candidate"); }
                        },
                        if hidden() { "Turn camera on" } else { "Turn camera off" }
                    }
                    Button { look: if sharing() { Look::Primary } else { Look::Secondary }, small: true, icon: Icon::Monitor, onclick: share, if sharing() { "Stop sharing" } else { "Share screen" } }
                }
                span { class: "flex-1" }
                Button { look: Look::Quiet, small: true, icon: Icon::Previous, disabled: !asking || first || thinking, onclick: move |_| talk.act(TurnAction::Previous, String::new()), "Previous" }
                Button { look: Look::Quiet, small: true, icon: Icon::Next, disabled: !asking || thinking, onclick: move |_| talk.act(TurnAction::Next, String::new()), "Skip question" }
            }
        }
    }
}

fn answered_on_screen(question: &LiveQuestion) -> bool {
    question.kind.is_choice() || question.kind == QuestionKind::Coding || question.kind.uses_whiteboard()
}

#[component]
fn QuestionCard(question: LiveQuestion) -> Element {
    rsx! {
        div { class: "rounded-lg border border-line bg-surface p-5",
            p { class: "mb-2 flex items-center gap-2 text-xs text-soft",
                Glyph { icon: kind_icon(question.kind), class: "text-accent" }
                "{question.kind.label()}"
                if !question.section.is_empty() { " · {question.section}" }
            }
            p { class: "font-display text-lg leading-snug font-medium [overflow-wrap:anywhere]", "{question.text}" }
            if !question.description.is_empty() {
                p { class: "prose-text mt-2 text-soft", "{question.description}" }
            }
        }
    }
}

/// Choices, code or a drawing. Changes are saved shortly after they are made.
#[component]
fn Workspace(talk: Talk, question: LiveQuestion, saved: Answer) -> Element {
    let app = use_app();
    let id = question.id;
    let mut selected = use_signal(|| saved.selected_options.clone());
    let code =
        use_signal(|| if saved.code.is_empty() { question.starter_code.clone() } else { saved.code.clone() });
    let language = use_signal(|| {
        let chosen =
            if saved.code_language.is_empty() { &question.starter_language } else { &saved.code_language };
        known_language(chosen).to_owned()
    });
    let board = use_signal(|| Editor::new(saved.whiteboard.clone().unwrap_or_default()));
    let mut result = use_signal(|| saved.execution.clone());
    let mut edits = use_signal(|| 0_u32);
    let mut status = use_signal(|| "");
    let running = use_action();
    let mut touched = move || {
        let whiteboard = board.peek().board().clone();
        let answer = Answer {
            selected_options: selected.peek().clone(),
            code: code.peek().clone(),
            code_language: language.peek().clone(),
            whiteboard: (!whiteboard.is_empty()).then_some(whiteboard),
            execution: None,
        };
        let mut unsaved = talk.unsaved;
        unsaved.set(Some((id, answer)));
        let turn = *edits.peek() + 1;
        edits.set(turn);
        status.set("Saving…");
        spawn(async move {
            js::sleep(900).await;
            if *edits.peek() == turn {
                match talk.flush().await {
                    Ok(()) => status.set("Saved"),
                    Err(failure) => {
                        status.set("Not saved");
                        app.fail(&failure);
                    }
                }
            }
        });
    };
    // The editor changes its signals directly, so notice the changes here.
    let original = question.clone();
    use_effect(move || {
        let unchanged = question_start(&saved, &code.read(), &language.read(), &original);
        if !unchanged || *edits.peek() > 0 {
            touched();
        }
    });
    let can_run = talk.session.read().code_execution;
    let waiting = (talk.thinking)() || (talk.turn.busy)();
    let kind = question.kind;
    let many = kind == QuestionKind::MultipleChoice;
    rsx! {
        if kind.is_choice() {
            div { class: "grid gap-2", role: if many { "group" } else { "radiogroup" }, "aria-label": "Options",
                for (index , option) in question.options.iter().cloned().enumerate() {
                    {
                        let index = index as i32;
                        let on = selected.read().contains(&index);
                        rsx! {
                            button {
                                key: "{index}",
                                r#type: "button",
                                role: if many { "checkbox" } else { "radio" },
                                "aria-checked": on,
                                class: "flex items-center gap-3 rounded-lg border border-line bg-surface px-4 py-3 text-left transition-colors hover:border-line-strong aria-checked:border-accent aria-checked:bg-tint",
                                onclick: move |_| {
                                    let mut choices = selected.write();
                                    if !many {
                                        *choices = vec![index];
                                    } else if on {
                                        choices.retain(|other| *other != index);
                                    } else {
                                        choices.push(index);
                                        choices.sort_unstable();
                                    }
                                    drop(choices);
                                    touched();
                                },
                                span { class: if many { "grid size-5 shrink-0 place-items-center rounded border border-line-strong" } else { "grid size-5 shrink-0 place-items-center rounded-full border border-line-strong" },
                                    if on { Glyph { icon: Icon::Check, size: 14, class: "text-accent" } }
                                }
                                "{option}"
                            }
                        }
                    }
                }
            }
        }
        if kind == QuestionKind::Coding {
            for (index , (input , output)) in question.sample_cases.iter().cloned().enumerate() {
                details { key: "{index}", class: "rounded-lg border border-line bg-surface px-4 py-2",
                    summary { class: "font-medium", "Example {index + 1}" }
                    div { class: "mt-2 grid gap-2 pb-2 md:grid-cols-2",
                        CodeBlock { language: "Input", code: input }
                        CodeBlock { language: "Expected output", code: output }
                    }
                }
            }
            div { class: "h-[26rem]",
                CodeEditor { code, language,
                    if can_run {
                        Button {
                            look: Look::Secondary, small: true, icon: Icon::Play, busy: (running.busy)(),
                            onclick: move |_| running.run(async move {
                                talk.flush().await?;
                                let request = RunCode { code: code.peek().clone(), language: language.peek().clone(), stdin: None };
                                let output: ExecutionResult = talk.call(Method::POST, "/live/run-code", Body::json(&request)).await?;
                                result.set(Some(output));
                                Ok(())
                            }),
                            "Run code"
                        }
                    }
                }
            }
            Problem { message: running.message() }
            if let Some(result) = result() {
                ExecutionView { result }
            }
        }
        if kind.uses_whiteboard() {
            Whiteboard { editor: board, onchange: move |()| touched() }
        }
        div { class: "flex flex-wrap items-center justify-end gap-3",
            span { class: "text-xs text-soft", role: "status", "{status}" }
            Button { icon: Icon::Check, busy: waiting, onclick: move |_| talk.act(TurnAction::Reply, String::new()), "Submit answer" }
        }
    }
}

/// Whether the code is still what the question started with or what was saved.
fn question_start(saved: &Answer, code: &str, language: &str, question: &LiveQuestion) -> bool {
    let start = if saved.code.is_empty() { &question.starter_code } else { &saved.code };
    let first =
        if saved.code_language.is_empty() { &question.starter_language } else { &saved.code_language };
    code == start && language == known_language(first)
}

#[component]
fn Conversation(talk: Talk) -> Element {
    let mut text = use_signal(String::new);
    let session = talk.session.read();
    let (streaming, said, thinking) = ((talk.streaming)(), (talk.said)(), (talk.thinking)());
    let asking = session.phase == Phase::Asking;
    let chat = session.channel == Channel::Chat;
    let on_screen = session.question.as_ref().is_some_and(answered_on_screen);
    let mut send = move || {
        let words = text.peek().trim().to_owned();
        if !words.is_empty() && !*talk.thinking.peek() {
            text.set(String::new());
            talk.act(TurnAction::Reply, words);
        }
    };
    rsx! {
        div { id: TRANSCRIPT, class: "min-h-0 flex-1 overflow-y-auto p-4 md:p-6", "aria-live": "polite",
            if session.scripted {
                p { class: "mb-4 text-xs text-soft", "Questions follow a prepared script. No AI model is connected right now." }
            }
            Transcript { messages: session.messages.clone(), candidate: "You" }
            div { class: "mt-4 grid gap-4 empty:hidden",
                if !said.is_empty() {
                    Saying { speaker: Speaker::Candidate, text: said }
                }
                if !streaming.is_empty() {
                    Saying { speaker: Speaker::Interviewer, text: streaming }
                } else if thinking {
                    p { class: "flex items-center gap-2 text-soft", Spinner {} "{session.interview.ai_name} is thinking…" }
                }
            }
        }
        if session.phase == Phase::Closing {
            div { class: "flex flex-wrap items-center justify-between gap-3 border-t border-line bg-tint px-4 py-3",
                p { "That was the last question. Add anything you like, or finish here." }
                Button { small: true, icon: Icon::Check, disabled: thinking, busy: (talk.turn.busy)(), onclick: move |_| talk.turn.run(talk.complete()), "Finish interview" }
            }
        }
        form {
            class: "border-t border-line p-3 md:p-4",
            onsubmit: move |event| { event.prevent_default(); send(); },
            div { class: "mb-2 empty:hidden", Problem { message: talk.turn.message() } }
            div { class: "flex items-end gap-2",
                textarea {
                    class: "control max-h-48 min-h-11 flex-1 resize-none [field-sizing:content]",
                    rows: "1",
                    "aria-label": "Your message",
                    placeholder: if chat { "Type your answer" } else { "Speak, or type here" },
                    value: "{text}",
                    oninput: move |event| text.set(event.value()),
                    onkeydown: move |event| {
                        if event.key() == Key::Enter && !event.modifiers().shift() && !event.is_composing() {
                            event.prevent_default();
                            send();
                        }
                    },
                }
                Button { submit: true, icon: Icon::Send, label: "Send", disabled: thinking }
            }
            if chat {
                div { class: "mt-2 flex flex-wrap items-center justify-between gap-2",
                    span { class: "text-xs text-soft", "Enter sends. Shift and Enter starts a new line." }
                    div { class: "flex gap-1",
                        Button { look: Look::Quiet, small: true, icon: Icon::Previous, disabled: !asking || session.question_index == 0 || thinking, onclick: move |_| talk.act(TurnAction::Previous, String::new()), "Previous" }
                        Button { look: Look::Quiet, small: true, icon: Icon::Next, disabled: !asking || thinking, onclick: move |_| talk.act(TurnAction::Next, String::new()), if on_screen { "Next question" } else { "Skip question" } }
                    }
                }
            }
        }
    }
}

/// Words that are not in the stored transcript yet.
#[component]
fn Saying(speaker: Speaker, text: String) -> Element {
    let candidate = speaker == Speaker::Candidate;
    rsx! {
        div { class: "flex gap-3",
            span { class: if candidate { "mt-0.5 text-soft" } else { "mt-0.5 text-accent" }, Glyph { icon: if candidate { Icon::User } else { Icon::Bot } } }
            p { class: "prose-text min-w-0 flex-1", "{text}" }
        }
    }
}

#[component]
fn Finished(talk: Talk, back: String, saving: bool) -> Element {
    let session = talk.session.read();
    let preview = back.starts_with("/interviews/").then(|| back.parse::<Route>().ok()).flatten();
    rsx! {
        main { class: "mx-auto flex min-h-dvh max-w-lg flex-col items-center justify-center px-4 py-16 text-center",
            span { class: "mb-6 grid size-16 place-items-center rounded-full bg-good-tint text-good", Glyph { icon: Icon::Check, size: 30 } }
            h1 { class: "text-2xl", "Thank you. Your interview is complete." }
            p { class: "mt-3 text-soft",
                "Your answers were sent to {session.interview.organization}. An AI prepares a report, and people there decide what happens next."
            }
            if saving {
                p { class: "mt-6 flex items-center gap-2 text-soft", role: "status", Spinner {} "Saving the end of your recording. Keep Evalora open." }
            } else {
                p { class: "mt-6 text-soft", "You can close Evalora." }
            }
            if let Some(route) = preview {
                LinkButton { to: route, look: Look::Secondary, class: "mt-6", "Back to the interview" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn voice_messages_are_understood() {
        let read = |value: Value| serde_json::from_value::<Heard>(value).ok();
        assert!(matches!(read(json!({ "type": "delta", "text": "Hi" })), Some(Heard::Delta { .. })));
        assert!(matches!(
            read(json!({ "type": "connection", "state": "online" })),
            Some(Heard::Connection { again: false, .. })
        ));
        assert!(matches!(
            read(json!({ "type": "speak", "text": "Hi", "has_audio": true })),
            Some(Heard::Other)
        ));
    }

    #[test]
    fn unchanged_code_is_not_saved_again() {
        let question = LiveQuestion {
            id: Uuid::nil(),
            kind: QuestionKind::Coding,
            section: String::new(),
            text: String::new(),
            description: String::new(),
            options: Vec::new(),
            starter_language: "python".into(),
            starter_code: "print()".into(),
            sample_cases: Vec::new(),
            is_required: true,
        };
        assert!(question_start(&Answer::default(), "print()", "python", &question));
        assert!(!question_start(&Answer::default(), "print(1)", "python", &question));
        let saved = Answer { code: "print(1)".into(), code_language: "python".into(), ..Default::default() };
        assert!(question_start(&saved, "print(1)", "python", &question));
    }
}
