-- 011: each machine uses its own key instead of the project's service key.
--
-- Until 0.6 every agent held the service key, which opens the whole database:
-- one lost laptop and everything is readable and writable. From 0.6 an agent
-- sends its data to the dashboard (POST /api/agent-db) with the id and key of
-- its machine (machines.api_key, there since 001), and only the dashboard holds
-- the service key. It accepts data for that machine only. Nothing here opens
-- the database: anon and authenticated still have no rights (010).
-- Safe to run more than once.

-- When the machine last used its own key. NULL: it still uses the service key.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS own_key_at TIMESTAMPTZ;

-- Whether the machine may read the usage of all machines (the MCP server's
-- answers inside Claude Code). Machines from before could read everything, so
-- they keep that; new ones see only themselves until it is turned on.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_schema = 'public' AND table_name = 'machines' AND column_name = 'read_all'
    ) THEN
        ALTER TABLE machines ADD COLUMN read_all BOOLEAN NOT NULL DEFAULT false;
        UPDATE machines SET read_all = true;
    END IF;
END $$;

COMMENT ON COLUMN machines.own_key_at IS 'Last time the agent used the machine''s own key; NULL = it still uses the service key';
COMMENT ON COLUMN machines.read_all IS 'The machine may read the usage of every machine, not only its own';
