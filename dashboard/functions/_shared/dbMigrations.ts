/**
 * Bringing the database up to date from the dashboard.
 *
 * The dashboard reaches Supabase through PostgREST with the service key, which
 * can read and write rows but cannot change the schema. Changing the schema
 * needs the Supabase Management API and a personal access token, which the user
 * pastes once in Settings → Data:
 *
 *   - the token is used for this one request and then dropped: never stored,
 *     logged or sent back, and only ever sent to api.supabase.com;
 *   - the SQL comes from supabase/migrations in this repository, bundled at
 *     build time (MIGRATIONS); nothing in the request can change it;
 *   - each migration runs in its own transaction under an advisory lock, and is
 *     recorded in public.schema_migrations in that same transaction, so a failed
 *     migration leaves nothing behind and two clicks can't apply one twice;
 *   - it stops at the first failure.
 *
 * Which migrations a database already has: the versions recorded in
 * schema_migrations, and, for databases updated by hand in the SQL Editor, a
 * table or column each migration created (MARKERS). The higher wins.
 */

import { MIGRATIONS, type Migration } from "./migrations.generated";

export interface DbEnv {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

export const MANAGEMENT_API = "https://api.supabase.com";

// A PostgREST read that only works once migration N has run. 002 adds only a
// constraint and policies; a database with 003 has it.
export const MARKERS: Array<[number, string]> = [
  [1, "machines?select=id&limit=0"],
  [3, "user_preferences?select=user_id&limit=0"],
  [4, "blocks?select=id&limit=0"],
  [5, "notification_history?select=id&limit=0"],
  [6, "effort_usage?select=id&limit=0"],
  [7, "retention_settings?select=id&limit=0"],
  [8, "rate_limits?select=details&limit=0"],
  [9, "agent_updates?select=id&limit=0"],
  [10, "app_settings?select=key&limit=0"],
  [11, "machines?select=own_key_at,read_all&limit=0"],
  [12, "chat_questions?select=id&limit=0"],
];

// Any constant: serializes updaters on the same database.
const LOCK_KEY = 74_260_408;
const ALREADY = "cc-telemetry: already applied";

export class MigrationError extends Error {
  constructor(message: string, readonly status = 400) {
    super(message);
  }
}

export interface PendingMigration {
  version: number;
  name: string;
  title: string;
}

export interface DbStatus {
  current: number;
  latest: number;
  pending: PendingMigration[];
  /** schema_migrations exists (the database was updated from the dashboard before) */
  tracked: boolean;
  /** null when SUPABASE_URL isn't a hosted Supabase project: update by hand then */
  project_ref: string | null;
}

/** "abcdefghijklmnopqrst" from https://abcdefghijklmnopqrst.supabase.co */
export function projectRef(supabaseUrl: string): string | null {
  try {
    const host = new URL(supabaseUrl).hostname;
    const m = /^([a-z0-9]{20})\.supabase\.(co|com)$/.exec(host);
    return m ? m[1] : null;
  } catch {
    return null;
  }
}

/** Personal (sbp_...) or OAuth (sbp_oauth_...) access token. */
export function isAccessToken(v: unknown): v is string {
  return typeof v === "string" && /^sbp_[A-Za-z0-9_]{20,200}$/.test(v);
}

async function rest(env: DbEnv, path: string): Promise<Response> {
  return fetch(`${env.SUPABASE_URL}/rest/v1/${path}`, {
    headers: { apikey: env.SUPABASE_SERVICE_KEY, Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}` },
  });
}

async function present(env: DbEnv, path: string): Promise<boolean> {
  const res = await rest(env, path);
  if (res.ok) return true;
  // 404: table not exposed / missing; 400: column missing (PostgREST 42703/42P01 or PGRST2xx).
  if (res.status === 400 || res.status === 404) return false;
  throw new MigrationError(`Could not read the database (HTTP ${res.status}).`, 502);
}

export async function detectVersion(env: DbEnv): Promise<{ version: number; tracked: boolean }> {
  const [trackedRes, markers] = await Promise.all([
    rest(env, "schema_migrations?select=version&order=version.desc&limit=1"),
    Promise.all(MARKERS.map(async ([v, path]) => ((await present(env, path)) ? v : 0))),
  ]);
  let tracked = false;
  let recorded = 0;
  if (trackedRes.ok) {
    tracked = true;
    const rows = (await trackedRes.json()) as Array<{ version: number }>;
    recorded = rows.length ? Number(rows[0].version) || 0 : 0;
  } else if (trackedRes.status !== 400 && trackedRes.status !== 404) {
    throw new MigrationError(`Could not read the database (HTTP ${trackedRes.status}).`, 502);
  }
  return { version: Math.max(recorded, ...markers), tracked };
}

export async function dbStatus(env: DbEnv, migrations: Migration[] = MIGRATIONS): Promise<DbStatus> {
  const { version, tracked } = await detectVersion(env);
  return {
    current: version,
    latest: migrations.at(-1)?.version ?? 0,
    pending: migrations.filter((m) => m.version > version).map(({ version, name, title }) => ({ version, name, title })),
    tracked,
    project_ref: projectRef(env.SUPABASE_URL),
  };
}

const lit = (s: string) => `'${s.replace(/'/g, "''")}'`;

/** One migration as a single transaction, recorded in schema_migrations. */
export function transactionSql(m: Migration, alreadyHave: Migration[]): string {
  const backfill = alreadyHave.length
    ? `INSERT INTO public.schema_migrations (version, name, applied_by) VALUES\n` +
      alreadyHave.map((x) => `  (${x.version}, ${lit(x.name)}, 'found')`).join(",\n") +
      `\nON CONFLICT (version) DO NOTHING;\n`
    : "";
  return `BEGIN;
SELECT pg_advisory_xact_lock(${LOCK_KEY});
CREATE TABLE IF NOT EXISTS public.schema_migrations (
  version    INTEGER PRIMARY KEY,
  name       TEXT NOT NULL,
  checksum   TEXT,
  applied_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  applied_by TEXT NOT NULL DEFAULT 'dashboard'
);
ALTER TABLE public.schema_migrations ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON public.schema_migrations FROM anon, authenticated;
${backfill}DO $cc_guard$ BEGIN
  IF EXISTS (SELECT 1 FROM public.schema_migrations WHERE version = ${m.version}) THEN
    RAISE EXCEPTION '${ALREADY}';
  END IF;
END $cc_guard$;

-- ${m.name}
${m.sql}
;
INSERT INTO public.schema_migrations (version, name, checksum) VALUES (${m.version}, ${lit(m.name)}, ${lit(m.checksum)});
NOTIFY pgrst, 'reload schema';
COMMIT;
`;
}

async function runQuery(ref: string, token: string, query: string, readOnly = false): Promise<Response> {
  return fetch(`${MANAGEMENT_API}/v1/projects/${ref}/database/query`, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify(readOnly ? { query, read_only: true } : { query }),
  });
}

/** The database's error message, without anything that could be the token. */
async function errorText(res: Response, token: string): Promise<string> {
  let text = "";
  try {
    text = await res.text();
    const j = JSON.parse(text) as { message?: unknown; error?: unknown; msg?: unknown };
    const msg = j.message ?? j.error ?? j.msg;
    if (typeof msg === "string") text = msg;
  } catch {
    /* not JSON: keep the text */
  }
  return text.split(token).join("[token]").replace(/sbp_[A-Za-z0-9_]+/g, "[token]").slice(0, 600) || `HTTP ${res.status}`;
}

export interface ApplyResult {
  applied: PendingMigration[];
  skipped: PendingMigration[];
  failed: (PendingMigration & { error: string }) | null;
  current: number;
  latest: number;
}

export async function applyMigrations(env: DbEnv, token: unknown, migrations: Migration[] = MIGRATIONS): Promise<ApplyResult> {
  const ref = projectRef(env.SUPABASE_URL);
  if (!ref) throw new MigrationError("This dashboard doesn't use a hosted Supabase project: run the migrations in your database by hand.");
  if (!isAccessToken(token)) throw new MigrationError("That doesn't look like a Supabase access token (it starts with sbp_).");

  // Does the token reach this project's database? (A harmless read-only query.)
  const probe = await runQuery(ref, token, "select 1", true);
  if (probe.status === 401) throw new MigrationError("Supabase didn't accept this token. Check it, or create a new one.", 403);
  if (probe.status === 403 || probe.status === 404) {
    throw new MigrationError("This token can't run queries on this project. Give it Database: read and write, for this project.", 403);
  }
  if (!probe.ok) throw new MigrationError(`Supabase answered HTTP ${probe.status}: ${await errorText(probe, token)}`, 502);

  const { version } = await detectVersion(env);
  const pick = ({ version, name, title }: Migration) => ({ version, name, title });
  const result: ApplyResult = { applied: [], skipped: [], failed: null, current: version, latest: migrations.at(-1)?.version ?? 0 };

  for (const m of migrations.filter((x) => x.version > version)) {
    const have = migrations.filter((x) => x.version <= version);
    const res = await runQuery(ref, token, transactionSql(m, have));
    if (res.ok) {
      result.applied.push(pick(m));
      result.current = m.version;
      continue;
    }
    const error = await errorText(res, token);
    if (error.includes(ALREADY)) {
      // Someone else (another tab) applied it meanwhile.
      result.skipped.push(pick(m));
      result.current = m.version;
      continue;
    }
    result.failed = { ...pick(m), error };
    break;
  }
  return result;
}
