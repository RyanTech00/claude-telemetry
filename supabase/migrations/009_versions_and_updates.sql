-- 009: versions, and agent updates requested from Telegram or the dashboard.
--
-- Each agent reports its version, so the dashboard can say what is out of date.
-- When a new release is out, the Telegram message's "Update now" button (or the
-- dashboard) adds one agent_updates row per machine; that machine's agent sees
-- it within a minute, installs exactly that version of cc-telemetry from PyPI,
-- and writes back the result. The row never carries a command: only a version
-- number, checked here and again by the agent. Safe to run more than once.

ALTER TABLE machines ADD COLUMN IF NOT EXISTS agent_version TEXT;

CREATE TABLE IF NOT EXISTS agent_updates (
    id               BIGSERIAL PRIMARY KEY,
    machine_id       UUID NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    target_version   TEXT NOT NULL CHECK (target_version ~ '^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}$'),
    status           TEXT NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'running', 'done', 'failed')),
    requested_via    TEXT NOT NULL DEFAULT 'dashboard' CHECK (requested_via IN ('dashboard', 'telegram')),
    requested_by     UUID REFERENCES auth.users(id) ON DELETE SET NULL,
    -- Where to reply on Telegram when it's done (the message with the button).
    telegram_chat_id    BIGINT,
    telegram_message_id BIGINT,
    requested_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at       TIMESTAMPTZ,
    finished_at      TIMESTAMPTZ,
    message          TEXT
);

CREATE INDEX IF NOT EXISTS idx_agent_updates_machine_status ON agent_updates(machine_id, status);
-- At most one open request per machine and version.
CREATE UNIQUE INDEX IF NOT EXISTS idx_agent_updates_one_open
    ON agent_updates(machine_id, target_version) WHERE status IN ('pending', 'running');

-- Only the service key (dashboard functions and agents) touches it.
ALTER TABLE agent_updates ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON agent_updates FROM anon, authenticated;
