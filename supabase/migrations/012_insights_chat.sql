-- 012: questions about your usage, answered by Claude Code on your computer.
--
-- The Insights page has a chat. The dashboard writes the question here with the
-- figures needed to answer it; the machine the owner chose (answers_chat) picks
-- it up, asks the Claude Code installed there (with no tools: it only sees this
-- text) and sends the answer back. Rows are deleted after a day.
-- Safe to run more than once.

-- The machine that answers, off until an owner turns it on, and when it last
-- looked for questions.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS answers_chat BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS chat_seen_at TIMESTAMPTZ;

CREATE TABLE IF NOT EXISTS chat_questions (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id     UUID NOT NULL,
    machine_id  UUID NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    question    TEXT NOT NULL CHECK (length(question) <= 500),
    prompt      TEXT NOT NULL,
    datasets    JSONB NOT NULL DEFAULT '[]'::jsonb,
    status      TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'done', 'failed')),
    answer      TEXT,
    evidence    JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_chat_questions_waiting ON chat_questions(machine_id, created_at) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_chat_questions_user ON chat_questions(user_id, created_at);

-- Only the dashboard's functions (service key) touch it.
ALTER TABLE chat_questions ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON chat_questions FROM anon, authenticated;
