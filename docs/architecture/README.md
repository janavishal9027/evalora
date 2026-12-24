# Architecture

Evalora is a modular monolith: one server binary, one PostgreSQL database, and one shared Dioxus application compiled for Windows, Android and iOS.

```mermaid
flowchart LR
  subgraph Clients["Dioxus client (crates/ui)"]
    Desktop["apps/desktop: Windows"]
    Mobile["apps/mobile: Android, iOS"]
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
| `domain` | Enums, RBAC, session state machine, scoring, templates, whiteboard model, API types. No I/O; compiles for the phones too | nothing internal |
| `security` | Argon2id, JWT, token hashing, AES-256-GCM, outbound URL checks | `domain` |
| `database` | Pool, migrations, repositories. All SQL lives here | `domain` |
| `ai` | `ChatModel` trait, OpenAI-compatible, Gemini and Claude providers, retry and fallback | nothing internal |
| `interview-engine` | Prompts, generation, live turns, evaluation, coaching | `ai`, `domain` |
| `voice-engine` | Voice activity detection, WAV, STT and TTS providers | nothing internal |
| `intake` | CSV/XLSX candidate import, PDF text extraction | `domain` |
| `storage` | Recordings and resumes on disk or S3 | nothing internal |
| `notify` | Email providers and templates | nothing internal |
| `code-runner` | Client for the isolated code sandbox | `domain` |
| `api` | Routing, authentication, handlers, WebSockets, OpenAPI, worker, the pages behind links | all of the above |
| `ui` | Design system, screens, API client, web view interop | `domain` |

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

`crates/ui` is one application. `apps/desktop` and `apps/mobile` start it and add what only their system has.

| Part | What it does |
|---|---|
| `api.rs` | HTTP client. Holds the access token in memory and renews it once for all waiting requests |
| `state.rs` | Signed-in person, selected organization and project, and the hooks that load and save data |
| `links.rs` | Follows links from emails, on every platform (see [Links](#links)) |
| `browser.js`, `js.rs` | The only bridge to web view features (see [Web view interop](#web-view-interop)) |
| `components/` | The design system: controls, dialogs, charts, whiteboard, code editor |
| `pages/` | One file for each screen |
| `tailwind.css` | Colour, type, spacing, radius and shadow tokens for the dark and light themes |

Candidates have no entry of their own in the navigation the brief defines, so they are a tab on the Sessions page. Screens hide controls the role can't use, but the server always checks again.

## Links

Emails and messages contain web addresses, such as `https://evalora.example.com/invite/…`, because mail programs don't make other links clickable. The server answers them with a small page (`pages.rs`) and no scripts. Its button opens `evalora://open?link=<the address>`, which the system hands to the app.

| Platform | How the link arrives |
|---|---|
| Windows | The installer registers `evalora://` (`installer/links.nsh`). Windows starts the program with the link. If a window is already open, `instance.rs` passes the link to it through a named pipe and ends |
| Android | The manifest registers it. `MainActivity.kt` gives the link to the page, for a new or a running app |
| iOS | `dx` registers it. The event loop reports it to `apps/mobile` |

Where that fails, people can paste the address into **Open a link** in the app. An address also tells the app which server to use. If that is not the server the person used before, the app asks first, because a link could lead to a copy that collects passwords.

Google and GitHub sign-in uses the same path. The app keeps a random secret and sends only its hash with the browser. The browser comes back with a code that works once, for five minutes, and only together with the secret. A code alone, for example from a link someone else sent, signs nobody in.

## Drafting an interview

`POST /orgs/{org}/interviews/generate` answers with one JSON object per line while the model writes: pieces of its reply, a note when it starts again, and finally the checked draft. The app reads the questions out of the unfinished text to show progress, and uses only the final draft. The server checks that draft against a schema, asks the model once to repair it, and saves nothing. *Refine with AI* sends the current draft back together with the wish.

The app keeps the draft until the user accepts it. Accepting creates the interview, publishes it and opens its Sessions tab.

Job descriptions can come from a web page. The server fetches it, because the app can't read other sites. It refuses private and local addresses, at every redirect too, and limits time and size, so the endpoint can't be used to reach the server's own network.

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

State is written to PostgreSQL after every turn, so a restarted app or server resumes from the last message.

Code, choices and drawings are saved while the candidate works. Each save names its question (`PUT /live/answer?question=…`), because a late one can arrive after the interview has moved on. A candidate's session token stops working one hour after the interview ends.

## Voice pipeline

```mermaid
sequenceDiagram
  participant B as App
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

The app records the camera and a shared screen separately, in segments of a minute, and uploads them, so a dropped connection loses at most the last one. It records H.264 in MP4 where the web view can. VP8, the usual choice in browsers, kept three of four processor cores busy with two recordings at once, and lost pictures. A team member can watch live over a peer-to-peer WebRTC connection, with the screen next to the camera; the server only relays signalling messages. Evalora does not implement a media server.

## Anti-cheating

The rules live in `evalora-domain` (`InterviewSettings::notes_events`, `PublicInterview::needs_consent`), so the start page and the server agree on when a candidate has to consent. Everything else happens in the web view:

| Rule | How |
|---|---|
| Entire screen | `getDisplayMedia`, then a check that a monitor was chosen and not a window. When sharing stops, a dialog covers the interview until it starts again |
| No outside text | `browser.js` remembers what was copied inside the interview and stops every other paste and drop. The code editor's sandboxed frame runs the same function and exchanges copied text with the page |
| Leaving | `visibilitychange` and `blur`. The dialog that chooses a screen also takes the focus, and doesn't count |
| More screens | `screen.isExtended`, every ten seconds |

These rules run on the candidate's own computer, and a second device is invisible to them. They raise the effort for cheating and can't rule it out, so events are signals for a person and never change a score.

## Web view interop

Dioxus draws in the system's web view on all three platforms, so the same small JavaScript module works on each. It covers only what Rust cannot reach directly: microphone and camera capture, audio playback, screen sharing, WebRTC, the Monaco editor, visibility and clipboard events, and saving files. The whiteboard and charts are plain Dioxus SVG.

- **Monaco** 0.52.2 loads from jsDelivr into a sandboxed frame with no access to the page, its storage or the API. If it can't load, a plain text field takes its place.
- **Windows** serves the app from `http://dioxus.index.html`, which WebView2 does not treat as secure. `apps/desktop` passes a switch that trusts exactly this address, or the microphone and camera would be refused.
- **Screen sharing** exists only in WebView2 on Windows. Android's web view offers the function but always refuses, and iOS has none, so anti-cheating interviews need a Windows computer.
- **Dropdown lists** are drawn by the app's own styles where the web view supports `appearance: base-select`. Elsewhere, such as on iOS, the system shows its own list.
- **Speech recognition** is missing from all three web views. Without a speech-to-text provider, candidates type.
- **Android** uses its own manifest and `MainActivity.kt`, in `apps/mobile/android`, for links, the Back button and downloads. The manifest also keeps one running copy of the app, and keeps the sign-in out of cloud backups.
- **Android** can close the app's window and open it again, for example after a change of theme. Dioxus 0.7 can't follow: its Rust side belongs to the first window and ends the process with it. The manifest therefore says that the app handles every such change itself. If Android replaces the window anyway, `MainActivity.kt` ends the process, and Android opens the app in a new one.
- **Android** can end the app's process while people use it: when memory runs out, or when another app that it was using stops. The web view itself loads fonts from Google Play services whenever it starts, so an update of Play services at that moment ends Evalora too. The manifest (`stateNotNeeded`) makes Android open the app again with the link that started it, instead of leaving people on their home screen. A candidate who came through an invitation is back at the interview and can continue it.
- **Android** sometimes reports a message from the page together with a window event, and tao 0.34, which Dioxus 0.7 uses, then misses the message. At the start this left an empty screen. `apps/mobile` makes the app look for messages four times a second. Remove that with Dioxus 0.8, because [tao 0.37 has the fix](https://github.com/tauri-apps/tao/pull/1304).
- **Android** has a certificate store that the HTTP client can reach only through a Java library `dx` does not add. The Android build carries Mozilla's root certificates instead.

## Decisions

| Decision | Why |
|---|---|
| Rewrite instead of a fork | The brief asks for Rust and Dioxus. Aural's product behaviour is the reference, not its code |
| Apps for Windows, Android and iOS, and no web app | A product decision. The cost is that candidates install an app before an interview. The server keeps small pages for links, so emails still work everywhere |
| Runtime-checked SQL | Contributors can build without a database. Integration tests run every repository against real PostgreSQL |
| Reads return JSON built by PostgreSQL | One query returns a record with its nested lists, straight into the API types. There are no N+1 queries and no second set of row types |
| Access token in memory, refresh token in the web view's IndexedDB | Only the app itself can read that storage. Each server has its own entry, so a token never goes to another one. Unlike local storage, which Android's web view saves only after five seconds, it is written at once. An old token counts as stolen, so losing the newest one would sign the person out |
| No cookies and no CORS headers in the API | The apps send tokens in headers, so another website can't act for a signed-in person. One short-lived cookie remains, in the browser that signs in with Google or GitHub |
| Google and GitHub sign-in in the system browser | People see the real address and use the sign-in they already have there. Google refuses web views inside apps |
| Sign-out takes effect at once | Every request checks that the device is still signed in, instead of waiting for the access token to expire |
| Refresh-token families | Replaying a used token revokes the whole family |
| Email outbox table | An SMTP outage delays mail instead of losing it |
| The stylesheet is in the page that hosts the app, not added when the app starts | Otherwise the first screen can appear unstyled, then jump and make a click miss |
| Code runs only in an external sandbox | Untrusted code never shares a process, filesystem or network with the server |
| No Redis | A single server needs none. Rate limits and live rooms are in-process; `docs/deployment` covers what changes when scaling out |

## Risks

| Risk | Mitigation |
|---|---|
| Microphone and camera permissions behave differently in the web views of Android and iOS | Permissions declared for both; voice falls back to text. **Not yet verified on a device** |
| Candidates don't want to install an app, or can't on a work computer | None in the product. Teams can plan for it: say so in the invitation, and offer another way to take part |
| Voice latency adds up across STT, LLM and TTS | Speech starts at the first complete sentence; providers are configurable separately |
| WebRTC fails behind strict NATs | TURN servers are configurable. Recording does not depend on the peer connection |
| Echo triggers false interruptions | The web view's echo cancellation is on, and a higher VAD threshold applies during playback |
| Model returns invalid JSON | Tolerant extraction, schema validation and one repair attempt, then a clear error |
| Prompt injection from resumes or answers | Untrusted text is delimited, and the engine rather than the model controls progress and access |
