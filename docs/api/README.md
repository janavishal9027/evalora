# API

The Windows, Android and iOS apps use the same REST API that is open to you. Every path starts with `/api/v1`.

The server publishes a complete OpenAPI 3.1 description of itself at `/api/v1/openapi.json`. It is generated from the running routes, so it always matches the version you have. Import it into a tool such as Postman or Insomnia, or generate a client from it.

## Sign in with an API key

Create a key under **Project Settings → API keys**. It is shown once.

```sh
curl https://evalora.example.com/api/v1/orgs/$ORG/interviews \
  -H "Authorization: Bearer evk_..."
```

A key acts as the person who created it, with their current role, but only inside the organization it was made for. It can't change that person's account, create more keys, or keep working after they leave the organization. Keys can expire and can be withdrawn at any time.

`ORG` is the organization's ID, which `GET /me` returns.

## Other tokens

| Token | Who has it | Lasts |
|---|---|---|
| Access token | A signed-in person | 15 minutes |
| Refresh token | The person's device | 30 days, replaced on each use |
| Session token | A candidate. Reaches one interview session and nothing else | Until an hour after the interview ends |

WebSocket connections send the token as the second subprotocol: `Sec-WebSocket-Protocol: evalora, <token>`.

## Answers and errors

Requests and answers are JSON unless noted. Lists accept `limit` and `offset` and return `{ "items": [...], "total": 123 }`.

Errors always have this form. `fields` names the inputs that need correcting:

```json
{ "error": { "code": "invalid", "message": "Check the highlighted fields.", "fields": { "email": "Enter a valid email address." } } }
```

| Status | Meaning |
|---|---|
| 400, 422 | The request is not valid |
| 401 | The token is missing, wrong or expired |
| 403 | You can see this, but your role doesn't allow the action |
| 404 | It doesn't exist, or you aren't allowed to know that it does |
| 409 | It conflicts with the current state, such as a closed interview |
| 429 | Too many requests. `Retry-After` says how many seconds to wait |
| 502 | The AI or speech provider returned an error. The message says which |
| 503 | A service this needs isn't set up, such as an AI provider or the code sandbox |

## Example: invite a candidate and read the report

```sh
API=https://evalora.example.com/api/v1
AUTH="Authorization: Bearer evk_..."

# 1. Add the candidate.
curl "$API/orgs/$ORG/candidates" -H "$AUTH" -H 'Content-Type: application/json' \
  -d '{ "name": "Noor Haddad", "email": "noor@example.com" }'

# 2. Send a personal link to a published interview.
curl "$API/interviews/$INTERVIEW/invitations" -H "$AUTH" -H 'Content-Type: application/json' \
  -d '{ "candidate_ids": ["'$CANDIDATE'"], "expires_in_days": 7, "send_email": true }'

# Or add and invite new people in one step, up to 200 at a time.
curl "$API/interviews/$INTERVIEW/invitations" -H "$AUTH" -H 'Content-Type: application/json' \
  -d '{ "people": [{ "name": "Noor Haddad", "email": "noor@example.com" }], "expires_in_days": 7, "send_email": true }'

# 3. Later, find the session and read its transcript and report.
curl "$API/orgs/$ORG/sessions?interview_id=$INTERVIEW" -H "$AUTH"
curl "$API/sessions/$SESSION" -H "$AUTH"
```

## Endpoints

### Authentication

| Method | Path | What it does |
|---|---|---|
| `GET` | `/auth/options` | Sign-in methods this server offers |
| `POST` | `/auth/register` | Create an account |
| `POST` | `/auth/login` | Sign in with email and password |
| `POST` | `/auth/refresh` | Exchange a refresh token for new tokens |
| `POST` | `/auth/logout` | Sign out this device |
| `POST` | `/auth/verify-email` | Confirm an email address |
| `POST` | `/auth/resend-verification` | Send the confirmation email again |
| `POST` | `/auth/forgot-password` | Email a password reset link |
| `POST` | `/auth/reset-password` | Choose a new password with an emailed token |
| `GET` | `/auth/oauth/{provider}/start` | Redirect a browser to Google or GitHub. `challenge` is the SHA-256 hash of the app's secret, as URL-safe Base64 |
| `GET` | `/auth/oauth/{provider}/callback` | Where Google or GitHub returns to. Sends the browser to a page that opens the app with a code |
| `POST` | `/auth/oauth/token` | Exchange the code and the app's secret for tokens. A code works once, for five minutes |

### Account

| Method | Path | What it does |
|---|---|---|
| `GET` | `/me` | The signed-in person and their organizations |
| `PUT` | `/me` | Update name, headline and theme |
| `DELETE` | `/me` | Delete the account |
| `PUT` | `/me/password` | Change the password and sign out other devices |
| `GET` | `/me/devices` | Devices that are signed in |
| `DELETE` | `/me/devices/{id}` | Sign out a device |
| `GET` | `/notifications` | Recent notifications. `total` counts the unread ones |
| `POST` | `/notifications/read` | Mark every notification as read |
| `POST` | `/notifications/{id}/read` | Mark one notification as read |
| `POST` | `/team-invitations/accept` | Join an organization with an emailed token |
| `POST` | `/support` | Send a message to the people who run this server |

### Organizations

| Method | Path | What it does |
|---|---|---|
| `POST` | `/orgs` | Create an organization |
| `PUT` | `/orgs/{org}` | Rename an organization |
| `DELETE` | `/orgs/{org}` | Delete an organization and everything in it |
| `GET` | `/orgs/{org}/dashboard` | Totals, trends and recent activity |
| `GET` | `/orgs/{org}/members` | List members |
| `PUT` | `/orgs/{org}/members/{user}` | Change a member's role |
| `DELETE` | `/orgs/{org}/members/{user}` | Remove a member, or leave |
| `GET` | `/orgs/{org}/invitations` | List pending team invitations |
| `POST` | `/orgs/{org}/invitations` | Invite someone to the team |
| `DELETE` | `/orgs/{org}/invitations/{id}` | Withdraw a team invitation |

### Organization settings

| Method | Path | What it does |
|---|---|---|
| `GET` | `/orgs/{org}/ai-providers` | List AI providers. Keys are never returned |
| `POST` | `/orgs/{org}/ai-providers` | Add an AI provider |
| `PUT` | `/orgs/{org}/ai-providers/{id}` | Update an AI provider |
| `DELETE` | `/orgs/{org}/ai-providers/{id}` | Remove an AI provider |
| `POST` | `/orgs/{org}/ai-providers/{id}/test` | Check that a provider answers |
| `GET` | `/orgs/{org}/api-keys` | List API keys |
| `POST` | `/orgs/{org}/api-keys` | Create an API key. Its secret is shown once |
| `DELETE` | `/orgs/{org}/api-keys/{id}` | Revoke an API key |
| `GET` | `/orgs/{org}/audit-log` | Sensitive actions, newest first |

### Projects

| Method | Path | What it does |
|---|---|---|
| `GET` | `/orgs/{org}/projects` | List projects you can see |
| `POST` | `/orgs/{org}/projects` | Create a project |
| `GET` | `/projects/{id}` | Read a project |
| `PUT` | `/projects/{id}` | Update or archive a project |
| `DELETE` | `/projects/{id}` | Delete an empty project |
| `GET` | `/projects/{id}/members` | List people added to a project |
| `PUT` | `/projects/{id}/members/{user}` | Add someone or change their project role |
| `DELETE` | `/projects/{id}/members/{user}` | Remove someone from a project |

### Interviews

| Method | Path | What it does |
|---|---|---|
| `GET` | `/orgs/{org}/interviews` | List interviews. `days`, `invite_only`, `status` and `search` filter; `sort` orders, such as `-created` |
| `POST` | `/orgs/{org}/interviews` | Create an interview with its questions |
| `POST` | `/orgs/{org}/interviews/generate` | Draft an interview from a brief, or change a draft with `revise`. Nothing is saved. Send `Accept: application/x-ndjson` to follow the model while it writes |
| `GET` | `/interviews/{id}` | Read an interview |
| `PUT` | `/interviews/{id}` | Replace an interview's content |
| `DELETE` | `/interviews/{id}` | Delete an interview with its sessions and recordings |
| `PUT` | `/interviews/{id}/status` | Publish, unpublish or archive |
| `POST` | `/interviews/{id}/duplicate` | Copy an interview as a new draft |
| `POST` | `/interviews/{id}/preview` | Try an interview as a candidate. Previews are not counted |
| `GET` | `/interviews/{id}/participants` | List everyone who was invited or took part, with totals |
| `GET` | `/interviews/{id}/invitations` | List candidate invitations |
| `POST` | `/interviews/{id}/invitations` | Invite candidates, or new people who are added first |
| `POST` | `/invitations/{id}/resend` | Extend an invitation by 7 days and email it again |
| `DELETE` | `/invitations/{id}` | Withdraw an invitation |

### Questions

| Method | Path | What it does |
|---|---|---|
| `GET` | `/orgs/{org}/questions` | Search questions in interviews and the library |
| `POST` | `/orgs/{org}/questions` | Add a question to the library |
| `PUT` | `/questions/{id}` | Update a question |
| `DELETE` | `/questions/{id}` | Delete a question. Past answers are kept |
| `POST` | `/questions/{id}/copy` | Copy a question to the library or an interview |
| `GET` | `/orgs/{org}/question-categories` | List categories |
| `POST` | `/orgs/{org}/question-categories` | Create a category |
| `DELETE` | `/orgs/{org}/question-categories/{id}` | Delete a category. Its questions stay |

### Documents

| Method | Path | What it does |
|---|---|---|
| `POST` | `/orgs/{org}/documents/text` | Read the text of an uploaded PDF. Nothing is saved |
| `POST` | `/orgs/{org}/documents/link` | Read the text of a public web page or PDF. Nothing is saved |

### Candidates

| Method | Path | What it does |
|---|---|---|
| `GET` | `/orgs/{org}/candidates` | List candidates with their invitations |
| `POST` | `/orgs/{org}/candidates` | Add a candidate |
| `POST` | `/orgs/{org}/candidates/import` | Import candidates from CSV or XLSX |
| `POST` | `/orgs/{org}/candidates/parse-resume` | Read fields from a PDF resume. Nothing is saved |
| `GET` | `/candidates/{id}` | Read a candidate |
| `PUT` | `/candidates/{id}` | Update a candidate |
| `DELETE` | `/candidates/{id}` | Delete a candidate and their resume |
| `GET` | `/candidates/{id}/resume` | Download the resume |
| `POST` | `/candidates/{id}/resume` | Upload a PDF resume |

### Sessions and reports

| Method | Path | What it does |
|---|---|---|
| `GET` | `/orgs/{org}/sessions` | List interview sessions |
| `GET` | `/sessions/{id}` | Read a session with its transcript, answers and report |
| `DELETE` | `/sessions/{id}` | Delete a session and its recordings |
| `POST` | `/sessions/{id}/evaluate` | Queue a new AI evaluation |
| `PUT` | `/sessions/{id}/review` | Record a person's decision |
| `GET` | `/sessions/{id}/recordings/{recording}` | Download a recording segment |
| `GET` | `/sessions/{id}/observe` | Watch a video interview live (WebSocket signalling for WebRTC) |

### Taking an interview

| Method | Path | What it does |
|---|---|---|
| `GET` | `/public/interviews/{slug}` | Read a published interview's start page |
| `POST` | `/public/interviews/{slug}/sessions` | Start an interview from its public link |
| `GET` | `/public/invitations/{token}` | Open a personal invitation |
| `POST` | `/public/invitations/{token}/sessions` | Start or resume an invited interview |
| `GET` | `/live` | The session's current state and transcript |
| `POST` | `/live/turns` | Reply, skip or go back. Send `Accept: application/x-ndjson` to stream the interviewer's words |
| `PUT` | `/live/answer` | Save choices, code or a drawing for a question |
| `POST` | `/live/run-code` | Run code in the sandbox |
| `POST` | `/live/events` | Report an integrity event |
| `POST` | `/live/recordings` | Upload the next segment of a recording: `kind` is `audio`, `video` or `screen` |
| `POST` | `/live/complete` | End the interview |
| `GET` | `/live/voice` | Talk with the interviewer (WebSocket) |
| `GET` | `/live/signal` | WebRTC signalling for live observers (WebSocket) |

### Practice

| Method | Path | What it does |
|---|---|---|
| `GET` | `/practice-sessions` | Your practice history |
| `POST` | `/practice-sessions` | Start practising an interview |
| `GET` | `/practice-sessions/{id}` | Read a practice session with its attempts |
| `DELETE` | `/practice-sessions/{id}` | Delete a practice session |
| `POST` | `/practice-sessions/{id}/attempts` | Answer a question and get coaching |
| `POST` | `/practice-sessions/{id}/suggest` | Write a sample answer from your background |
| `POST` | `/practice-sessions/{id}/complete` | Finish a practice session |
| `POST` | `/orgs/{org}/speech/transcribe` | Turn recorded speech into text |
| `POST` | `/orgs/{org}/speech/synthesize` | Turn text into speech. Returns audio |

### Answer bank

| Method | Path | What it does |
|---|---|---|
| `GET` | `/answer-bank` | Search your saved answers |
| `POST` | `/answer-bank` | Save an answer |
| `PUT` | `/answer-bank/{id}` | Update a saved answer |
| `DELETE` | `/answer-bank/{id}` | Delete a saved answer |
| `POST` | `/answer-bank/generate` | Draft an answer with AI. Nothing is saved |
