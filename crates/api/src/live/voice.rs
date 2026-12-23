//! The voice conversation over one WebSocket.
//!
//! The browser sends 16 kHz mono PCM as binary frames and [`Incoming`] messages
//! as JSON. The server sends [`Outgoing`] messages as JSON, and each `speak` with
//! `has_audio` is followed by one binary frame of encoded audio.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message as Frame, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::response::Response;
use evalora_database::{NewMessage, TurnWrite};
use evalora_domain::api::{LiveSession, TurnAction, TurnRequest};
use evalora_domain::{MessageSource, Phase, Speaker};
use evalora_voice_engine::{
    Audio, SAMPLE_RATE, SentenceSplitter, Vad, VadConfig, VadEvent, pcm_from_bytes, to_wav,
};
use futures::channel::mpsc::unbounded;
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::Live;
use crate::error::ApiError;
use crate::extract::SOCKET_PROTOCOL;
use crate::models::Models;
use crate::state::AppState;

/// How long the interviewer waits before offering help.
const SILENCE: Duration = Duration::from_secs(35);
const PING: Duration = Duration::from_secs(20);
const NUDGE: &str = "Take your time. If it helps, ask me to repeat the question, or say skip to move on.";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Incoming {
    /// Words typed, or recognized by the browser when the server has no speech provider.
    Text {
        content: String,
    },
    Next,
    Previous,
    /// Whether the interviewer's voice is audible right now.
    Playback {
        playing: bool,
    },
    /// The candidate spoke over the interviewer, noticed by the browser.
    Interrupt,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Outgoing<'a> {
    State {
        session: &'a LiveSession,
    },
    SpeechStarted,
    Transcript {
        text: &'a str,
    },
    Thinking,
    Delta {
        text: &'a str,
    },
    Speak {
        text: &'a str,
        has_audio: bool,
    },
    /// Stop playback and drop anything queued.
    Interrupt,
    Error {
        message: &'a str,
    },
}

enum Event {
    Heard(Result<String, ApiError>),
    TurnDone(Result<(), ApiError>),
}

pub async fn voice(State(state): State<AppState>, live: Live, upgrade: WebSocketUpgrade) -> Response {
    upgrade.protocols([SOCKET_PROTOCOL]).max_message_size(256 * 1024).on_upgrade(move |socket| async move {
        let session = live.session.id;
        if let Err(error) = converse(state, live, socket).await {
            tracing::warn!(%error, %session, "voice conversation ended with an error");
        }
    })
}

struct Conversation {
    state: AppState,
    live: Arc<Live>,
    models: Models,
    language: String,
    out: mpsc::UnboundedSender<Frame>,
    events: mpsc::UnboundedSender<Event>,
    /// Raised to silence speech that is still being produced.
    epoch: Arc<AtomicU64>,
    busy: bool,
    /// Words that arrived while the interviewer was thinking.
    pending: String,
}

async fn converse(state: AppState, live: Live, socket: WebSocket) -> Result<(), ApiError> {
    let (mut sink, mut stream) = socket.split();
    let (out, mut outbox) = mpsc::unbounded_channel::<Frame>();
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(PING);
        loop {
            let frame = tokio::select! {
                frame = outbox.recv() => frame,
                _ = ping.tick() => Some(Frame::Ping(Vec::new().into())),
            };
            let Some(frame) = frame else { break };
            if sink.send(frame).await.is_err() {
                break;
            }
        }
    });

    let models = state.models(live.session.organization_id).await?;
    let language = state.db().interview(live.session.interview_id).await?.content.language;
    let (events, mut inbox) = mpsc::unbounded_channel();
    let mut talk = Conversation {
        language: language.split('-').next().unwrap_or("en").to_owned(),
        state,
        live: Arc::new(live),
        models,
        out,
        events,
        epoch: Arc::default(),
        busy: false,
        pending: String::new(),
    };
    let mut vad = Vad::new(VadConfig::default());
    let mut playing = false;
    let mut nudge_at: Option<Instant> = None;

    let view = talk.send_state().await?;
    if view.phase == Phase::Greeting {
        talk.start_turn(TurnRequest::default());
    } else {
        nudge_at = Some(Instant::now() + SILENCE);
    }

    loop {
        let silence = async {
            match nudge_at {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            frame = stream.next() => match frame {
                Some(Ok(Frame::Binary(bytes))) if talk.models.speech_to_text.is_some() => {
                    for event in vad.push(&pcm_from_bytes(&bytes)) {
                        match event {
                            VadEvent::SpeechStarted => {
                                nudge_at = None;
                                if playing {
                                    talk.interrupt();
                                    playing = false;
                                    vad.set_playback(false);
                                }
                                talk.send(&Outgoing::SpeechStarted);
                            }
                            VadEvent::Utterance(samples) => talk.transcribe(&samples),
                        }
                    }
                }
                Some(Ok(Frame::Text(text))) => match serde_json::from_str(&text) {
                    Ok(Incoming::Text { content }) => {
                        nudge_at = None;
                        talk.heard(content);
                    }
                    Ok(Incoming::Next) => talk.jump(TurnAction::Next),
                    Ok(Incoming::Previous) => talk.jump(TurnAction::Previous),
                    Ok(Incoming::Interrupt) => talk.interrupt(),
                    Ok(Incoming::Playback { playing: now }) => {
                        playing = now;
                        vad.set_playback(now);
                        nudge_at = (!now && !talk.busy).then(|| Instant::now() + SILENCE);
                    }
                    Err(_) => talk.send(&Outgoing::Error { message: "Unknown message." }),
                },
                Some(Ok(Frame::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            Some(event) = inbox.recv() => match event {
                Event::Heard(Ok(text)) => talk.heard(text),
                Event::Heard(Err(error)) => talk.send(&Outgoing::Error { message: &error.to_string() }),
                Event::TurnDone(result) => {
                    talk.busy = false;
                    if let Err(error) = result {
                        talk.send(&Outgoing::Error { message: &error.to_string() });
                    }
                    if talk.send_state().await?.phase == Phase::Completed {
                        nudge_at = None;
                    } else if !talk.pending.is_empty() {
                        let content = std::mem::take(&mut talk.pending);
                        talk.start_turn(TurnRequest { content, ..Default::default() });
                    } else if !playing {
                        nudge_at = Some(Instant::now() + SILENCE);
                    }
                }
            },
            () = silence => {
                nudge_at = None;
                if !talk.busy && !vad.is_speaking() {
                    talk.nudge().await?;
                }
            }
        }
    }
    talk.interrupt();
    let _ = talk.out.send(Frame::Close(None::<CloseFrame>));
    drop(talk);
    let _ = writer.await;
    Ok(())
}

impl Conversation {
    fn send(&self, message: &Outgoing<'_>) {
        if let Ok(json) = serde_json::to_string(message) {
            // Fails only when the socket is closing, which the main loop notices.
            let _ = self.out.send(Frame::Text(json.into()));
        }
    }

    async fn send_state(&self) -> Result<LiveSession, ApiError> {
        let session = self.state.live_view(&self.live).await?;
        self.send(&Outgoing::State { session: &session });
        Ok(session)
    }

    fn interrupt(&self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.send(&Outgoing::Interrupt);
    }

    fn transcribe(&self, samples: &[i16]) {
        let Some(provider) = self.models.speech_to_text.clone() else { return };
        let audio = Audio { bytes: to_wav(samples, SAMPLE_RATE), content_type: "audio/wav".into() };
        let (events, language) = (self.events.clone(), self.language.clone());
        tokio::spawn(async move {
            let text = provider.transcribe(audio, &language).await.map_err(ApiError::from);
            let _ = events.send(Event::Heard(text));
        });
    }

    fn heard(&mut self, text: String) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.send(&Outgoing::Transcript { text });
        if self.busy {
            if !self.pending.is_empty() {
                self.pending.push(' ');
            }
            self.pending.push_str(text);
        } else {
            self.start_turn(TurnRequest { content: text.to_owned(), ..Default::default() });
        }
    }

    fn jump(&mut self, action: TurnAction) {
        if !self.busy {
            self.interrupt();
            self.start_turn(TurnRequest { action, content: String::new() });
        }
    }

    fn start_turn(&mut self, request: TurnRequest) {
        self.busy = true;
        self.send(&Outgoing::Thinking);
        let (state, live) = (self.state.clone(), self.live.clone());
        let (deltas, received) = unbounded();
        let speaker = self.speaker();
        let events = self.events.clone();
        tokio::spawn(async move {
            let turn = async {
                let result = state.turn(&live, &request, MessageSource::Voice, Some(&deltas)).await;
                // Closing the channel lets the speaker finish its last sentence.
                drop(deltas);
                result
            };
            let (result, ()) = tokio::join!(turn, speaker.speak(received));
            let _ = events.send(Event::TurnDone(result));
        });
    }

    fn speaker(&self) -> Speech {
        Speech {
            provider: self.models.text_to_speech.clone(),
            out: self.out.clone(),
            started: self.epoch.load(Ordering::Relaxed),
            epoch: self.epoch.clone(),
        }
    }

    /// Offers help after a long silence, once per question asked.
    async fn nudge(&self) -> Result<(), ApiError> {
        let live = &self.live;
        let session =
            self.state.db().session_by_token(&live.token_hash).await?.ok_or(ApiError::Unauthorized)?;
        let messages = self.state.db().messages(session.id).await?;
        let waiting =
            messages.last().is_some_and(|m| m.speaker == Speaker::Interviewer && m.content != NUDGE);
        // The line is English, so interviews in other languages stay silent.
        if session.phase != Phase::Asking || !waiting || self.language != "en" {
            return Ok(());
        }
        let message = NewMessage {
            speaker: Speaker::Interviewer,
            source: MessageSource::Voice,
            content: NUDGE,
            question_id: messages.last().and_then(|m| m.question_id),
            is_follow_up: false,
        };
        let after = messages.last().map(|m| m.id);
        let write = TurnWrite { session_id: session.id, after, message, state: session.flow() };
        if self.state.db().commit_turn(write).await?.is_some() {
            self.send_state().await?;
            let speech = self.speaker();
            tokio::spawn(async move { speech.say(NUDGE).await });
        }
        Ok(())
    }
}

/// Turns the interviewer's words into speech, sentence by sentence.
struct Speech {
    provider: Option<Arc<dyn evalora_voice_engine::TextToSpeech>>,
    out: mpsc::UnboundedSender<Frame>,
    epoch: Arc<AtomicU64>,
    started: u64,
}

impl Speech {
    async fn speak(&self, mut deltas: futures::channel::mpsc::UnboundedReceiver<String>) {
        let mut sentences = SentenceSplitter::default();
        while let Some(text) = deltas.next().await {
            self.send(&Outgoing::Delta { text: &text });
            for sentence in sentences.push(&text) {
                self.say(&sentence).await;
            }
        }
        if let Some(rest) = sentences.finish() {
            self.say(&rest).await;
        }
    }

    fn cancelled(&self) -> bool {
        self.epoch.load(Ordering::Relaxed) != self.started
    }

    async fn say(&self, text: &str) {
        if self.cancelled() {
            return;
        }
        let audio = match &self.provider {
            Some(provider) => match provider.synthesize(text).await {
                Ok(audio) => Some(audio),
                Err(error) => {
                    // The browser's own voice takes over for this sentence.
                    tracing::warn!(%error, "speech synthesis failed");
                    None
                }
            },
            None => None,
        };
        if self.cancelled() {
            return;
        }
        self.send(&Outgoing::Speak { text, has_audio: audio.is_some() });
        if let Some(audio) = audio {
            let _ = self.out.send(Frame::Binary(audio.bytes));
        }
    }

    fn send(&self, message: &Outgoing<'_>) {
        if let Ok(json) = serde_json::to_string(message) {
            let _ = self.out.send(Frame::Text(json.into()));
        }
    }
}
