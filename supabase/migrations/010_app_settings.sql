-- 010: settings the dashboard and the agents share; alerts that replace
-- each other; sync_log locked down.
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
