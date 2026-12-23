-- Interviews, questions, candidates and invitations.

CREATE TABLE interviews (
    id               uuid PRIMARY KEY,
    organization_id  uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    project_id       uuid NOT NULL,
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    title            text NOT NULL,
    description      text NOT NULL DEFAULT '',
    objective        text NOT NULL DEFAULT '',
    instructions     text NOT NULL DEFAULT '',    -- shown to the candidate before starting
    kind             text NOT NULL DEFAULT 'technical'
                     CHECK (kind IN ('technical', 'behavioral', 'hr', 'managerial', 'research', 'custom')),
    job_title        text NOT NULL DEFAULT '',
    job_description  text NOT NULL DEFAULT '',
    experience_level text NOT NULL DEFAULT '',
    skills           text[] NOT NULL DEFAULT '{}',
    language         text NOT NULL DEFAULT 'en',
    status           text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'archived')),
    public_slug      text NOT NULL UNIQUE,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    -- A project and its interviews can never belong to different organizations.
    FOREIGN KEY (project_id, organization_id) REFERENCES projects (id, organization_id) ON DELETE CASCADE
);
CREATE INDEX interviews_org_idx ON interviews (organization_id, created_at DESC);
CREATE INDEX interviews_project_idx ON interviews (project_id, created_at DESC);

CREATE TABLE interview_settings (
    interview_id      uuid PRIMARY KEY REFERENCES interviews (id) ON DELETE CASCADE,
    ai_name           text NOT NULL DEFAULT 'Evalora',
    ai_persona        text NOT NULL DEFAULT '',
    ai_tone           text NOT NULL DEFAULT 'professional' CHECK (ai_tone IN ('casual', 'professional', 'formal', 'friendly')),
    follow_up_depth   text NOT NULL DEFAULT 'moderate' CHECK (follow_up_depth IN ('none', 'light', 'moderate', 'deep')),
    target_minutes    integer CHECK (target_minutes BETWEEN 5 AND 240),  -- pacing hint only, never a cut-off
    chat_enabled      boolean NOT NULL DEFAULT true,
    voice_enabled     boolean NOT NULL DEFAULT true,
    video_enabled     boolean NOT NULL DEFAULT false,
    invite_only       boolean NOT NULL DEFAULT false,
    recording_enabled boolean NOT NULL DEFAULT false,
    integrity_enabled boolean NOT NULL DEFAULT false,
    require_fullscreen boolean NOT NULL DEFAULT false,
    CHECK (chat_enabled OR voice_enabled OR video_enabled)
);

CREATE TABLE evaluation_criteria (
    id           uuid PRIMARY KEY,
    interview_id uuid NOT NULL REFERENCES interviews (id) ON DELETE CASCADE,
    name         text NOT NULL,
    description  text NOT NULL DEFAULT '',
    weight       integer NOT NULL DEFAULT 1 CHECK (weight BETWEEN 1 AND 10),
    position     integer NOT NULL
);
CREATE INDEX evaluation_criteria_interview_idx ON evaluation_criteria (interview_id, position);

CREATE TABLE question_categories (
    id              uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name            text NOT NULL,
    UNIQUE (organization_id, name)
);

-- interview_id NULL marks a reusable library question.
CREATE TABLE interview_questions (
    id                uuid PRIMARY KEY,
    organization_id   uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    interview_id      uuid REFERENCES interviews (id) ON DELETE CASCADE,
    category_id       uuid REFERENCES question_categories (id) ON DELETE SET NULL,
    position          integer NOT NULL DEFAULT 0,
    section           text NOT NULL DEFAULT '',
    kind              text NOT NULL CHECK (kind IN ('open_ended', 'single_choice', 'multiple_choice', 'coding',
                                                    'system_design', 'whiteboard', 'behavioral', 'scenario')),
    difficulty        text NOT NULL DEFAULT 'medium' CHECK (difficulty IN ('easy', 'medium', 'hard')),
    text              text NOT NULL,
    description       text NOT NULL DEFAULT '',
    options           jsonb NOT NULL DEFAULT '[]',   -- [{label, is_correct}]
    expected_answer   text NOT NULL DEFAULT '',
    rubric            text NOT NULL DEFAULT '',
    follow_up_prompts jsonb NOT NULL DEFAULT '[]',
    starter_language  text NOT NULL DEFAULT '',
    starter_code      text NOT NULL DEFAULT '',
    test_cases        jsonb NOT NULL DEFAULT '[]',   -- [{input, expected_output, is_hidden}]
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interview_questions_interview_idx ON interview_questions (interview_id, position);
CREATE INDEX interview_questions_org_idx ON interview_questions (organization_id, created_at DESC);

CREATE TABLE candidates (
    id              uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name            text NOT NULL,
    email           text NOT NULL DEFAULT '',
    phone           text NOT NULL DEFAULT '',
    headline        text NOT NULL DEFAULT '',
    education       text NOT NULL DEFAULT '',
    work_experience text NOT NULL DEFAULT '',
    skills          text[] NOT NULL DEFAULT '{}',
    notes           text NOT NULL DEFAULT '',
    resume_key      text,                          -- object storage key
    resume_text     text NOT NULL DEFAULT '',
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX candidates_org_idx ON candidates (organization_id, created_at DESC);
CREATE UNIQUE INDEX candidates_org_email_key ON candidates (organization_id, lower(email)) WHERE email <> '';

CREATE TABLE candidate_invitations (
    id           uuid PRIMARY KEY,
    interview_id uuid NOT NULL REFERENCES interviews (id) ON DELETE CASCADE,
    candidate_id uuid NOT NULL REFERENCES candidates (id) ON DELETE CASCADE,
    token_hash   bytea NOT NULL UNIQUE,
    token_cipher bytea NOT NULL,                   -- lets the team copy the link again
    status       text NOT NULL DEFAULT 'not_started'
                 CHECK (status IN ('invited', 'not_started', 'in_progress', 'completed', 'reviewed', 'rejected')),
    expires_at   timestamptz NOT NULL,
    emailed_at   timestamptz,
    reminded_at  timestamptz,
    revoked_at   timestamptz,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (interview_id, candidate_id)
);
CREATE INDEX candidate_invitations_candidate_idx ON candidate_invitations (candidate_id);

CREATE TRIGGER interviews_updated_at BEFORE UPDATE ON interviews FOR EACH ROW EXECUTE FUNCTION set_updated_at();
CREATE TRIGGER interview_questions_updated_at BEFORE UPDATE ON interview_questions FOR EACH ROW EXECUTE FUNCTION set_updated_at();
CREATE TRIGGER candidates_updated_at BEFORE UPDATE ON candidates FOR EACH ROW EXECUTE FUNCTION set_updated_at();
