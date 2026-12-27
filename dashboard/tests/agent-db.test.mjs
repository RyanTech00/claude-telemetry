// Tests POST /api/agent-db: what an agent may do with its machine's own key,
// and that nothing else gets through (real code, fake Supabase/Telegram).
// Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-agentdb-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const load = async (name, path) => {
  await build({ format: "esm", platform: "neutral", bundle: true, logLevel: "error", entryPoints: [`${repo}/dashboard/${path}`], outfile: `${outDir}/${name}.mjs` });
  return import(pathToFileURL(`${outDir}/${name}.mjs`).href);
};
const { planOperation, MAX_ROWS } = await load("agentDb", "functions/_shared/agentDb.ts");
const route = await load("route", "functions/api/agent-db.ts");
const access = await load("access", "functions/api/machine-access.ts");
const me = await load("me", "functions/api/auth/me.ts");
const allowed = await load("allowed", "functions/_shared/allowedEmails.ts");
const generate = await load("generate", "functions/api/generate-agent-config.ts");

const results = [];
const check = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };

const ME = "aaaaaaaa-0000-4000-8000-000000000001";
const OTHER = "bbbbbbbb-0000-4000-8000-000000000002";
const mine = { id: ME, readAll: false };
const all = { id: ME, readAll: true };
const refused = (op, m = mine) => { try { planOperation(op, m); return null; } catch (e) { return e.status ?? "threw"; } };
const params = (p) => new URL("http://x/" + p.path).searchParams;

// ------------------------------------------------------------------ writes
let p = planOperation({ op: "upsert", table: "daily_usage", rows: [{ machine_id: ME, date: "2026-12-24", project: "p", model: "m", cost_usd: 1 }] }, mine);
check("upsert: the conflict columns are the table's, not the caller's",
  p.path === "daily_usage?on_conflict=machine_id%2Cdate%2Cproject%2Cmodel" && p.method === "POST" && p.prefer.includes("merge-duplicates"));
check("upsert: rows of another machine are refused, even one among many",
  refused({ op: "upsert", table: "sessions", rows: [{ machine_id: ME, session_id: "a" }, { machine_id: OTHER, session_id: "b" }] }) === 403);
check("... and rows that name no machine", refused({ op: "upsert", table: "sessions", rows: [{ session_id: "a" }] }) === 403);
check("upsert: unknown columns are refused", refused({ op: "upsert", table: "blocks", rows: [{ machine_id: ME, id: 5 }] }) === 400);
for (const t of ["machines", "app_settings", "user_preferences", "agent_updates", "schema_migrations", "notification_history", "daily_usage?x=", "__proto__", "constructor"]) {
  check(`upsert: not into ${t}`, refused({ op: "upsert", table: t, rows: [{ machine_id: ME }] }, all) === 403);
}
check("upsert: a limit on rows", refused({ op: "upsert", table: "sessions", rows: Array(MAX_ROWS + 1).fill({ machine_id: ME }) }) === 400 &&
  refused({ op: "upsert", table: "sessions", rows: [] }) === 400 && refused({ op: "upsert", table: "sessions", rows: ["x"] }) === 400);
check("log: only its own", planOperation({ op: "log", rows: { machine_id: ME, source: "daily_usage" } }, mine).path === "sync_log" && refused({ op: "log", rows: { machine_id: OTHER, source: "x" } }) === 403);

p = planOperation({ op: "update", table: "machines", patch: { last_sync_at: "2026-12-24T00:00:00Z", name: "  PC\u0007 <b>  " } }, mine);
check("machines: always this one, and the answer never holds the key", params(p).get("id") === `eq.${ME}` && params(p).get("select") === "id" && p.body.name === "PC b");
for (const k of ["api_key", "is_active", "read_all", "own_key_at", "id"]) {
  check(`machines: can't change ${k}`, refused({ op: "update", table: "machines", patch: { [k]: true } }, all) === 400);
}
check("machines: can't pick another one", refused({ op: "update", table: "machines", patch: { os: "x" }, where: { id: OTHER } }, all) === 400);

p = planOperation({ op: "update", table: "blocks", patch: { is_active: false }, where: { not_starting_at: ["2026-12-24T10:00:00.000Z"] } }, mine);
check("blocks: closes this machine's other running blocks", params(p).get("machine_id") === `eq.${ME}` && params(p).get("block_start") === 'not.in.("2026-12-24T10:00:00.000Z")');
check("blocks: a filter can't be smuggled in a time", refused({ op: "update", table: "blocks", patch: { is_active: false }, where: { not_starting_at: ['x")&machine_id=neq.('] } }) === 400);
check("blocks: nothing else", refused({ op: "update", table: "blocks", patch: { cost_usd: 0 } }) === 400);
p = planOperation({ op: "update", table: "rate_limits", patch: { details: {} }, where: { timestamp: "2026-12-24T10:00:00+00:00" } }, mine);
check("rate_limits: one of its readings", params(p).get("timestamp") === "eq.2026-12-24T10:00:00+00:00" && params(p).get("machine_id") === `eq.${ME}`);
check("rate_limits: needs which one", refused({ op: "update", table: "rate_limits", patch: { details: {} } }) === 400);
p = planOperation({ op: "update", table: "agent_updates", patch: { status: "done", message: "ok" }, where: { id: 7 } }, mine);
check("agent_updates: its own requests, not yet ended", params(p).get("machine_id") === `eq.${ME}` && params(p).get("id") === "eq.7" && params(p).get("status") === "in.(pending,running)");
check("agent_updates: can't ask for an update or change the version", refused({ op: "update", table: "agent_updates", patch: { status: "pending" }, where: { id: 7 } }) === 400 &&
  refused({ op: "update", table: "agent_updates", patch: { status: "done", target_version: "9.9.9" }, where: { id: 7 } }) === 400 && refused({ op: "update", table: "agent_updates", patch: { status: "done" }, where: { id: "7,8" } }) === 400);
check("no other table can be updated", refused({ op: "update", table: "user_preferences", patch: { a: 1 } }, all) === 403 && refused({ op: "delete", table: "machines" }, all) === 400);

// ------------------------------------------------------------------ reads
check("read: limits of another machine only when allowed", refused({ op: "read", name: "latest_limits", machine_id: OTHER }) === 403 &&
  params(planOperation({ op: "read", name: "latest_limits", machine_id: OTHER }, all)).get("machine_id") === `eq.${OTHER}`);
check("read: machines and blocks are its own unless allowed all",
  params(planOperation({ op: "read", name: "machines" }, mine)).get("id") === `eq.${ME}` && !params(planOperation({ op: "read", name: "machines" }, all)).has("id") &&
  params(planOperation({ op: "read", name: "active_blocks" }, mine)).get("machine_id") === `eq.${ME}`);
check("read: machine lists hold only ids", params(planOperation({ op: "read", name: "machines" }, all)).get("select") === "id");
check("read: the plan's price only when allowed all", planOperation({ op: "read", name: "plan" }, mine).rows.length === 0 && planOperation({ op: "read", name: "plan" }, all).path.startsWith("user_preferences?select=plan_cost"));
check("read: pending updates don't show who asked or from which chat", !/requested_by|telegram/.test(planOperation({ op: "read", name: "pending_update" }, all).path));
check("read: no tables by name", refused({ op: "read", name: "user_preferences" }, all) === 400 && refused({ op: "read", name: "constructor" }, all) === 400);
p = planOperation({ op: "rpc", name: "get_usage_summary", args: { p_start_date: "2026-12-01", p_end_date: "2026-12-24" } }, mine);
check("rpc: without a machine it means this one", p.body.p_machine_id === ME && planOperation({ op: "rpc", name: "get_usage_summary", args: {} }, all).body.p_machine_id === undefined);
check("rpc: another machine is refused", refused({ op: "rpc", name: "get_project_costs", args: { p_machine_id: OTHER } }) === 403);
check("rpc: the machine summary is cut to its own rows", planOperation({ op: "rpc", name: "get_machine_summary", args: {} }, mine).ownRowsBy === "machine_id");
check("rpc: only the four summaries", refused({ op: "rpc", name: "apply_retention", args: {} }, all) === 403 && refused({ op: "rpc", name: "../machines", args: {} }, all) === 403 && refused({ op: "rpc", name: "toString" }, all) === 403);

// ------------------------------------------------------------------ the route
let w;
const reset = () => {
  w = {
    machines: [
      { id: ME, name: "Desk <1>", api_key: "key-me", is_active: true, own_key_at: null, read_all: false },
      { id: OTHER, name: "Laptop", api_key: "key-other", is_active: true, own_key_at: null, read_all: false },
    ],
    calls: [], tg: [], no011: false,
    update: { id: 7, machine_id: ME, requested_by: "u1", telegram_chat_id: 42, telegram_message_id: 9 },
  };
};
globalThis.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === "string" ? input : input.url);
  const method = init.method ?? "GET";
  const body = init.body ? JSON.parse(init.body) : undefined;
  const j = (d, status = 200) => new Response(JSON.stringify(d), { status });
  if (url.hostname === "api.telegram.org") { w.tg.push({ url: url.pathname, body }); return j({ ok: true }); }
  if (url.pathname === "/auth/v1/user") {
    const email = { "Bearer me": "Me@example.com", "Bearer guest": "guest@example.com" }[new Headers(init.headers).get("Authorization")];
    return email ? j({ id: "u-" + email, email }) : j({}, 401);
  }
  if (url.pathname === "/rest/v1/app_settings") return j([{ key: "allowed_email:guest@example.com", value: {} }]); // added in Settings
  const table = url.pathname.replace("/rest/v1/", "");
  const q = url.searchParams;
  w.calls.push({ method, table, href: url.href, body });
  if (table === "machines") {
    if (w.no011 && /own_key_at|read_all/.test(url.search + (init.body ?? ""))) return j({ code: "42703" }, 400);
    const is = { "is.null": (v) => v == null, "is.false": (v) => v === false };
    const rows = w.machines.filter((m) => q.get("id") === `eq.${m.id}` && ["last_sync_at", "own_key_at", "read_all"].every((c) => !q.has(c) || is[q.get(c)](m[c])));
    if (method === "POST") { w.machines.push(body); return new Response(null, { status: 201 }); }
    if (method === "PATCH") rows.forEach((m) => Object.assign(m, body));
    return j(rows.map((m) => Object.fromEntries((q.get("select") ?? "id").split(",").map((c) => [c, m[c]]))));
  }
  if (table === "agent_updates") return j(method === "PATCH" ? [{ id: 7 }] : [w.update]);
  if (table === "user_preferences") return j([{ telegram: { bot_token: "123:abc", chat_id: 42 } }]);
  if (table === "rpc/get_machine_summary") return j([{ machine_id: ME, total_cost: 1 }, { machine_id: OTHER, total_cost: 2 }]);
  if (method === "POST") return body?.[0]?.project === "boom" ? j({ code: "22P02", message: "bad value" }, 400) : new Response(null, { status: 201 });
  return j([]);
};
const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc-secret", ALLOWED_EMAILS: "me@example.com" };
const call = async (op, headers = { "X-Machine-Id": ME, "X-Api-Key": "key-me" }) => {
  const r = await route.onRequestPost({ request: new Request("https://dash.example.com/api/agent-db", { method: "POST", headers, body: typeof op === "string" ? op : JSON.stringify(op) }), env });
  const t = await r.text();
  return { status: r.status, text: t, data: JSON.parse(t) };
};
reset();
let r = await call({ op: "hello" });
check("hello: the right key says whose it is", r.status === 200 && r.data.machine.id === ME && r.data.read_all === false);
for (const [what, h] of Object.entries({
  "no headers": {}, "a wrong key": { "X-Machine-Id": ME, "X-Api-Key": "nope" }, "another machine's key": { "X-Machine-Id": ME, "X-Api-Key": "key-other" },
  "a bad id": { "X-Machine-Id": "1&id=neq.0", "X-Api-Key": "key-me" }, "an empty key": { "X-Machine-Id": ME, "X-Api-Key": "" },
})) check(`${what}: 401`, (await call({ op: "hello" }, h)).status === 401);
check("keys never go to Supabase in a URL", !w.calls.some((c) => /key-|nope/.test(c.href)));
w.machines[0].is_active = false;
check("a machine turned off: 401", (await call({ op: "hello" })).status === 401);
reset(); w.no011 = true;
check("before migration 011: 409, so the agent keeps working as before", (await call({ op: "hello" })).status === 409);

reset();
r = await call({ op: "upsert", table: "daily_usage", rows: [{ machine_id: ME, date: "2026-12-24", project: "p", model: "m" }] });
check("an upsert goes through, and the machine is marked as using its own key", r.status === 200 && w.calls.some((c) => c.table === "daily_usage" && c.method === "POST") && w.machines[0].own_key_at);
const patches = () => w.calls.filter((c) => c.table === "machines" && c.method === "PATCH").length;
const before = patches();
await call({ op: "log", rows: { machine_id: ME, source: "x" } });
check("... not on every call", patches() === before);
r = await call({ op: "upsert", table: "daily_usage", rows: [{ machine_id: ME, project: "boom" }] });
check("a database error comes back without the service key", r.status === 400 && r.data.error.includes("bad value") && !r.text.includes("svc-secret"));
r = await call({ op: "rpc", name: "get_machine_summary", args: {} });
check("the machine summary shows only its own row", r.data.rows.length === 1 && r.data.rows[0].machine_id === ME);
w.machines[0].read_all = true;
check("... all of them when allowed", (await call({ op: "rpc", name: "get_machine_summary", args: {} })).data.rows.length === 2);
check("not JSON: 400; far too big: 413", (await call("nope")).status === 400 && (await call("x".repeat(4_000_001))).status === 413);
await call({ op: "update", table: "agent_updates", patch: { status: "running" }, where: { id: 7, status: "pending" } });
check("an update that starts sends nothing on Telegram", w.tg.length === 0);
await call({ op: "update", table: "agent_updates", patch: { status: "done", message: "updated <ok>" }, where: { id: 7 } });
check("one that ends is answered under the message that asked", w.tg.length === 1 && w.tg[0].body.text === "<b>Desk &lt;1&gt;</b>: updated &lt;ok&gt;" && w.tg[0].body.reply_parameters.message_id === 9);
w.update.telegram_chat_id = 43;
await call({ op: "update", table: "agent_updates", patch: { status: "failed", message: "x" }, where: { id: 7 } });
check("... never in another chat", w.tg.length === 1);

// ------------------------------------------------------------------ giving and taking access
const admin = async (mod, path, body, who = "me") => {
  const res = await mod.onRequestPost({ request: new Request(`https://dash.example.com/api/${path}`, { method: "POST", headers: { Authorization: `Bearer ${who}` }, body: JSON.stringify(body) }), env });
  const t = await res.text();
  return { status: res.status, text: t, data: JSON.parse(t) };
};
reset();
r = await admin(access, "machine-access", { action: "new_key", id: ME });
check("a new key: the old one stops working, the new one works", r.status === 200 && /^ct_[0-9a-f]{64}$/.test(r.data.api_key) && r.data.dashboard_url === "https://dash.example.com" &&
  (await call({ op: "hello" })).status === 401 && (await call({ op: "hello" }, { "X-Machine-Id": ME, "X-Api-Key": r.data.api_key })).status === 200);
check("... and other machines keep theirs", w.machines[1].api_key === "key-other");
r = await admin(access, "machine-access", { action: "read_all", id: ME, value: true });
check("reading everything can be allowed", r.status === 200 && w.machines[0].read_all === true && !r.text.includes("ct_"));
// Someone added in Settings may sign in, but doesn't decide what machines can read.
check("(the guest of these tests can sign in)", await allowed.isAllowed(env, "guest@example.com"));
w.machines[0].read_all = false; w.machines[1].read_all = true;
const keys = JSON.stringify(w.machines);
for (const [what, body] of Object.entries({
  "let a machine read all": { action: "read_all", id: ME, value: true }, "stop one from reading all": { action: "read_all", id: OTHER, value: false },
  "get the key of one that reads all": { action: "new_key", id: OTHER }, "replace any key": { action: "new_key", id: ME },
})) {
  r = await admin(access, "machine-access", body, "guest");
  check(`someone added in Settings can't ${what}`, r.status === 403 && r.data.error.includes("Only the owner") && !r.text.includes("ct_"));
}
check("... and nothing changed", JSON.stringify(w.machines) === keys);
// Connecting a machine that never sent anything gives no more than adding one.
w.machines[0].own_key_at = null; w.machines[0].last_sync_at = null;
r = await admin(access, "machine-access", { action: "connect", id: ME }, "guest");
check("... but can connect one that never connected", r.status === 200 && /^ct_[0-9a-f]{64}$/.test(r.data.api_key) && w.machines[0].api_key === r.data.api_key);
for (const [what, state] of Object.entries({ "has synced": { last_sync_at: "2026-12-27T00:00:00Z" }, "uses its own key": { own_key_at: "2026-12-27T00:00:00Z" }, "reads all": { read_all: true } })) {
  Object.assign(w.machines[0], { api_key: "keep", last_sync_at: null, own_key_at: null, read_all: false }, state);
  r = await admin(access, "machine-access", { action: "connect", id: ME }, "guest");
  check(`... not one that ${what}`, r.status === 409 && w.machines[0].api_key === "keep");
}
check("... and not signed in: refused", (await admin(access, "machine-access", { action: "connect", id: ME }, "x")).status === 401);
Object.assign(w.machines[0], { api_key: "key-me", last_sync_at: null, own_key_at: null, read_all: false });
const whoami = async (who) => (await me.onRequestGet({ request: new Request("https://dash.example.com/api/auth/me", { headers: { Authorization: `Bearer ${who}` } }), env })).json();
check("the page knows who is the owner", (await whoami("me")).is_owner === true && (await whoami("guest")).is_owner === false);
check("not signed in, a bad id or action: refused", (await admin(access, "machine-access", { action: "new_key", id: ME }, "x")).status === 401 &&
  (await admin(access, "machine-access", { action: "new_key", id: "1" })).status === 400 && (await admin(access, "machine-access", { action: "zap", id: ME })).status === 400);
r = await admin(generate, "generate-agent-config", { name: "New PC", os: "linux" });
check("a new machine gets its own key and the dashboard's address, never the service key",
  r.status === 200 && /^ct_/.test(r.data.api_key) && r.data.dashboard_url === "https://dash.example.com" && !r.text.includes("svc-secret") && !r.text.includes("sb.test") && w.machines.at(-1).read_all === false);
w.no011 = true;
check("... which needs migration 011", (await admin(generate, "generate-agent-config", { name: "New PC", os: "linux" })).status === 409);
const mw = readFileSync(`${repo}/dashboard/functions/_middleware.ts`, "utf8");
check("only agent-db skips the sign-in; giving access doesn't", mw.includes('"/api/agent-db"') && !mw.includes("machine-access") && !mw.includes("generate-agent-config"));

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
