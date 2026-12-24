# Evalora: Software Requirements Specification

**Intelligent Interviews. Smarter Evaluations.**

Evalora is an AI interview platform. A hiring team describes an interview, shares a link, and an AI interviewer runs the conversation by chat, voice or video. The team then reviews an evidence-based report. Individuals can rehearse against the same interviews in a separate practice mode.

Evalora is a Rust rewrite of the workflows in [Aural](https://github.com/1146345502/aural-oss) (MIT). It shares no runtime code with Aural. See [NOTICE](../NOTICE) for attribution.

## 1. Scope decisions

| Aural area | Evalora decision |
|---|---|
| Interview builder, AI generator, templates | Rebuilt |
| Chat, voice and video sessions | Rebuilt |
| Coding and whiteboard questions | Rebuilt. Code runs only in an external sandbox |
| Candidates, invitations, resume import | Rebuilt |
| Reports and dashboard analytics | Rebuilt, computed from database records |
| Practice, coaching, answer bank | Rebuilt |
| Organizations, projects, roles, developer API | Rebuilt with explicit RBAC |
| Billing, plans, credits, upgrade prompts, usage pages | **Not built** |
| Session time limits, token limits | **Not built** (see FR-2) |
| Next.js, React, Node.js, Supabase | Replaced by Dioxus, Axum and PostgreSQL |

## 2. Users and roles

| Role | Can do |
|---|---|
| Owner | Everything, including deleting the organization and transferring roles |
| Administrator | Manage members, projects, AI providers, API keys and all interviews |
| Interviewer | Create and run interviews, manage candidates, read reports |
| Reviewer | Read interviews and sessions, record a human decision on reports |
| Member | Read interviews in projects they can see, and practise |
| Candidate | No account. Holds a session token that reaches one session only |

A project is either visible to the whole organization or restricted to named members. A project membership can give a person a different role inside that project.

## 3. Functional requirements

### FR-1 Accounts
Email and password (Argon2id), Google and GitHub OAuth2 through the system browser, email verification, password recovery, short-lived JWT access tokens, rotating refresh tokens with reuse detection, and a list of active sessions that can be revoked.

### FR-2 No commercial restrictions
There are no plans, credits, quotas, token limits or time limits, and no tables, endpoints or screens for them. An interview's *target duration* only guides the interviewer's pacing and never ends a session. Rate limits exist purely against abuse, and are the same for every account. Organizations bring their own AI provider keys and pay those providers directly.

### FR-3 Interviews
Create, edit, archive, delete, duplicate, preview, publish and unpublish. Organize by project; search, filter by time, access and status, sort, view as cards or a table, and export to CSV. Each interview has its content, settings, sessions and practices in one place. Questions and criteria are cards that are edited where they are and save themselves; they can be dragged into another order and copied from the library or another interview. New interviews are invite-only until someone creates a shareable link. Settings cover job context, language, AI name, persona and tone, follow-up depth, channels, criteria, candidate instructions, invite-only access, recording and integrity monitoring.

### FR-4 AI generation
Turn a natural-language brief, and optionally a job description and a resume, into a title, description, instructions, sections, questions, difficulty, expected answers, rubrics, follow-ups and criteria. Starting texts for common purposes mark what to replace. Job descriptions and resumes come from a file, a web page or pasted text.

The questions appear while the model writes them. The user can edit the draft, describe a change for the AI to make, start again, or accept it, which creates and publishes the interview. Output is schema-validated. Nothing is saved until the user accepts it.

### FR-5 Questions
Eight types: open-ended, single choice, multiple choice, coding, system design, whiteboard, behavioral and scenario. (Aural's research type is covered by the *research* interview kind and deep follow-ups.) Categories, difficulty, expected answer, rubric, reorder, duplicate, and a reusable library.

### FR-6 Candidates
Manual entry, CSV/XLSX import, PDF resume upload with text and field extraction, and expiring single-candidate invitation links. An interview's Sessions tab adds and invites people in one step, up to 200 at a time, and lists everyone with score, duration, source and status, whether they were invited or used the shared link. Statuses: invited, not started, in progress, completed, reviewed, rejected.

### FR-7 Interview engine
The engine, not the model, owns progress. It tracks the current question and the follow-up budget, and decides which moves the model may make. Sessions resume after a disconnect. If no AI provider is configured, the interview runs in *scripted mode*: questions are asked verbatim without follow-ups, and the interface says so.

### FR-8 Voice
Server-side voice activity detection, utterance segmentation, pluggable STT and TTS, sentence-by-sentence speech, interruption handling, silence prompts and reconnection. With no TTS provider configured, the device's own voices are used where the web view offers them. Without an STT provider, candidates type.

### FR-9 Video
Camera and microphone preview, segmented recording uploads of the camera and of a shared screen, and live observation of both by a team member over WebRTC, signalled through the server's WebSocket.

### FR-10 Assessments
A code editor with test cases that run in an isolated sandbox, and a whiteboard with shapes, connectors, text, undo/redo and SVG export.

### FR-11 Evaluation
Per-question and per-criterion scores with quoted evidence, strengths, gaps and an optional recommendation that a human must confirm. Prompts forbid scoring on protected characteristics. If no provider is configured, the report says evaluation is unavailable; it never invents scores.

### FR-12 Practice
Text and voice practice on any accessible interview, coaching feedback, suggested answers, follow-ups, attempt history and score trends. Stored apart from candidate sessions and visible only to the person practising.

### FR-13 Answer bank
Save, categorize, tag with skills, search, edit, delete, generate with AI and reuse in practice.

### FR-14 Integrity monitoring
Configurable logging of tab visibility, focus loss, paste, full-screen exit and media permission changes. Candidates see what is monitored and must consent first. The interface describes these events as signals, not proof of cheating.

An optional anti-cheating mode goes further, in every channel. The camera, microphone and entire screen are required, and the interview waits while the screen isn't shared. Text can be pasted only if it was copied inside the interview. Leaving is noted and said to the candidate, and so is a second screen. Phones and tablets can't share their screen, so candidates need the Windows app for it, and the start page says so.

### FR-15 Notifications
In-app notifications and an email outbox with retries, covering invitations, reminders, completions and team invites.

### FR-16 Links
Every link in an email or message opens in the app, on each platform. Without the app, it shows where to get it. People can also paste a link into the app.

### FR-17 Developer API
The same `/api/v1` REST API the clients use, authenticated by organization API keys, with a generated OpenAPI 3.1 document.

## 4. Non-functional requirements

| Area | Requirement |
|---|---|
| Security | Input validation on every write, parameterized SQL only, secrets encrypted with AES-256-GCM, tokens stored as hashes, audit log for sensitive actions |
| Reliability | No `unwrap()` in request paths; provider timeouts, retries and fallback order |
| Performance | List endpoints paginated and indexed; no N+1 queries |
| Observability | Structured `tracing` logs with request IDs, liveness and readiness endpoints |
| Accessibility | Keyboard operable, visible focus, labelled controls, contrast-checked palette |
| Platforms | Windows 10 and 11, Android 10 and newer, iOS 16.4 and newer, from one shared Dioxus application. **Web, macOS and Linux apps are out of scope.** The server runs on Linux, or on Windows for development |

## 5. Known limits

- Monitoring inside an app cannot detect a second device, a virtual machine or another person in the room.
- Speech recognition quality, voices and languages depend on the configured provider.
- AI scores are assistance for a human reviewer, not hiring decisions.
- Everyone who takes part needs the app, including candidates.
- An interface test runs on Windows only. The phone apps share its code, but not its web view.

What is finished, and how each part was checked, is in the [roadmap](roadmap.md).
