-- 007_retention_and_fixes.sql  (v0.4.0)
--
-- 1. Data retention policy: keeps the Supabase free tier (500 MB) sustainable by
--    compacting/pruning high-volume tables. Runs once a day from the cron worker.
-- 2. Fix ORDER BY in the summary functions (they never sorted — see below), and
--    get_model_usage() so every model family shows up, not only Opus/Sonnet/Haiku.
-- 3. Machine status: agents report their sync interval.
-- 4. Hardening: RPC functions are only callable with the service key.
-- 5. Telegram notifications: bot token + chat, set up from Settings.
--
-- Safe to re-run.

-- ---------------------------------------------------------------------------
-- 1. Machine sync interval (written by the daemon, read by the dashboard status)
-- ---------------------------------------------------------------------------
ALTER TABLE machines ADD COLUMN IF NOT EXISTS sync_interval_minutes INTEGER;

-- Telegram: {bot_token, bot_username, chat_id, chat_name, enabled, link_code}.
-- Written only by /api/telegram; /api/preferences never returns the token.
ALTER TABLE user_preferences ADD COLUMN IF NOT EXISTS telegram JSONB;

-- ---------------------------------------------------------------------------
-- 2. ORDER BY fixes
--
-- In PL/pgSQL, the columns of RETURNS TABLE(...) are OUT variables. The select
-- lists below have no aliases, so "ORDER BY week_start" / "ORDER BY total_cost"
-- did not name a column: they resolved to the OUT variable (NULL at that point)
-- and the result came back in arbitrary order. That is why get_weekly_usage
-- could miss the current week and "top projects" were not the top ones.
-- Ordering by position fixes it without changing the signatures.
-- ---------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION get_project_costs(
    p_start_date DATE, p_end_date DATE, p_machine_id UUID DEFAULT NULL
) RETURNS TABLE(
    project TEXT, total_cost NUMERIC, total_tokens BIGINT,
    primary_model TEXT, machines_used BIGINT
) AS $$
BEGIN
    RETURN QUERY SELECT d.project,
        SUM(d.cost_usd)::NUMERIC, SUM(d.total_tokens)::BIGINT,
        (SELECT d2.model FROM daily_usage d2 WHERE d2.project = d.project
            AND d2.date BETWEEN p_start_date AND p_end_date
            AND (p_machine_id IS NULL OR d2.machine_id = p_machine_id)
            GROUP BY d2.model ORDER BY SUM(d2.cost_usd) DESC LIMIT 1),
        COUNT(DISTINCT d.machine_id)::BIGINT
    FROM daily_usage d
    WHERE d.date BETWEEN p_start_date AND p_end_date
        AND (p_machine_id IS NULL OR d.machine_id = p_machine_id)
    GROUP BY d.project ORDER BY 2 DESC, 1;
END; $$ LANGUAGE plpgsql SECURITY DEFINER SET search_path = public;

CREATE OR REPLACE FUNCTION get_weekly_rate_estimate(
    p_machine_id UUID DEFAULT NULL
) RETURNS TABLE(
    week_start DATE, week_cost NUMERIC, week_tokens BIGINT,
    avg_daily_cost NUMERIC, projected_weekly_cost NUMERIC, days_active INTEGER
) AS $$
BEGIN
    RETURN QUERY SELECT date_trunc('week', d.date)::DATE,
        SUM(d.cost_usd)::NUMERIC, SUM(d.total_tokens)::BIGINT,
        (SUM(d.cost_usd) / NULLIF(COUNT(DISTINCT d.date), 0))::NUMERIC,
        (SUM(d.cost_usd) / NULLIF(COUNT(DISTINCT d.date), 0) * 7)::NUMERIC,
        COUNT(DISTINCT d.date)::INTEGER
    FROM daily_usage d
    WHERE (p_machine_id IS NULL OR d.machine_id = p_machine_id)
    GROUP BY date_trunc('week', d.date) ORDER BY 1 DESC;
END; $$ LANGUAGE plpgsql SECURITY DEFINER SET search_path = public;

-- get_machine_summary also gains last_sync_at (full timestamp, for "Last Activity"
-- and the Online/Idle/Offline badge) and sync_interval_minutes. The return type
-- changes, so the function has to be dropped first.
DROP FUNCTION IF EXISTS get_machine_summary(DATE, DATE);
CREATE FUNCTION get_machine_summary(
    p_start_date DATE DEFAULT '2020-01-01', p_end_date DATE DEFAULT CURRENT_DATE
) RETURNS TABLE(
    machine_id UUID, machine_name TEXT, total_cost NUMERIC,
    total_tokens BIGINT, days_active INTEGER, last_activity DATE, top_project TEXT,
    last_sync_at TIMESTAMPTZ, sync_interval_minutes INTEGER
) AS $$
BEGIN
    RETURN QUERY SELECT m.id, m.name,
        COALESCE(SUM(d.cost_usd), 0)::NUMERIC,
        COALESCE(SUM(d.total_tokens), 0)::BIGINT,
        COUNT(DISTINCT d.date)::INTEGER, MAX(d.date),
        (SELECT d2.project FROM daily_usage d2 WHERE d2.machine_id = m.id
            AND d2.date BETWEEN p_start_date AND p_end_date
            GROUP BY d2.project ORDER BY SUM(d2.cost_usd) DESC LIMIT 1),
        m.last_sync_at,
        m.sync_interval_minutes
    FROM machines m
    LEFT JOIN daily_usage d ON d.machine_id = m.id AND d.date BETWEEN p_start_date AND p_end_date
    WHERE m.is_active = true
    GROUP BY m.id, m.name, m.last_sync_at, m.sync_interval_minutes
    ORDER BY 3 DESC, 2;
END; $$ LANGUAGE plpgsql SECURITY DEFINER SET search_path = public;

-- Per-model usage by day. get_usage_summary only has fixed opus/sonnet/haiku
-- columns, so any other family (Fable, ...) was missing from the model charts.
-- The dashboard groups these rows by family and by version itself.
CREATE OR REPLACE FUNCTION get_model_usage(
    p_start_date DATE, p_end_date DATE, p_machine_id UUID DEFAULT NULL
) RETURNS TABLE(date DATE, model TEXT, total_cost NUMERIC, total_tokens BIGINT) AS $$
BEGIN
    RETURN QUERY SELECT d.date, d.model,
        SUM(d.cost_usd)::NUMERIC, SUM(d.total_tokens)::BIGINT
    FROM daily_usage d
    WHERE d.date BETWEEN p_start_date AND p_end_date
        AND (p_machine_id IS NULL OR d.machine_id = p_machine_id)
    GROUP BY d.date, d.model
    ORDER BY 1, 2;
END; $$ LANGUAGE plpgsql SECURITY DEFINER SET search_path = public;

-- ---------------------------------------------------------------------------
-- 3. Data retention
--
-- What grows without bound, and what happens to it:
--   sync_log              one row per source per sync      -> deleted after N days
--   rate_limits           one snapshot per sync            -> compacted to the last
--                                                             snapshot of each hour,
--                                                             then deleted after N days
--   blocks (gaps only)    idle 5h windows                  -> deleted after N days
--   notification_history  webhook log                      -> deleted after N days
--   blocks / sessions     real history                     -> kept forever by default
--                                                             (opt-in limit)
-- daily_usage and effort_usage are already daily aggregates and are never touched:
-- every chart and cost figure keeps working for the whole history.
-- A NULL limit means "keep forever".
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS retention_settings (
    id BOOLEAN PRIMARY KEY DEFAULT true CHECK (id),   -- single row
    enabled BOOLEAN NOT NULL DEFAULT true,
    sync_log_days INTEGER DEFAULT 30 CHECK (sync_log_days IS NULL OR sync_log_days >= 1),
    rate_limits_raw_days INTEGER DEFAULT 7 CHECK (rate_limits_raw_days IS NULL OR rate_limits_raw_days >= 1),
    rate_limits_days INTEGER DEFAULT 180 CHECK (rate_limits_days IS NULL OR rate_limits_days >= 1),
    gap_blocks_days INTEGER DEFAULT 30 CHECK (gap_blocks_days IS NULL OR gap_blocks_days >= 1),
    notifications_days INTEGER DEFAULT 90 CHECK (notifications_days IS NULL OR notifications_days >= 1),
    blocks_days INTEGER DEFAULT NULL CHECK (blocks_days IS NULL OR blocks_days >= 30),
    sessions_days INTEGER DEFAULT NULL CHECK (sessions_days IS NULL OR sessions_days >= 30),
    last_run_at TIMESTAMPTZ,
    last_result JSONB,
    updated_at TIMESTAMPTZ DEFAULT now()
);
INSERT INTO retention_settings (id) VALUES (true) ON CONFLICT (id) DO NOTHING;

-- Only the service key (dashboard proxy / cron) may read or change it.
ALTER TABLE retention_settings ENABLE ROW LEVEL SECURITY;

CREATE INDEX IF NOT EXISTS idx_sync_log_synced_at ON sync_log(synced_at);
CREATE INDEX IF NOT EXISTS idx_rate_limits_ts ON rate_limits(timestamp);
CREATE INDEX IF NOT EXISTS idx_notif_sent_at ON notification_history(sent_at);

-- apply_retention(p_force): runs the policy. Without p_force it is a no-op when
-- disabled or when it already ran in the last 20 hours, so the 15-minute cron can
-- call it every time. Returns what it did, also stored in last_result.
CREATE OR REPLACE FUNCTION apply_retention(p_force BOOLEAN DEFAULT false)
RETURNS JSONB AS $$
DECLARE
    s retention_settings%ROWTYPE;
    n BIGINT;
    result JSONB := '{}'::JSONB;
BEGIN
    SELECT * INTO s FROM retention_settings WHERE id FOR UPDATE;
    IF NOT FOUND THEN
        INSERT INTO retention_settings (id) VALUES (true) RETURNING * INTO s;
    END IF;

    IF NOT p_force THEN
        IF NOT s.enabled THEN
            RETURN jsonb_build_object('skipped', 'disabled');
        END IF;
        IF s.last_run_at IS NOT NULL AND s.last_run_at > now() - INTERVAL '20 hours' THEN
            RETURN jsonb_build_object('skipped', 'ran_recently', 'last_run_at', s.last_run_at);
        END IF;
    END IF;

    IF s.sync_log_days IS NOT NULL THEN
        DELETE FROM sync_log WHERE synced_at < now() - make_interval(days => s.sync_log_days);
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('sync_log_deleted', n);
    END IF;

    IF s.rate_limits_raw_days IS NOT NULL THEN
        DELETE FROM rate_limits r
        USING (
            SELECT id, row_number() OVER (
                PARTITION BY machine_id, date_trunc('hour', "timestamp")
                ORDER BY "timestamp" DESC
            ) AS rn
            FROM rate_limits
            WHERE "timestamp" < now() - make_interval(days => s.rate_limits_raw_days)
        ) x
        WHERE r.id = x.id AND x.rn > 1;
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('rate_limits_compacted', n);
    END IF;

    IF s.rate_limits_days IS NOT NULL THEN
        DELETE FROM rate_limits WHERE "timestamp" < now() - make_interval(days => s.rate_limits_days);
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('rate_limits_deleted', n);
    END IF;

    IF s.gap_blocks_days IS NOT NULL THEN
        DELETE FROM blocks
        WHERE is_gap AND block_end < now() - make_interval(days => s.gap_blocks_days);
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('gap_blocks_deleted', n);
    END IF;

    IF s.blocks_days IS NOT NULL THEN
        DELETE FROM blocks
        WHERE NOT is_active AND block_end < now() - make_interval(days => s.blocks_days);
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('blocks_deleted', n);
    END IF;

    IF s.sessions_days IS NOT NULL THEN
        DELETE FROM sessions
        WHERE last_activity_at < now() - make_interval(days => s.sessions_days);
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('sessions_deleted', n);
    END IF;

    IF s.notifications_days IS NOT NULL THEN
        DELETE FROM notification_history WHERE sent_at < now() - make_interval(days => s.notifications_days);
        GET DIAGNOSTICS n = ROW_COUNT;
        result := result || jsonb_build_object('notifications_deleted', n);
    END IF;

    result := result || jsonb_build_object('ran_at', now());
    UPDATE retention_settings SET last_run_at = now(), last_result = result WHERE id;
    RETURN result;
END; $$ LANGUAGE plpgsql SECURITY DEFINER SET search_path = public;

-- Storage overview for the Settings page: database size + per-table size/rows.
CREATE OR REPLACE FUNCTION get_storage_stats()
RETURNS JSONB AS $$
    SELECT jsonb_build_object(
        'database_bytes', pg_database_size(current_database()),
        'tables', COALESCE((
            SELECT jsonb_agg(t ORDER BY t.total_bytes DESC)
            FROM (
                SELECT c.relname AS table_name,
                       GREATEST(c.reltuples, 0)::BIGINT AS row_estimate,
                       pg_total_relation_size(c.oid) AS total_bytes
                FROM pg_class c
                JOIN pg_namespace ns ON ns.oid = c.relnamespace
                WHERE ns.nspname = 'public' AND c.relkind = 'r'
            ) t
        ), '[]'::JSONB)
    );
$$ LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_catalog;

-- ---------------------------------------------------------------------------
-- 4. Hardening
--
-- These functions are SECURITY DEFINER (they bypass RLS) and take no user id, so
-- anyone holding the project's anon key could call them through PostgREST and
-- read every machine's data. The dashboard and the agent always call them with
-- the service key, so restricting EXECUTE to service_role changes nothing for them.
-- ---------------------------------------------------------------------------
DO $$
DECLARE f TEXT;
BEGIN
    FOREACH f IN ARRAY ARRAY[
        'get_usage_summary(date, date, uuid)',
        'get_project_costs(date, date, uuid)',
        'get_weekly_rate_estimate(uuid)',
        'get_machine_summary(date, date)',
        'get_effort_breakdown(date, date, uuid)',
        'get_model_usage(date, date, uuid)',
        'apply_retention(boolean)',
        'get_storage_stats()'
    ] LOOP
        IF to_regprocedure(f) IS NOT NULL THEN
            EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC, anon, authenticated', f);
            EXECUTE format('GRANT EXECUTE ON FUNCTION %s TO service_role', f);
        END IF;
    END LOOP;
END $$;
