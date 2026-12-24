//! Help, and a way to reach the people who run this server.

use dioxus::prelude::*;
use evalora_domain::api::SupportRequest;

use crate::components::{Button, Card, Icon, Look, Notice, PageHeader, Problem, Shade, TextArea, TextInput};
use crate::route::Route;
use crate::state::{use_action, use_app};

const ANSWERS: &[(&str, &str)] = &[
    (
        "How do I connect an AI provider?",
        "Open Project Settings, then AI providers. Add your own key for OpenAI, Google Gemini, Anthropic Claude, OpenRouter or Hugging Face, or the address of an Ollama or OpenAI-compatible server. Keys are encrypted and never shown again. Your provider bills you directly, and Evalora adds no quotas of its own.",
    ),
    (
        "What works without an AI provider?",
        "Interviews still run: the interviewer reads your prepared questions in order. Follow-up questions, generated interviews, coaching and written reports need a provider.",
    ),
    (
        "How do voice interviews hear and speak?",
        "With speech models from your AI provider. Without one, the interviewer can still speak with the voice built into Windows, iPhone or iPad, but can't hear answers, so candidates type them.",
    ),
    (
        "Who decides after an interview?",
        "You do. The report lists scores with quotes from the transcript as evidence. Treat it as notes from an assistant, check it against the transcript, and record your own decision.",
    ),
    (
        "What does integrity monitoring see?",
        "Only what the app can notice: switching to another app, losing focus, pasting, leaving full screen, and device changes. It can't see a second screen or another person, and it doesn't prove cheating. Candidates are told about it and must agree before they start.",
    ),
    (
        "Can other programs use Evalora?",
        "Yes. Create an API key in Project Settings. The full API description is at /api/v1/openapi.json on this server.",
    ),
];

#[component]
pub fn Support() -> Element {
    let app = use_app();
    let action = use_action();
    let mut form = use_signal(SupportRequest::default);
    let mut sent = use_signal(|| false);
    let value = form();
    let email = app.me().map(|me| me.email).unwrap_or_default();
    rsx! {
        PageHeader { title: "Support", text: "Answers to common questions, and a direct line to your administrators" }
        div { class: "grid items-start gap-6 lg:grid-cols-[1.4fr_1fr]",
            Card { title: "Common questions",
                div { class: "divide-y divide-line",
                    for (question , answer) in ANSWERS {
                        details { key: "{question}", class: "group py-3",
                            summary { class: "font-medium", "{question}" }
                            p { class: "mt-2 text-soft", "{answer}" }
                        }
                    }
                }
                Link { to: Route::settings("ai"), class: "mt-4 inline-block font-medium text-accent hover:underline", "Open AI provider settings" }
            }
            Card { title: "Send a message", text: "It goes to the people who run this Evalora server.",
                if sent() {
                    Notice { shade: Shade::Good, "Your message was sent. They can answer you at {email}." }
                    Button { look: Look::Secondary, class: "mt-4", onclick: move |_| sent.set(false), "Write another" }
                } else {
                    form {
                        class: "grid gap-4",
                        onsubmit: move |event| {
                            event.prevent_default();
                            action.run(async move {
                                app.api.post::<()>("/support", &*form.peek()).await?;
                                form.set(SupportRequest::default());
                                sent.set(true);
                                Ok(())
                            });
                        },
                        TextInput { label: "Topic", required: true, error: action.field("topic"), value: value.topic, oninput: move |text| form.write().topic = text }
                        TextArea { label: "Message", rows: 6, error: action.field("message"), hint: "Leave out passwords and API keys.", value: value.message, oninput: move |text| form.write().message = text }
                        Problem { message: action.message() }
                        Button { submit: true, icon: Icon::Send, busy: (action.busy)(), "Send" }
                    }
                }
            }
        }
    }
}
