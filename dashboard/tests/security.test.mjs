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

// --- webhook URLs
const valid = (u) => fmt.validWebhookUrl(u);
ok("public https webhooks are fine", valid("https://discord.com/api/webhooks/1/abc") && valid("https://hooks.slack.com/services/T/B/x"));
ok("no http, credentials, IPs or local names", !valid("http://example.com/x") && !valid("https://user:pw@example.com/x") && !valid("https://127.0.0.1/x") && !valid("https://169.254.169.254/latest") && !valid("https://[::1]/x") && !valid("https://0x7f000001/x") && !valid("https://localhost/x") && !valid("https://printer.local/x") && !valid("https://intranet/x"));

console.log(results.join("\n"));
console.log(`\n${results.length} security checks passed`);
