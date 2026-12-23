-- The role a person holds in each project they can see. This mirrors
-- evalora_domain::rbac::project_role so that lists can be filtered in SQL.
-- An integration test checks that the two agree for every combination.
CREATE FUNCTION project_roles(organization uuid, viewer uuid)
RETURNS TABLE (project_id uuid, role text) LANGUAGE sql STABLE AS $$
    SELECT p.id,
           CASE WHEN m.role IN ('owner', 'administrator') THEN m.role ELSE COALESCE(pm.role, m.role) END
    FROM projects p
    JOIN organization_members m ON m.organization_id = p.organization_id AND m.user_id = viewer
    LEFT JOIN project_members pm ON pm.project_id = p.id AND pm.user_id = viewer
    WHERE p.organization_id = organization
      AND (m.role IN ('owner', 'administrator') OR pm.role IS NOT NULL OR p.visibility = 'organization')
$$;

-- Lets the worker find sessions that went quiet and invitations to remind.
CREATE INDEX interview_sessions_open_idx ON interview_sessions (last_activity_at) WHERE status = 'in_progress';
CREATE INDEX candidate_invitations_reminder_idx ON candidate_invitations (expires_at)
    WHERE reminded_at IS NULL AND revoked_at IS NULL;

-- A question that candidates already answered is hidden rather than deleted, so
-- editing an interview never erases past answers.
ALTER TABLE interview_questions ADD COLUMN removed_at timestamptz;

-- 'invited' until the candidate opens the link, 'not_started' until they begin.
ALTER TABLE candidate_invitations ALTER COLUMN status SET DEFAULT 'invited';
