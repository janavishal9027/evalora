//! What a candidate sees before an interview, from a public link or an invitation.

use dioxus::prelude::*;
use evalora_domain::Channel;
use evalora_domain::api::{PublicInterview, SessionAccess, StartSession};
use reqwest::Method;

use super::interviews::channel_icon;
use crate::api::{Body, Outcome};
use crate::components::{
    Button, Checkbox, Empty, Fresh, Glyph, Icon, LinkButton, Look, Notice, Problem, Shade, TextInput, count,
};
use crate::js;
use crate::route::Route;
use crate::shell::{Logo, Splash};
use crate::state::{use_action, use_app};

#[component]
pub fn PublicStart(slug: String) -> Element {
    rsx! { Fresh { on: "{slug}", Start { path: "/public/interviews/{slug}", back: "/i/{slug}", invited: false } } }
}

#[component]
pub fn InvitedStart(token: String) -> Element {
    rsx! { Fresh { on: "{token}", Start { path: "/public/invitations/{token}", back: "/invite/{token}", invited: true } } }
}

#[component]
fn Start(path: String, back: String, invited: bool) -> Element {
    let app = use_app();
    let source = path.clone();
    let interview = use_resource(move || {
        let path = source.clone();
        async move { app.api.live::<PublicInterview>(Method::GET, &path, None, Body::Empty).await }
    });
    // An interview that was already started. Phones close apps in the background.
    let here = back.clone();
    let unfinished = use_resource(move || {
        let here = here.clone();
        async move {
            let from = js::ask::<Option<String>>("get", ["live.back"]).await.flatten();
            from == Some(here) && js::ask::<Option<String>>("get", ["live"]).await.flatten().is_some()
        }
    });
    let loaded: Option<Outcome<PublicInterview>> = interview.read().clone();
    match loaded {
        None => rsx! { Splash {} },
        Some(Err(failure)) => rsx! {
            document::Title { "Interview · Evalora" }
            main { class: "mx-auto max-w-lg px-4 py-24",
                Empty { icon: Icon::Link, title: "This interview can't be opened", text: "{failure.message} Ask the person who sent you the link for a new one.",
                    LinkButton { to: Route::OpenLink {}, look: Look::Secondary, "Open another link" }
                }
            }
        },
        Some(Ok(interview)) => {
            rsx! { Welcome { path, back, invited, interview, unfinished: unfinished().unwrap_or(false) } }
        }
    }
}

#[component]
fn Welcome(
    path: String,
    back: String,
    invited: bool,
    interview: PublicInterview,
    unfinished: bool,
) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let channels = interview.channels.clone();
    let mut form = use_signal(|| StartSession {
        name: interview.candidate_name.clone().unwrap_or_default(),
        email: String::new(),
        channel: channels.first().copied().unwrap_or(Channel::Chat),
        consent: false,
    });
    let value = form();
    let monitored = interview.needs_consent(value.channel);
    let recorded = interview.records(value.channel);
    let strict = interview.anti_cheating_enabled;
    let can_share = use_resource(|| js::ask::<bool>("canShare", ()));
    let unsuitable = strict && can_share() == Some(Some(false));
    let fullscreen = interview.integrity_enabled && interview.require_fullscreen;
    let start = move |event: FormEvent| {
        event.prevent_default();
        let (path, back) = (path.clone(), back.clone());
        if fullscreen {
            // Web views allow this only right after a click.
            js::tell("fullscreen", ());
        }
        action.run(async move {
            let body = Body::json(&*form.peek());
            let access: SessionAccess =
                app.api.live(Method::POST, &format!("{path}/sessions"), None, body).await?;
            js::ask::<()>("set", ("live", access.token)).await;
            js::ask::<()>("set", ("live.back", back)).await;
            navigator.push(Route::LiveRoom {});
            Ok(())
        });
    };
    rsx! {
        document::Title { "{interview.title} · Evalora" }
        main { class: "mx-auto max-w-2xl px-4 py-10 md:py-16",
            div { class: "mb-8 flex items-center justify-between", Logo {} span { class: "text-soft", "{interview.organization}" } }
            h1 { class: "text-3xl [overflow-wrap:anywhere]", "{interview.title}" }
            if !interview.description.is_empty() {
                p { class: "prose-text mt-3 text-soft", "{interview.description}" }
            }
            ul { class: "mt-5 flex flex-wrap gap-x-6 gap-y-2 text-soft",
                li { class: "flex items-center gap-2", Glyph { icon: Icon::Question } {count(interview.questions, "question")} }
                if let Some(minutes) = interview.target_minutes {
                    li { class: "flex items-center gap-2", Glyph { icon: Icon::Clock } "About {minutes} minutes, with no time limit" }
                }
                li { class: "flex items-center gap-2", Glyph { icon: Icon::Bot } "Your interviewer is {interview.ai_name}, an AI" }
            }
            if !interview.instructions.is_empty() {
                section { class: "mt-6 rounded-lg border border-line bg-surface p-5",
                    h2 { class: "mb-2 text-base", "Before you start" }
                    p { class: "prose-text", "{interview.instructions}" }
                }
            }
            if unfinished {
                div { class: "mt-6",
                    Notice { shade: Shade::Accent,
                        div { class: "flex flex-wrap items-center justify-between gap-3",
                            "You have an interview in progress."
                            Button { small: true, onclick: move |_| { navigator.push(Route::LiveRoom {}); }, "Continue where you left off" }
                        }
                    }
                }
            } else if interview.resumable {
                div { class: "mt-6", Notice { shade: Shade::Accent, "You already started this interview. You will continue where you left off." } }
            }
            if unsuitable {
                div { class: "mt-6",
                    Notice { shade: Shade::Warn, icon: Icon::Monitor,
                        "This interview needs a Windows computer. It asks you to share your screen, and phones and tablets can't do that. Open the same link in Evalora on a computer."
                    }
                }
            }
            form { class: "mt-6 grid gap-6 rounded-lg border border-line bg-surface p-5", onsubmit: start,
                if !invited {
                    div { class: "grid gap-4 sm:grid-cols-2",
                        TextInput { label: "Your name", autocomplete: "name", required: true, error: action.field("name"), value: value.name, oninput: move |text| form.write().name = text }
                        TextInput { label: "Email", kind: "email", autocomplete: "email", error: action.field("email"), value: value.email, oninput: move |text| form.write().email = text }
                    }
                } else if let Some(name) = interview.candidate_name.clone() {
                    p { "Invited as " strong { "{name}" } }
                }
                fieldset {
                    legend { class: "mb-2 font-medium", "How would you like to answer?" }
                    div { class: "grid gap-3 sm:grid-cols-3",
                        for channel in channels {
                            button {
                                key: "{channel}",
                                r#type: "button",
                                "aria-pressed": value.channel == channel,
                                class: "flex flex-col items-start gap-1 rounded-lg border border-line p-4 text-left transition-colors hover:border-line-strong aria-pressed:border-accent aria-pressed:bg-tint",
                                onclick: move |_| form.write().channel = channel,
                                span { class: "flex items-center gap-2 font-medium", Glyph { icon: channel_icon(channel) } "{channel.label()}" }
                                span { class: "text-xs text-soft",
                                    match channel {
                                        Channel::Chat => "Type your answers",
                                        Channel::Voice => "Talk, with a microphone",
                                        Channel::Video => "Talk, with your camera on",
                                    }
                                }
                            }
                        }
                    }
                }
                section { class: "rounded-md border border-line bg-canvas p-4",
                    h2 { class: "flex items-center gap-2 text-sm", Glyph { icon: Icon::Shield } "What is collected" }
                    ul { class: "mt-2 list-disc space-y-1 pl-5 text-soft",
                        li { "Your answers and the transcript, which {interview.organization} can read." }
                        li { "An AI writes a report about your answers. People at {interview.organization} make the decisions." }
                        if value.channel != Channel::Chat {
                            li { "Your speech is turned into text by a speech service or by your device." }
                        }
                        if value.channel == Channel::Video {
                            li { "Someone from the team can watch live. You will see a notice while they do." }
                        }
                        if strict {
                            li { strong { class: "text-ink", "Your camera, microphone and entire screen have to stay on" } " until you finish." }
                        }
                        if recorded {
                            li {
                                strong { class: "text-ink",
                                    if strict {
                                        "Your camera, microphone and screen are recorded."
                                    } else if value.channel == Channel::Video {
                                        "Your camera and microphone are recorded."
                                    } else {
                                        "Your microphone is recorded."
                                    }
                                }
                                if !strict && value.channel == Channel::Video { " Your screen is recorded only while you share it." }
                            }
                        }
                        if strict {
                            li { strong { class: "text-ink", "Leaving the interview is noted" } " with the time, for a person to review. This includes switching windows." }
                            li { strong { class: "text-ink", "Pasting from outside is blocked." } " You can copy and paste within the interview." }
                            li { strong { class: "text-ink", "More than one screen is noted." } " Please turn off or unplug the others before you start." }
                        } else if interview.integrity_enabled {
                            li { strong { class: "text-ink", "Leaving the app, switching windows, pasting text and turning off your camera or microphone are noted" } " with the time, for a person to review." }
                        }
                        if fullscreen {
                            li { "The interview opens in full screen. You can leave it, and that is noted." }
                        }
                    }
                    if monitored {
                        div { class: "mt-4 border-t border-line pt-4",
                            Checkbox { on: value.consent, onchange: move |on| form.write().consent = on, "I understand and agree to this monitoring." }
                            if let Some(message) = action.field("consent") {
                                p { class: "mt-1 text-xs text-danger", "{message}" }
                            }
                        }
                    }
                }
                Problem { message: action.message() }
                Button { submit: true, look: Look::Primary, busy: (action.busy)(), disabled: unsuitable || (monitored && !value.consent),
                    if interview.resumable { "Continue interview" } else { "Start interview" }
                }
            }
        }
    }
}
