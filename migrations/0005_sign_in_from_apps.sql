-- Google and GitHub sign people in with the system browser. A code that works
-- once brings the result back to the app that started it.
ALTER TABLE one_time_tokens
    DROP CONSTRAINT one_time_tokens_purpose_check,
    ADD CONSTRAINT one_time_tokens_purpose_check
        CHECK (purpose IN ('verify_email', 'reset_password', 'app_sign_in'));
