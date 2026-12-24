# Database

PostgreSQL 15 or newer. Migrations live in [`migrations/`](../../migrations), are embedded in the server binary, and run at startup.

There are no billing, plan, credit, quota or usage-metering tables.

## Entity relationships

```mermaid
erDiagram
  users ||--|| user_profiles : has
  users ||--o{ oauth_accounts : "signs in with"
  users ||--o{ refresh_tokens : holds
  users ||--o{ one_time_tokens : "verifies or resets with"
  users ||--o{ organization_members : joins
  organizations ||--o{ organization_members : has
  organizations ||--o{ team_invitations : sends
  organizations ||--o{ projects : owns
  organizations ||--o{ ai_provider_configs : configures
  organizations ||--o{ api_keys : issues
  organizations ||--o{ audit_logs : records
  projects ||--o{ project_members : restricts
  projects ||--o{ interviews : contains
  interviews ||--|| interview_settings : has
  interviews ||--o{ evaluation_criteria : "scored on"
  interviews ||--o{ interview_questions : asks
  organizations ||--o{ interview_questions : "keeps in library"
  question_categories |o--o{ interview_questions : groups
  organizations ||--o{ candidates : tracks
  candidates ||--o{ candidate_invitations : receives
  interviews ||--o{ candidate_invitations : "invites to"
  interviews ||--o{ interview_sessions : runs
  candidate_invitations |o--o| interview_sessions : starts
  interview_sessions ||--o{ session_messages : transcript
  interview_sessions ||--o{ session_answers : "choices, code, drawings"
  interview_sessions ||--o{ session_events : integrity
  interview_sessions ||--o{ session_recordings : media
  interview_sessions ||--o| evaluation_reports : "evaluated by"
  evaluation_reports ||--o{ evaluation_scores : details
  users ||--o{ practice_sessions : practises
  interviews ||--o{ practice_sessions : "based on"
  practice_sessions ||--o{ practice_attempts : has
  users ||--o{ answer_bank : saves
  users ||--o{ notifications : receives
```

`email_outbox` and `support_tickets` stand alone.

## Conventions

- **Keys** are UUIDv7, so they are unguessable enough to expose and still index in creation order. Append-only rows (`session_messages`, `session_events`) use `bigint` identities, because their order matters.
- **Enumerations** are `text` with a `CHECK` constraint. The same values are Rust enums in `evalora-domain`; an integration test checks that the two agree.
- **Tenancy**: every organization-owned row carries `organization_id`, and repository queries filter on it. A composite foreign key stops an interview from pointing at another organization's project.
- **Secrets**: tokens and API keys are stored as SHA-256 hashes of high-entropy random values. Values that must be read back (provider keys, invitation links) are encrypted with AES-256-GCM.
- **Deleting a user** removes their practice history, answers and credentials, but keeps organization records they created.

- **One-time tokens** (`one_time_tokens`) serve three purposes: confirming an email address, resetting a password, and `app_sign_in`, the code that carries a Google or GitHub sign-in from the browser to the app.

## Invitation statuses

| Status | Set when |
|---|---|
| `invited` | The invitation is created |
| `not_started` | The candidate opens the link |
| `in_progress` | The interview starts |
| `completed` | The interview ends |
| `reviewed`, `rejected` | A person records a decision on the report |

## History

- **Editing an interview** never changes past transcripts. Questions that were already answered are marked with `removed_at` instead of being deleted, so old transcripts and reports keep their questions.
- **Access** in lists comes from the function `project_roles(organization, viewer)`. It is the SQL form of `project_role` in `evalora-domain`, and a test checks that both agree.
