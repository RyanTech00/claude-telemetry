// Tests the access rules: the /api middleware (allowlist, fail closed), the
// routes that check their own credentials, query parameters and webhook URLs
// (real code, fake Supabase). Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-security-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const load = async (name, path) => {
  await build({ format: "esm", platform: "neutral", bundle: true, logLevel: "error", entryPoints: [`${repo}/dashboard/${path}`], outfile: `${outDir}/${name}.mjs` });
  return import(pathToFileURL(`${outDir}/${name}.mjs`).href);
};
const mw = await load("middleware", "functions/_middleware.ts");
const cron = await load("cron", "functions/api/cron-check-notifications.ts");
const emails = await load("emails", "functions/api/allowed-emails.ts");
const login = await load("login", "functions/api/auth/login.ts");
const tgAuth = await load("tgAuth", "functions/api/auth/telegram.ts");
const agentCfg = await load("agentCfg", "functions/api/generate-agent-config.ts");
const daily = await load("daily", "functions/api/daily-usage.ts");
const del = await load("del", "functions/api/delete-machine.ts");
const callback = await load("callback", "functions/api/auth/callback.ts");
const fmt = await load("fmt", "functions/_shared/alertFormat.ts");

const results = [];
const ok = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };

const ORIGIN = "https://dash.example.com";
const USERS = { "tok-owner": "owner@example.com", "tok-stranger": "stranger@example.com" };
let calls;
const json = (data, status = 200) => new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json" } });
globalThis.fetch = async (input, init = {}) => {
  const url = String(input instanceof Request ? input.url : input);
  calls.push({ url, method: init.method || "GET" });
  if (url.endsWith("/auth/v1/user")) {
    const tok = (new Headers(init.headers).get("Authorization") || "").slice(7);
    return USERS[tok] ? json({ id: "u-" + tok, email: USERS[tok] }) : json({ msg: "bad jwt" }, 401);
  }
  if (url.includes("/auth/v1/magiclink")) return json({});
  if (url.includes("/rest/v1/machines") && init.method === "POST") return new Response(null, { status: 201 });
  if (url.includes("/rest/v1/")) return json([]);
  return json({});
};

const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc-key", ALLOWED_EMAILS: "Owner@Example.com" };
const NEXT = new Response("next", { status: 299 });
const through = async (path, { token, e = env, method = "GET" } = {}) => {
  calls = [];
  const headers = token ? { Authorization: `Bearer ${token}` } : {};
  const r = await mw.onRequest({ request: new Request(ORIGIN + path, { method, headers }), env: e, next: () => NEXT });
  return r.status;
};

// --- middleware
ok("static pages pass", (await through("/")) === 299 && (await through("/assets/x.js")) === 299);
ok("/api without a token → 401", (await through("/api/machines")) === 401);
ok("/api with an invalid token → 401", (await through("/api/machines", { token: "nope" })) === 401);
ok("/api with a valid token not on ALLOWED_EMAILS → 403", (await through("/api/machines", { token: "tok-stranger" })) === 403);
ok("/api with an allowed token → passes (email case ignored)", (await through("/api/machines", { token: "tok-owner" })) === 299);
ok("no ALLOWED_EMAILS → nobody, not everybody (503)", (await through("/api/machines", { token: "tok-owner", e: { ...env, ALLOWED_EMAILS: "" } })) === 503);
ok("/api/auth/me needs an allowed account too", (await through("/api/auth/me", { token: "tok-stranger" })) === 403 && (await through("/api/auth/me", { token: "tok-owner" })) === 299);
ok("generate-agent-config needs an allowed account", (await through("/api/generate-agent-config", { token: "tok-stranger", method: "POST" })) === 403);
ok("public routes check their own credentials", (await through("/api/agent-check", { method: "POST" })) === 299 && (await through("/api/telegram-webhook", { method: "POST" })) === 299);
ok("odd spellings of a public route are not public", (await through("/API/agent-check")) === 401 && (await through("/api//agent-check")) === 401 && (await through("/api/agent%2Dcheck")) === 401);
ok("a path that can't be decoded → 400", (await through("/api/%E0%A4%A")) === 400);

// --- cron route: off without CRON_SECRET, constant-time compare
const cronCall = async (e, secret) => {
  calls = [];
  const headers = secret ? { "X-Cron-Secret": secret } : {};
  return cron.onRequestPost({ request: new Request(ORIGIN + "/api/cron-check-notifications", { method: "POST", headers }), env: e });
};
ok("cron without CRON_SECRET → 401 and nothing runs", (await cronCall(env)).status === 401 && calls.length === 0);
ok("cron with a wrong secret → 401", (await cronCall({ ...env, CRON_SECRET: "0123456789abcdef0123" }, "0123456789abcdef0124")).status === 401 && calls.length === 0);
const goodCron = await cronCall({ ...env, CRON_SECRET: "0123456789abcdef0123" }, "0123456789abcdef0123");
const cronBody = await goodCron.json();
ok("cron with the secret runs, and says only what it sent", goodCron.status === 200 && Object.keys(cronBody).sort().join() === "notifications_sent,ok");

// --- sign-in routes fail closed
const loginCall = async (e, email) => {
  calls = [];
  return login.onRequestPost({ request: new Request(ORIGIN + "/api/auth/login", { method: "POST", body: JSON.stringify({ email }) }), env: e });
};
ok("magic link without ALLOWED_EMAILS → 503, no Supabase account made", (await loginCall({ ...env, ALLOWED_EMAILS: "" }, "anyone@example.com")).status === 503 && !calls.some((c) => c.url.includes("magiclink")));
ok("magic link to a stranger → 403, no Supabase account made", (await loginCall(env, "stranger@example.com")).status === 403 && !calls.some((c) => c.url.includes("magiclink")));
ok("magic link to the owner → sent", (await loginCall(env, "owner@example.com")).status === 200 && calls.some((c) => c.url.includes("magiclink")));
calls = [];
const tg = await tgAuth.onRequestPost({ request: new Request(ORIGIN + "/api/auth/telegram", { method: "POST", body: JSON.stringify({ action: "send", email: "anyone@example.com" }) }), env: { ...env, ALLOWED_EMAILS: "" } });
ok("Telegram code without ALLOWED_EMAILS → refused", tg.status === 403);

// --- generate-agent-config
const cfgCall = async (token, body) => {
  calls = [];
  return agentCfg.onRequestPost({ request: new Request(ORIGIN + "/api/generate-agent-config", { method: "POST", headers: { Authorization: `Bearer ${token}` }, body: JSON.stringify(body) }), env });
};
ok("agent config for a stranger → 403, no key", (await cfgCall("tok-stranger", { name: "Laptop", os: "linux" })).status === 403);
ok("agent config with a bad name → 400", (await cfgCall("tok-owner", { name: "x".repeat(65) })).status === 400 && (await cfgCall("tok-owner", { name: "a\nb" })).status === 400);
const cfg = await cfgCall("tok-owner", { name: "Laptop", os: "plan9" });
ok("agent config for the owner → never cached", cfg.status === 200 && cfg.headers.get("Cache-Control") === "no-store");

// --- query parameters
const dailyCall = async (q) => {
  calls = [];
  return daily.onRequestGet({ request: new Request(ORIGIN + "/api/daily-usage?" + q), env });
};
ok("a machine id that isn't a UUID → 400, no query", (await dailyCall("machine_id=x%26user_id%3Dneq.0")).status === 400 && calls.length === 0);
ok("a date that isn't YYYY-MM-DD → 400", (await dailyCall("start_date=2026-01-01%26or%3D(a)")).status === 400);
await dailyCall("project=" + encodeURIComponent("my&project=eq.x"));
ok("a project name is encoded, so it can't add a filter", calls.length === 1 && calls[0].url.includes("project=eq.my%26project%3Deq.x"));
calls = [];
ok("delete-machine needs a UUID", (await del.onRequestDelete({ request: new Request(ORIGIN + "/api/delete-machine?id=x%26name=like.*", { method: "DELETE" }), env })).status === 400 && calls.length === 0);

// --- auth callback: never forwards tokens from the query string
const cb = await callback.onRequestGet({ request: new Request(ORIGIN + "/api/auth/callback?access_token=abc&code=def") });
ok("auth callback redirects home without the query", cb.status === 302 && cb.headers.get("Location") === ORIGIN + "/");

// --- emails added in Settings
{
  const plainFetch = globalThis.fetch;
  const rows = new Map(), accounts = new Set(["owner@example.com"]);
  let prefs = { telegram: { bot_token: "t" }, notifications: { webhook_enabled: true, time_zone: "UTC" } }, dbDown = false;
  USERS["tok-friend"] = "friend@example.com";
  globalThis.fetch = async (input, init = {}) => {
    const url = new URL(String(input)), method = init.method || "GET";
    if (url.pathname === "/rest/v1/app_settings") {
      calls.push({ url: String(input), method });
      if (dbDown) return json({}, 500);
      if (method === "POST") { const b = JSON.parse(init.body); rows.set(b.key, b); return new Response(null, { status: 201 }); }
      const k = url.searchParams.get("key");
      const hit = [...rows.values()].filter((r) => (k.startsWith("eq.") ? r.key === k.slice(3) : r.key.startsWith(k.slice(5, -1))));
      if (method === "DELETE") hit.forEach((r) => rows.delete(r.key));
      return json(hit);
    }
    if (url.pathname === "/auth/v1/admin/users") {
      if (method === "POST") { const e = JSON.parse(init.body).email; if (accounts.has(e)) return json({}, 422); accounts.add(e); return json({ id: e }); }
      return json({ users: [...accounts].map((e) => ({ id: "id-" + e, email: e })) });
    }
    if (url.pathname === "/rest/v1/user_preferences") {
      if (method === "PATCH") { prefs = { ...prefs, ...JSON.parse(init.body) }; return new Response(null, { status: 204 }); }
      return json([prefs]);
    }
    // Sign-ups are off: no link for an email without an account.
    if (url.pathname === "/auth/v1/magiclink") return json({}, accounts.has(JSON.parse(init.body).email) ? 200 : 422);
    return plainFetch(input, init);
  };
  const change = async (token, action, email) => {
    calls = [];
    const r = await emails.onRequestPost({ request: new Request(ORIGIN + "/api/allowed-emails", { method: "POST", headers: { Authorization: `Bearer ${token}` }, body: JSON.stringify({ action, email }) }), env });
    return { status: r.status, body: await r.json() };
  };
  const list = async (token) => (await emails.onRequestGet({ request: new Request(ORIGIN + "/api/allowed-emails", { headers: { Authorization: `Bearer ${token}` } }), env })).json();

  ok("a stranger can't add themselves", (await change("tok-stranger", "add", "stranger@example.com")).status === 403 && rows.size === 0);
  ok("not a plain email → 400, nothing saved", (await Promise.all(["x", "a@b", "a@b.com,c@d.com", "*@example.com", "a b@c.com", null].map((e) => change("tok-owner", "add", e)))).every((r) => r.status === 400) && rows.size === 0);
  ok("not added yet → no access", (await through("/api/machines", { token: "tok-friend" })) === 403);
  ok("the owner adds an email: saved in lower case, with its account", (await change("tok-owner", "add", " Friend@Example.com ")).status === 200 && rows.has("allowed_email:friend@example.com") && accounts.has("friend@example.com"));
  ok("... and it gets in, without a new deploy", (await through("/api/machines", { token: "tok-friend" })) === 299);
  ok("... and can ask for a sign-in link", (await loginCall(env, "friend@example.com")).status === 200);
  accounts.delete("friend@example.com");
  ok("... also when the account is missing: it is made then", (await loginCall(env, "friend@example.com")).status === 200 && accounts.has("friend@example.com"));
  ok("adding it twice, or an owner → 409", (await change("tok-owner", "add", "friend@example.com")).status === 409 && (await change("tok-owner", "add", "owner@example.com")).status === 409);
  ok("someone added can't add or remove others", (await change("tok-friend", "add", "x@example.com")).status === 403 && (await change("tok-friend", "remove", "friend@example.com")).status === 403);
  const mine = await list("tok-owner"), theirs = await list("tok-friend");
  ok("the list: full addresses only for the owner", mine.can_manage && mine.added[0] === "friend@example.com" && mine.owners[0] === "o***r@example.com" && !theirs.can_manage && theirs.added[0] === "f***d@example.com");
  ok("without ALLOWED_EMAILS an added email doesn't get in either", (await through("/api/machines", { token: "tok-friend", e: { ...env, ALLOWED_EMAILS: "" } })) === 503);
  dbDown = true;
  ok("database down: the owner gets in, the others don't", (await through("/api/machines", { token: "tok-owner" })) === 299 && (await through("/api/machines", { token: "tok-friend" })) === 403);
  dbDown = false;
  ok("an owner can't be removed here", (await change("tok-owner", "remove", "owner@example.com")).status === 409);
  const gone = await change("tok-owner", "remove", "friend@example.com");
  ok("removed: out at once, same session", gone.status === 200 && (await through("/api/machines", { token: "tok-friend" })) === 403 && (await loginCall(env, "friend@example.com")).status === 403);
  ok("... and their alerts and bot stop, other settings stay", gone.body.alerts_stopped && prefs.telegram === null && prefs.notifications.webhook_enabled === false && prefs.notifications.time_zone === "UTC");
  ok("removing it again → 404", (await change("tok-owner", "remove", "friend@example.com")).status === 404);
  globalThis.fetch = plainFetch;
}

// --- webhook URLs
const valid = (u) => fmt.validWebhookUrl(u);
ok("public https webhooks are fine", valid("https://discord.com/api/webhooks/1/abc") && valid("https://hooks.slack.com/services/T/B/x"));
ok("no http, credentials, IPs or local names", !valid("http://example.com/x") && !valid("https://user:pw@example.com/x") && !valid("https://127.0.0.1/x") && !valid("https://169.254.169.254/latest") && !valid("https://[::1]/x") && !valid("https://0x7f000001/x") && !valid("https://localhost/x") && !valid("https://printer.local/x") && !valid("https://intranet/x"));

console.log(results.join("\n"));
console.log(`\n${results.length} security checks passed`);
