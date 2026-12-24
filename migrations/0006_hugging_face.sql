-- Hugging Face joins the AI providers.
ALTER TABLE ai_provider_configs
    DROP CONSTRAINT ai_provider_configs_kind_check,
    ADD CONSTRAINT ai_provider_configs_kind_check
        CHECK (kind IN ('openai', 'gemini', 'claude', 'openrouter', 'huggingface', 'ollama', 'openai_compatible'));
