-- 010: settings the dashboard and the agents share; alerts that replace
-- each other; the database closed to the public API keys.
--
-- Alerts, release notices and the daily retention run used to need an
-- external scheduler calling /api/cron-check-notifications every 15 minutes.
-- From 0.5.1 the agents do it: the dashboard writes its own address here
-- (dashboard_url), and every agent's daemon asks that address to run the
-- checks every 15 minutes. alerts_check records the last run, so with several
-- agents the checks still run at most once every 10 minutes. The external
-- scheduler keeps working. Safe to run more than once.

CREATE TABLE IF NOT EXISTS app_settings (
    key        TEXT PRIMARY KEY,
    value      JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The row the checks claim before they run (see /api/agent-check).
INSERT INTO app_settings (key, value, updated_at)
VALUES ('alerts_check', '{}'::jsonb, 'epoch')
ON CONFLICT (key) DO NOTHING;

-- Only the service key (dashboard functions and agents) touches it.
ALTER TABLE app_settings ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON app_settings FROM anon, authenticated;

-- sync_log never had row-level security (001 left it out), so anyone with the
-- project's public anon key could read, change or delete it through the API.
-- The agents write it with the service key, which bypasses RLS: nothing breaks.
ALTER TABLE sync_log ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON sync_log FROM anon, authenticated;

-- Alerts that replace each other (0.5.1). Each sent alert keeps its message
-- id on Telegram / Discord: a newer alert on the same subject (thread) deletes
-- the older message, and once its period is over (resolve_at) the message is
-- edited to say so (resolved_text), then resolved_at is set.
ALTER TABLE notification_history ADD COLUMN IF NOT EXISTS thread TEXT;
ALTER TABLE notification_history ADD COLUMN IF NOT EXISTS message_ref TEXT;
ALTER TABLE notification_history ADD COLUMN IF NOT EXISTS resolve_at TIMESTAMPTZ;
ALTER TABLE notification_history ADD COLUMN IF NOT EXISTS resolved_text TEXT;
ALTER TABLE notification_history ADD COLUMN IF NOT EXISTS resolved_at TIMESTAMPTZ;
CREATE INDEX IF NOT EXISTS idx_notif_open
    ON notification_history(user_id, channel, thread)
    WHERE resolved_at IS NULL AND message_ref IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Closed to the public keys (security review, 0.5.1)
--
-- Supabase serves every table and function in `public` to anyone holding the
-- project's anon key, and to any signed-in Supabase user, limited only by RLS
-- and grants. Nothing in Claude Telemetry uses those keys against the database:
-- the dashboard functions and the agents use the service key. So:
--   - "Service can insert notifications" let anyone (anon included) insert
--     notification_history rows: fill the database, silence a user's alerts, or
--     make their bot edit or delete messages (message_ref, 010). Dropped.
--   - user_preferences could be written directly by its owner, skipping the
--     dashboard's checks (webhook URL, Telegram setup). Dropped.
--   - anon and authenticated lose every grant on tables, sequences and functions,
--     now and for objects created later, so a table or function added without
--     RLS (as sync_log was) is still closed.
-- The read policies stay (harmless without grants). Safe to run more than once.
-- ---------------------------------------------------------------------------
DROP POLICY IF EXISTS "Service can insert notifications" ON notification_history;
DROP POLICY IF EXISTS "Users insert own preferences" ON user_preferences;
DROP POLICY IF EXISTS "Users update own preferences" ON user_preferences;

REVOKE ALL ON ALL TABLES IN SCHEMA public FROM anon, authenticated;
REVOKE ALL ON ALL SEQUENCES IN SCHEMA public FROM anon, authenticated;
REVOKE EXECUTE ON ALL FUNCTIONS IN SCHEMA public FROM PUBLIC, anon, authenticated;
GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO service_role;

ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON TABLES FROM anon, authenticated;
ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON SEQUENCES FROM anon, authenticated;
ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE EXECUTE ON FUNCTIONS FROM PUBLIC, anon, authenticated;
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT EXECUTE ON FUNCTIONS TO service_role;

-- Advisor lint "function_search_path_mutable" (their EXECUTE is revoked anyway).
DO $$
BEGIN
    IF to_regprocedure('get_usage_summary(date, date, uuid)') IS NOT NULL THEN
        ALTER FUNCTION get_usage_summary(date, date, uuid) SET search_path = public;
    END IF;
    IF to_regprocedure('get_effort_breakdown(date, date, uuid)') IS NOT NULL THEN
        ALTER FUNCTION get_effort_breakdown(date, date, uuid) SET search_path = public;
    END IF;
END $$;
