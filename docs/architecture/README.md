# Architecture

Evalora is a modular monolith: one server binary, one PostgreSQL database, and one shared Dioxus application compiled for web, Windows and Android.

```mermaid
flowchart LR
  subgraph Clients["Dioxus client (crates/ui)"]
    Web[apps/web]
    Desktop[apps/desktop]
    Mobile[apps/mobile]
  end
  subgraph Server["apps/server"]
    API["api: Axum REST + WebSocket"]
    Engine["interview-engine"]
    Voice["voice-engine"]
    Worker["background worker:<br/>email outbox, reminders, evaluations"]
  end
  DB[(PostgreSQL)]
  Store[(Local disk or S3)]
  LLM["LLM providers"]
  Speech["STT / TTS providers"]
  Sandbox["Code sandbox (Piston)"]

  Clients -->|HTTPS + WSS| API
  API --> Engine --> LLM
  API --> Voice --> Speech
  API --> DB
  API --> Store
  API --> Sandbox
  Worker --> DB
  Worker --> Engine
```

## Crates

| Crate | Responsibility | May depend on |
|---|---|---|
| `domain` | Enums, RBAC, session state machine, scoring, templates, whiteboard model, API types. No I/O; compiles to WASM | nothing internal |
| `security` | Argon2id, JWT, token hashing, AES-256-GCM, outbound URL checks | `domain` |
| `database` | Pool, migrations, repositories. All SQL lives here | `domain` |
| `ai` | `ChatModel` trait, OpenAI-compatible, Gemini and Claude providers, retry and fallback | nothing internal |
| `interview-engine` | Prompts, generation, live turns, evaluation, coaching | `ai`, `domain` |
| `voice-engine` | Voice activity detection, WAV, STT and TTS providers | nothing internal |
| `intake` | CSV/XLSX candidate import, PDF text extraction | `domain` |
| `storage` | Recordings and resumes on disk or S3 | nothing internal |
| `notify` | Email providers and templates | nothing internal |
| `code-runner` | Client for the isolated code sandbox | `domain` |
| `api` | Routing, authentication, handlers, WebSockets, OpenAPI, worker | all of the above |
| `ui` | Design system, screens, API client, browser interop | `domain` |

The brief suggested separate `core`, `shared`, `question-engine`, `evaluation-engine`, `speech-engine`, `video-engine` and `notification-engine` crates. Those responsibilities are here, but merged where splitting would have produced crates with one or two types: questions and evaluation share the interview engine's prompts, speech is part of voice, and video is browser media plus recording storage.

## Request path

1. `tower-http` layers add a request ID, tracing span, body limit, timeout, compression and security headers.
2. The rate limiter keys on client address. Authentication endpoints have a stricter bucket.
3. An extractor turns the `Authorization` header into an `Actor`: a user (JWT) or an API key.
4. The handler validates input, then calls a policy function that loads the caller's role for the organization and project.
5. Repositories run parameterized SQL. Every query for organization data filters by organization ID.

Errors use one JSON shape, `{ "error": { "code", "message", "fields" } }`. Internal causes are logged, never returned.

## Live interview engine

The model writes the words; the server decides where the interview goes.

```mermaid
stateDiagram-v2
  [*] --> Greeting
  Greeting --> Asking: first question asked
  Asking --> Asking: follow-up (budget left)
  Asking --> Asking: next question
  Asking --> Closing: last question done
  Closing --> Completed: final remarks given
  Completed --> [*]
```

Before each turn the engine computes the allowed moves. With follow-ups left, the model may probe or advance and signals its choice with a marker. With none left, the engine advances regardless of what the model says. This is why a session cannot get stuck on a question or skip one, and why the logic can be tested without a model.

State is written to PostgreSQL after every turn, so a refreshed page or a restarted server resumes from the last message.

## Voice pipeline

```mermaid
sequenceDiagram
  participant B as Browser
  participant S as Server
  participant P as Providers
  B->>S: PCM16 16 kHz frames (WebSocket)
  S->>S: VAD groups frames into an utterance
  S->>P: Speech to text
  S->>S: Interview engine turn
  loop each sentence
    S->>P: Text to speech
    S->>B: Audio
  end
  B-->>S: Speech while audio is playing
  S-->>B: Interrupt: stop playback, drop queued sentences
```

## Video

The camera stream is recorded in the browser in short segments and uploaded, so a dropped connection loses seconds rather than the session. A team member can watch live over a peer-to-peer WebRTC connection; the server only relays signalling messages. Evalora does not implement a media server.

## Browser interop

Dioxus renders through a WebView on Windows and Android, so the same small JavaScript module works on every platform. It covers only what Rust cannot reach directly: microphone and camera capture, audio playback, WebRTC, the Monaco editor and page-visibility events. The whiteboard and charts are plain Dioxus SVG.

## Decisions

| Decision | Why |
|---|---|
| Rewrite instead of a fork | The brief asks for Rust and Dioxus. Aural's product behaviour is the reference, not its code |
| Client-side rendering | One build works for web, desktop and mobile; there is no SEO need behind a login |
| Runtime-checked SQL (`query_as`) | Contributors can build without a database. Integration tests run every repository against real PostgreSQL |
| Access token in memory, refresh token in an `HttpOnly` cookie | Script injection cannot read the long-lived credential. Native clients receive it in the body instead |
| Refresh-token families | Replaying a used token revokes the whole family |
| Email outbox table | An SMTP outage delays mail instead of losing it |
| Code runs only in an external sandbox | Untrusted code never shares a process, filesystem or network with the server |
| No Redis | A single server needs none. Rate limits and live rooms are in-process; `docs/deployment` covers what changes when scaling out |

## Risks

| Risk | Mitigation |
|---|---|
| Microphone and camera permissions behave differently in Android WebView | Permissions declared in the manifest; voice falls back to text. Must be verified on a device |
| Voice latency adds up across STT, LLM and TTS | Speech starts at the first complete sentence; providers are configurable separately |
| WebRTC fails behind strict NATs | TURN servers are configurable. Recording does not depend on the peer connection |
| Echo triggers false interruptions | Browser echo cancellation is on, and a higher VAD threshold applies during playback |
| Model returns invalid JSON | Tolerant extraction, schema validation and one repair attempt, then a clear error |
| Prompt injection from resumes or answers | Untrusted text is delimited, and the engine rather than the model controls progress and access |
