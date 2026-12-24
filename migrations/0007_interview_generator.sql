-- What the interview generator lets people choose.

-- Candidates may skip an optional question. It is scored only when answered.
ALTER TABLE interview_questions ADD COLUMN is_required boolean NOT NULL DEFAULT true;

-- Camera, microphone and screen sharing are mandatory, and text from outside can't be pasted.
ALTER TABLE interview_settings ADD COLUMN anti_cheating_enabled boolean NOT NULL DEFAULT false;

-- 'light' now means no follow-ups, which was 'none'. Interviews that allowed
-- one follow-up keep asking them.
ALTER TABLE interview_settings DROP CONSTRAINT interview_settings_follow_up_depth_check;
UPDATE interview_settings
    SET follow_up_depth = CASE follow_up_depth WHEN 'none' THEN 'light' ELSE 'moderate' END
    WHERE follow_up_depth IN ('none', 'light');
ALTER TABLE interview_settings ADD CONSTRAINT interview_settings_follow_up_depth_check
    CHECK (follow_up_depth IN ('light', 'moderate', 'deep'));

-- A shared screen is recorded next to the camera.
ALTER TABLE session_recordings
    DROP CONSTRAINT session_recordings_kind_check,
    ADD CONSTRAINT session_recordings_kind_check CHECK (kind IN ('audio', 'video', 'screen'));
