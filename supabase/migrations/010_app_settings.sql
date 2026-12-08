-- 010: settings the dashboard and the agents share; sync_log locked down.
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
