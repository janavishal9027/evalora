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
4. The handler validates input, then calls a policy function that loads the caller's role for the organization and project. Something the caller can't see answers 404, and something they can see but not change answers 403.
5. Repositories run parameterized SQL. Every query for organization data filters by organization ID. Lists join the SQL function `project_roles(organization, viewer)`, which returns the projects the caller can see and their role in each.

Errors use one JSON shape, `{ "error": { "code", "message", "fields" } }`. Internal causes are logged, never returned.

Routes are declared once, in each route file's `endpoints()` list. The same list produces the router and the OpenAPI document, so neither can miss an endpoint.

## Interface

`crates/ui` is one client-side application. `apps/web`, `apps/desktop` and `apps/mobile` only start it.

| Part | What it does |
|---|---|
| `api.rs` | HTTP client. Holds the access token in memory and renews it once for all waiting requests |
| `state.rs` | Signed-in person, selected organization and project, and the hooks that load and save data |
| `browser.js`, `js.rs` | The only bridge to browser features (see [Browser interop](#browser-interop)) |
| `components/` | The design system: controls, dialogs, charts, whiteboard, code editor |
| `pages/` | One file for each screen |
| `tailwind.css` | Colour, type, spacing, radius and shadow tokens for the dark and light themes |

Candidates have no entry of their own in the navigation the brief defines, so they are a tab on the Sessions page. Screens hide controls the role can't use, but the server always checks again.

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

Code, choices and drawings are saved while the candidate works. Each save names its question (`PUT /live/answer?question=…`), because a late one can arrive after the interview has moved on. A candidate's session token stops working one hour after the interview ends.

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

- **Monaco** 0.52.2 loads from jsDelivr into a sandboxed frame with no access to the page, its storage or the API. If it can't load, a plain text field takes its place.
- **Windows** serves the app from `http://dioxus.index.html`, which WebView2 does not treat as secure. `apps/desktop` passes a switch that trusts exactly this address, or the microphone and camera would be refused.
- **Android** has a certificate store that the HTTP client can reach only through a Java library `dx` does not add. The Android build carries Mozilla's root certificates instead.

## Decisions

| Decision | Why |
|---|---|
| Rewrite instead of a fork | The brief asks for Rust and Dioxus. Aural's product behaviour is the reference, not its code |
| Client-side rendering | One build works for web, desktop and mobile; there is no SEO need behind a login |
| Runtime-checked SQL | Contributors can build without a database. Integration tests run every repository against real PostgreSQL |
| Reads return JSON built by PostgreSQL | One query returns a record with its nested lists, straight into the API types. There are no N+1 queries and no second set of row types |
| Access token in memory, refresh token in an `HttpOnly` cookie | Script injection cannot read the long-lived credential. Native clients receive it in the body and keep it in the web view's local storage, which only the app itself can read |
| Google and GitHub sign-in on the web only | They return to a web address. Installed apps use email and password |
| Sign-out takes effect at once | Every request checks that the device is still signed in, instead of waiting for the access token to expire |
| Refresh-token families | Replaying a used token revokes the whole family |
| Email outbox table | An SMTP outage delays mail instead of losing it |
| The stylesheet is in the web page itself, not only added by the app | Otherwise the first screen can appear unstyled, then jump and make a click miss |
| Code runs only in an external sandbox | Untrusted code never shares a process, filesystem or network with the server |
| No Redis | A single server needs none. Rate limits and live rooms are in-process; `docs/deployment` covers what changes when scaling out |

## Risks

| Risk | Mitigation |
|---|---|
| Microphone and camera permissions behave differently in Android WebView | Permissions declared in the manifest; voice falls back to text. **Not yet verified on a device** |
| Voice latency adds up across STT, LLM and TTS | Speech starts at the first complete sentence; providers are configurable separately |
| WebRTC fails behind strict NATs | TURN servers are configurable. Recording does not depend on the peer connection |
| Echo triggers false interruptions | Browser echo cancellation is on, and a higher VAD threshold applies during playback |
| Model returns invalid JSON | Tolerant extraction, schema validation and one repair attempt, then a clear error |
| Prompt injection from resumes or answers | Untrusted text is delimited, and the engine rather than the model controls progress and access |
