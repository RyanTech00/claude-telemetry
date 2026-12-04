-- 008: plan limits as the Claude app shows them.
--
-- The agent now reads the same usage source as the Claude app (5-hour session,
-- weekly limit for all models, weekly limits for single models, where the week's
-- usage went). It keeps writing rate_limits rows, so alerts, retention and the
-- row-level security from earlier migrations apply unchanged; these columns
-- carry the rest. Safe to run more than once.

ALTER TABLE rate_limits ADD COLUMN IF NOT EXISTS source TEXT;
ALTER TABLE rate_limits ADD COLUMN IF NOT EXISTS five_hour_resets_at TIMESTAMPTZ;
ALTER TABLE rate_limits ADD COLUMN IF NOT EXISTS seven_day_resets_at TIMESTAMPTZ;
-- {"limits": [{kind, group, percent, severity, resets_at, model, surface, is_active}],
--  "breakdown": {"window_started_at", "rows": [{key, name, percent, percent_of_limit}]},
--  "extra_usage": {enabled, utilization, used_credits, monthly_limit, currency}}
ALTER TABLE rate_limits ADD COLUMN IF NOT EXISTS details JSONB;

COMMENT ON COLUMN rate_limits.source IS 'claude = the Claude app''s usage source; NULL = status line';
