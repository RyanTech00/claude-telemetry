// Tests POST /api/agent-check (agents asking for the alert checks) and the
// dashboard address it relies on (real code, fake Supabase/GitHub).
// Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-agentcheck-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const load = async (name, path) => {
  await build({ format: "esm", platform: "neutral", bundle: true, logLevel: "error", entryPoints: [`${repo}/dashboard/${path}`], outfile: `${outDir}/${name}.mjs` });
  return import(pathToFileURL(`${outDir}/${name}.mjs`).href);
};
const settings = await load("appSettings", "functions/_shared/appSettings.ts");
const check = await load("agentCheck", "functions/api/agent-check.ts");
const versions = await load("versions", "functions/api/versions.ts");

const results = [];
const ok = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };

const MACHINE = "aaaaaaaa-0000-4000-8000-000000000001";
const KEY = "machine-key-123";
let w;
const reset = () => {
  w = {
    machines: [{ id: MACHINE, api_key: KEY }],
    settings: { alerts_check: { value: {}, updated_at: "1970-01-01T00:00:00.000Z" } },
    no010: false,
    urls: [], // every URL fetched
    retentionRuns: 0,
    prefsReads: 0,
  };
};
reset();

globalThis.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === "string" ? input : input.url);
  w.urls.push(url.href);
  const method = init.method ?? "GET";
  const body = init.body ? JSON.parse(init.body) : undefined;
  const json = (d, status = 200) => new Response(JSON.stringify(d), { status });
  if (url.hostname === "api.github.com" || url.hostname === "github.com") return json({ message: "Not Found" }, 404);
  const path = url.pathname.replace("/rest/v1/", "");
  const p = url.searchParams;
  if (path === "machines") {
    const id = (p.get("id") || "").replace("eq.", "");
    if (p.get("select") === "api_key") return json(w.machines.filter((m) => m.id === id).map((m) => ({ api_key: m.api_key })));
    return json([]);
  }
  if (path === "app_settings") {
    if (w.no010) return json({ code: "PGRST205", message: "Could not find the table 'public.app_settings'" }, 404);
    if (method === "PATCH") {
      const key = p.get("key").replace("eq.", "");
      const lt = p.get("updated_at")?.replace("lt.", "");
      const row = w.settings[key];
      if (!row || (lt && !(row.updated_at < lt))) return json([]);
      row.updated_at = body.updated_at;
      return json([{ key, ...row }]);
    }
    if (method === "POST") { w.settings[body.key] = { value: body.value, updated_at: body.updated_at }; return json(null, 201); }
    return json(Object.entries(w.settings).map(([key, r]) => ({ key, ...r })));
  }
  if (path === "user_preferences") { w.prefsReads++; return json([]); }
  if (path === "rpc/apply_retention") { w.retentionRuns++; return json({ skipped: true }); }
  if (path === "agent_updates") return json([]);
  return json({ code: "PGRST205", message: "not in this fake" }, 404);
};

const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc" };
const ORIGIN = "https://my-dashboard.pages.dev";
const post = async (headers, { origin = ORIGIN, waitUntil } = {}) => {
  const r = await check.onRequestPost({ request: new Request(`${origin}/api/agent-check`, { method: "POST", headers }), env, waitUntil });
  return { status: r.status, data: await r.json() };
};
const good = { "X-Machine-Id": MACHINE, "X-Api-Key": KEY };

// ---------------------------------------------------------------- which addresses
const a = settings.agentOrigin;
ok("address: the main pages.dev site and custom domains", a("https://my-dashboard.pages.dev") === "https://my-dashboard.pages.dev" && a("https://usage.example.com") === "https://usage.example.com");
ok("address: no previews, branch aliases, http, localhost or junk",
  [a("https://31c512c3.my-dashboard.pages.dev"), a("https://feature-x.my-dashboard.pages.dev"), a("http://usage.example.com"),
    a("https://localhost:8788"), a("https://app.localhost"), a("not a url"), a("https://u:p@usage.example.com")].every((v) => v === null));

// ---------------------------------------------------------------- auth
let r = await post({});
ok("no machine headers → 401", r.status === 401);
r = await post({ "X-Machine-Id": "not-a-uuid", "X-Api-Key": KEY });
ok("bad machine id → 401", r.status === 401);
r = await post({ "X-Machine-Id": MACHINE, "X-Api-Key": "wrong" });
ok("wrong key → 401, and nothing runs", r.status === 401 && w.retentionRuns === 0 && w.prefsReads === 0);
r = await post({ "X-Machine-Id": "aaaaaaaa-0000-4000-8000-000000000099", "X-Api-Key": KEY });
ok("unknown machine → 401", r.status === 401);
ok("the key is never sent to Supabase in a URL", !w.urls.some((u) => u.includes(KEY) || u.includes("wrong")));

// ---------------------------------------------------------------- runs
reset();
r = await post(good);
ok("right machine and key → the checks run (alerts, then retention)", r.status === 200 && r.data.ran === true && w.prefsReads === 1 && w.retentionRuns === 1);
ok("... and the address the agent reached is remembered", w.settings.dashboard_url?.value?.url === ORIGIN);
r = await post(good);
ok("a second agent a moment later → not again (at most once every 10 minutes)", r.status === 200 && r.data.ran === false && w.retentionRuns === 1);
w.settings.alerts_check.updated_at = new Date(Date.now() - 11 * 60 * 1000).toISOString();
r = await post(good);
ok("11 minutes later → they run again", r.data.ran === true && w.retentionRuns === 2);

reset();
let pending;
r = await post(good, { waitUntil: (p) => { pending = p; } });
ok("the answer comes first, the checks go on in the background", r.status === 200 && r.data.ran === true && pending instanceof Promise);
await pending;
ok("... and they do run", w.retentionRuns === 1);

reset(); w.no010 = true;
r = await post(good);
ok("database without migration 010 → the checks still run", r.status === 200 && r.data.ran === true && w.retentionRuns === 1);

// ---------------------------------------------------------------- the dashboard records its address
reset();
const open = (origin) => versions.onRequestGet({ request: new Request(`${origin}/api/versions`), env });
await open(ORIGIN);
ok("opening the dashboard records its address", w.settings.dashboard_url?.value?.url === ORIGIN);
await open("https://31c512c3.my-dashboard.pages.dev");
await open("http://localhost:5173");
ok("... but not from a preview deployment or local dev", w.settings.dashboard_url.value.url === ORIGIN);
reset(); w.no010 = true;
ok("... and opening it works without migration 010", (await open(ORIGIN)).status === 200);

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
