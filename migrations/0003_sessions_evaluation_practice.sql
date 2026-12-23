-- Live sessions, evaluation reports, practice and the answer bank.

CREATE TABLE interview_sessions (
    id                 uuid PRIMARY KEY,
    organization_id    uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    interview_id       uuid NOT NULL REFERENCES interviews (id) ON DELETE CASCADE,
    candidate_id       uuid REFERENCES candidates (id) ON DELETE SET NULL,
    invitation_id      uuid UNIQUE REFERENCES candidate_invitations (id) ON DELETE SET NULL,
    is_preview         boolean NOT NULL DEFAULT false,   -- excluded from analytics
    participant_name   text NOT NULL,
    participant_email  text NOT NULL DEFAULT '',
    channel            text NOT NULL CHECK (channel IN ('chat', 'voice', 'video')),
    status             text NOT NULL DEFAULT 'in_progress' CHECK (status IN ('in_progress', 'completed', 'abandoned')),
    phase              text NOT NULL DEFAULT 'greeting' CHECK (phase IN ('greeting', 'asking', 'closing', 'completed')),
    question_index     integer NOT NULL DEFAULT 0,
    follow_ups_asked   integer NOT NULL DEFAULT 0,
    access_token_hash  bytea NOT NULL UNIQUE,
    monitoring_consent boolean NOT NULL DEFAULT false,
    started_at         timestamptz NOT NULL DEFAULT now(),
    last_activity_at   timestamptz NOT NULL DEFAULT now(),
    completed_at       timestamptz,
    active_seconds     integer NOT NULL DEFAULT 0        -- excludes long idle gaps
);
CREATE INDEX interview_sessions_org_idx ON interview_sessions (organization_id, started_at DESC);
CREATE INDEX interview_sessions_interview_idx ON interview_sessions (interview_id, started_at DESC);
CREATE INDEX interview_sessions_candidate_idx ON interview_sessions (candidate_id);

CREATE TABLE session_messages (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    session_id   uuid NOT NULL REFERENCES interview_sessions (id) ON DELETE CASCADE,
    question_id  uuid REFERENCES interview_questions (id) ON DELETE SET NULL,
    role         text NOT NULL CHECK (role IN ('interviewer', 'candidate')),
    source       text NOT NULL DEFAULT 'text' CHECK (source IN ('text', 'voice')),
    content      text NOT NULL,
    is_follow_up boolean NOT NULL DEFAULT false,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX session_messages_session_idx ON session_messages (session_id, id);

-- Structured answers: choices, code and whiteboards. Free text lives in session_messages.
CREATE TABLE session_answers (
    session_id       uuid NOT NULL REFERENCES interview_sessions (id) ON DELETE CASCADE,
    question_id      uuid NOT NULL REFERENCES interview_questions (id) ON DELETE CASCADE,
    selected_options integer[] NOT NULL DEFAULT '{}',
    code             text NOT NULL DEFAULT '',
    code_language    text NOT NULL DEFAULT '',
    execution        jsonb,
    whiteboard       jsonb,
    updated_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (session_id, question_id)
);

CREATE TABLE session_events (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    session_id  uuid NOT NULL REFERENCES interview_sessions (id) ON DELETE CASCADE,
    kind        text NOT NULL,
    detail      text NOT NULL DEFAULT '',
    occurred_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX session_events_session_idx ON session_events (session_id, id);

CREATE TABLE session_recordings (
    id            uuid PRIMARY KEY,
    session_id    uuid NOT NULL REFERENCES interview_sessions (id) ON DELETE CASCADE,
    kind          text NOT NULL CHECK (kind IN ('audio', 'video')),
    storage_key   text NOT NULL UNIQUE,
    content_type  text NOT NULL,
    size_bytes    bigint NOT NULL,
    segment_index integer NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (session_id, kind, segment_index)
);

CREATE TABLE evaluation_reports (
    id                 uuid PRIMARY KEY,
    session_id         uuid NOT NULL UNIQUE REFERENCES interview_sessions (id) ON DELETE CASCADE,
    status             text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'ready', 'failed')),
    overall_score      double precision CHECK (overall_score BETWEEN 0 AND 10),
    summary            text NOT NULL DEFAULT '',
    findings           jsonb NOT NULL DEFAULT '{}',  -- strengths, weaknesses, highlights, missing concepts, improvements
    recommendation     text CHECK (recommendation IN ('strong_yes', 'yes', 'mixed', 'no')),
    recommendation_why text NOT NULL DEFAULT '',
    model              text NOT NULL DEFAULT '',
    error              text NOT NULL DEFAULT '',
    human_decision     text CHECK (human_decision IN ('advance', 'hold', 'reject')),
    human_notes        text NOT NULL DEFAULT '',
    reviewed_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    reviewed_at        timestamptz,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX evaluation_reports_pending_idx ON evaluation_reports (updated_at) WHERE status IN ('pending', 'running');

CREATE TABLE evaluation_scores (
    id          uuid PRIMARY KEY,
    report_id   uuid NOT NULL REFERENCES evaluation_reports (id) ON DELETE CASCADE,
    scope       text NOT NULL CHECK (scope IN ('question', 'criterion')),
    question_id uuid REFERENCES interview_questions (id) ON DELETE SET NULL,
    label       text NOT NULL,
    score       double precision CHECK (score BETWEEN 0 AND 10),  -- NULL: not enough evidence
    weight      integer NOT NULL DEFAULT 1,
    feedback    text NOT NULL DEFAULT '',
    evidence    jsonb NOT NULL DEFAULT '[]',                      -- quotes from the transcript
    position    integer NOT NULL
);
CREATE INDEX evaluation_scores_report_idx ON evaluation_scores (report_id, scope, position);

-- Practice never touches interview_sessions, so it cannot leak into analytics or reports.
CREATE TABLE practice_sessions (
    id               uuid PRIMARY KEY,
    user_id          uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    interview_id     uuid NOT NULL REFERENCES interviews (id) ON DELETE CASCADE,
    channel          text NOT NULL DEFAULT 'chat' CHECK (channel IN ('chat', 'voice')),
    company          text NOT NULL DEFAULT '',
    job_description  text NOT NULL DEFAULT '',
    resume_text      text NOT NULL DEFAULT '',
    started_at       timestamptz NOT NULL DEFAULT now(),
    last_activity_at timestamptz NOT NULL DEFAULT now(),
    completed_at     timestamptz
);
CREATE INDEX practice_sessions_user_idx ON practice_sessions (user_id, started_at DESC);

CREATE TABLE practice_attempts (
    id                  uuid PRIMARY KEY,
    practice_session_id uuid NOT NULL REFERENCES practice_sessions (id) ON DELETE CASCADE,
    question_id         uuid NOT NULL REFERENCES interview_questions (id) ON DELETE CASCADE,
    attempt_number      integer NOT NULL,
    answer_text         text NOT NULL,
    score               double precision CHECK (score BETWEEN 0 AND 10),
    feedback            jsonb,
    created_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (practice_session_id, question_id, attempt_number)
);

CREATE TABLE answer_bank (
    id                uuid PRIMARY KEY,
    user_id           uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    source_attempt_id uuid REFERENCES practice_attempts (id) ON DELETE SET NULL,
    question_text     text NOT NULL,
    answer_text       text NOT NULL,
    category          text NOT NULL DEFAULT '',
    skills            text[] NOT NULL DEFAULT '{}',
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX answer_bank_user_idx ON answer_bank (user_id, updated_at DESC);

CREATE TRIGGER evaluation_reports_updated_at BEFORE UPDATE ON evaluation_reports FOR EACH ROW EXECUTE FUNCTION set_updated_at();
CREATE TRIGGER answer_bank_updated_at BEFORE UPDATE ON answer_bank FOR EACH ROW EXECUTE FUNCTION set_updated_at();
