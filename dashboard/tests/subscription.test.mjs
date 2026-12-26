// Tests the renewal estimate and the cron's subscription alerts (real code, fake Supabase/Telegram).
// Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-test-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const opts = { format: "esm", platform: "neutral", bundle: true, logLevel: "error" };
await build({ ...opts, entryPoints: [`${repo}/dashboard/src/lib/subscription.ts`], outfile: `${outDir}/subscription.mjs` });
await build({ ...opts, entryPoints: [`${repo}/dashboard/functions/api/cron-check-notifications.ts`], outfile: `${outDir}/cron.mjs` });
await build({ ...opts, entryPoints: [`${repo}/dashboard/functions/api/preferences.ts`], outfile: `${outDir}/preferences.mjs` });
const prefsApi = await import(pathToFileURL(`${outDir}/preferences.mjs`).href);
const lib = await import(pathToFileURL(`${outDir}/subscription.mjs`).href);
const cron = await import(pathToFileURL(`${outDir}/cron.mjs`).href);

const results = [];
const check = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };
const D = (s) => new Date(s);

// --- renewal estimate
check("renews on the same day next month", lib.nextRenewal(D("2026-08-07T10:04:41Z"), D("2026-12-04T12:00:00Z")).toISOString() === "2026-12-07T10:04:41.000Z");
check("after this month's day: next month", lib.nextRenewal(D("2026-08-07T10:04:41Z"), D("2026-12-07T11:00:00Z")).toISOString() === "2027-01-07T10:04:41.000Z");
check("same day, before the time: today", lib.nextRenewal(D("2026-08-07T10:04:41Z"), D("2026-12-07T09:00:00Z")).toISOString() === "2026-12-07T10:04:41.000Z");
check("started on the 31st: last day of February", lib.nextRenewal(D("2026-01-31T08:00:00Z"), D("2027-02-10T00:00:00Z")).toISOString() === "2027-02-28T08:00:00.000Z");
check("... and back to the 31st in March", lib.nextRenewal(D("2026-01-31T08:00:00Z"), D("2027-03-01T00:00:00Z")).toISOString() === "2027-03-31T08:00:00.000Z");
check("just subscribed: one month later", lib.nextRenewal(D("2026-12-04T10:00:00Z"), D("2026-12-04T10:00:00Z")).toISOString() === "2027-01-04T10:00:00.000Z");
check("year change", lib.nextRenewal(D("2026-08-20T00:00:00Z"), D("2026-12-25T00:00:00Z")).toISOString() === "2027-01-20T00:00:00.000Z");
const act = { status: "active", startedAt: D("2026-07-29T09:38:15Z") };
const at = (day, now, s = act) => { const r = lib.planRenewal(s, day, D(now)); return r && `${r.at.toISOString().slice(0, 10)} ${r.estimated}`; };
check("no day given: estimated from the start", at(undefined, "2026-12-26T22:00:00Z") === "2026-12-29 true");
check("the day the user gave wins, and isn't an estimate", at(20, "2026-12-26T22:00:00Z") === "2027-01-20 false");
check("... also without a start date, and on short months", at(20, "2026-12-26T22:00:00Z", { status: "active", startedAt: null }) === "2027-01-20 false" && at(31, "2027-02-10T00:00:00Z") === "2027-02-28 false");
check("... a day that makes no sense is ignored", [0, 32, 1.5, "20", null].every((d) => at(d, "2026-12-26T22:00:00Z") === "2026-12-29 true"));
check("... no renewal when the plan isn't active", at(20, "2026-12-26T22:00:00Z", { ...act, status: "canceled" }) === null);
check("labels", lib.untilLabel(D("2026-12-07T12:00:00Z"), D("2026-12-04T12:00:00Z")) === "in 3 days" &&
  lib.untilLabel(D("2026-12-05T12:00:00Z"), D("2026-12-04T12:00:00Z")) === "tomorrow" &&
  lib.untilLabel(D("2026-12-04T17:00:00Z"), D("2026-12-04T12:00:00Z")) === "in 5 hours");
check("problems", lib.subscriptionProblem({ billingIssue: true }) && lib.subscriptionProblem({ paused: true }) &&
  lib.subscriptionProblem({ status: "past_due" }) === "The subscription is past due." &&
  lib.subscriptionProblem({ status: "active", billingIssue: false, paused: false }) === null &&
  lib.subscriptionProblem({ status: "active", billingIssue: null, paused: null }) === null);
check("no subscription in details", lib.parseSubscription({ limits: [] }) === null && lib.parseSubscription(null) === null);

// --- cron
const HOUR = 3_600_000;
const monthBefore = (d) => { const x = new Date(d); x.setUTCMonth(x.getUTCMonth() - 1); return x; };
let sub; // details.subscription served by the fake rate_limits
let history = [];
let telegrams = [];
let prefs;
let patches = [];
let legacyDb = false;
let limits = [10, 20]; // latest 5-hour and weekly %
globalThis.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === "string" ? input : input.url);
  const json = (d, status = 200) => new Response(JSON.stringify(d), { status });
  if (url.hostname === "api.telegram.org") {
    if (url.pathname.endsWith("/sendMessage")) telegrams.push(JSON.parse(init.body).text);
    return json({ ok: true });
  }
  if (url.hostname === "api.github.com") return json({ message: "Not Found" }, 404); // no release yet: no release alerts here
  if (url.pathname === "/rest/v1/machines") return json([]);
  const path = url.pathname.replace("/rest/v1/", "");
  if (url.pathname === "/auth/v1/user") return json({ id: "u1" });
  if (path === "user_preferences") {
    if (init.method === "POST") prefs = JSON.parse(init.body);
    if (init.method === "PATCH") { patches.push(JSON.parse(init.body)); prefs = { ...prefs, ...JSON.parse(init.body) }; }
    return json(prefs ? [prefs] : []);
  }
  if (path === "rate_limits") {
    const row = { id: 1, timestamp: new Date(now - 5 * 60_000).toISOString(), window_5h_percent: limits[0], window_1w_percent: limits[1] };
    if (url.searchParams.get("select").includes("details")) {
      if (legacyDb) return json({ code: "42703", message: "column rate_limits.details does not exist" }, 400);
      return json([{ ...row, source: "claude", details: { limits: [], ...(sub ? { subscription: sub } : {}) } }]);
    }
    return json([row]);
  }
  if (path === "notification_history") {
    if ((init.method ?? "GET") === "POST") { history.push(JSON.parse(init.body)); return json(null, 201); }
    if (!url.searchParams.get("type")) return json([]); // replacing earlier messages: covered in notifications.test.mjs
    const type = url.searchParams.get("type").slice(3);
    const channel = url.searchParams.get("channel")?.slice(3);
    const since = Date.parse(url.searchParams.get("sent_at").slice(4));
    return json(history.filter((h) => h.type === type && (!channel || h.channel === channel) && (h.sent_at ?? Date.now()) >= since));
  }
  if (path === "rpc/apply_retention") return json({ skipped: true });
  if (path === "rpc/get_project_costs") return json([]);
  throw new Error("unexpected " + url);
};
const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc", CRON_SECRET: "s3cret-0123456789" };
const run = async (secret = "s3cret-0123456789") => {
  const r = await cron.onRequestPost({ request: new Request("https://app.test/api/cron-check-notifications", { method: "POST", headers: { "X-Cron-Secret": secret } }), env });
  return { status: r.status, data: await r.json() };
};
const reset = () => { history = []; telegrams = []; };
const now = Date.now();
const makeSub = (renewInHours, extra = {}) => ({
  plan: "Max 5x", status: "active", billing_type: "stripe_subscription",
  started_at: monthBefore(new Date(now + renewInHours * HOUR)).toISOString(),
  billing_issue: false, paused: false, checked_at: new Date(now - HOUR).toISOString(), ...extra,
});
prefs = { user_id: "u1", project_budgets: {}, notifications: { webhook_url: null, webhook_enabled: false, types: { project_budget: true, rate_limit: true } },
  telegram: { bot_token: "123:abc", chat_id: 42, enabled: true } };

check("cron still needs its secret", (await run("wrong")).status === 401 && telegrams.length === 0);

sub = makeSub(66); reset();
let r = await run();
check("3 days before: one Telegram reminder", r.status === 200 && telegrams.length === 1 &&
  telegrams[0].includes("Your Max 5x plan renews in 3 days") && telegrams[0].includes("<b>Max 5x</b>") &&
  history[0].type.endsWith("_3d"));
await run();
check("... sent only once, even on later runs", telegrams.length === 1);
history[0].sent_at = now - 2 * 24 * HOUR; // pretend it went out two days ago (not today)
await run();
check("... and not again the next day", telegrams.length === 1);

sub = makeSub(20);
await run();
check("the day before: a second reminder", telegrams.length === 2 && telegrams[1].includes("renews in 20 hours") && history.at(-1).type.endsWith("_1d"));
await run();
check("... also only once", telegrams.length === 2);

sub = makeSub(24 * 5); reset();
await run();
check("5 days away: nothing yet", telegrams.length === 0);

// The user's own day replaces the estimate in the reminders too.
const dayIn = (h) => new Date(now + h * HOUR).getUTCDate();
sub = makeSub(66); reset(); prefs.notifications.renewal_day = dayIn(24 * 12);
await run();
check("the user's day is far: no reminder on the estimated one", telegrams.length === 0);
sub = makeSub(24 * 12); reset(); prefs.notifications.renewal_day = dayIn(48);
await run();
check("the user's day is near: reminder, not called an estimate", telegrams.length === 1 && telegrams[0].includes("plan renews") && !telegrams[0].includes("estimated"));
delete prefs.notifications.renewal_day;

sub = makeSub(66, { billing_issue: true }); reset();
await run();
check("payment problem: alert instead of the reminder", telegrams.length === 1 && telegrams[0].includes("needs attention") &&
  telegrams[0].includes("problem with the payment"));
await run();
check("... at most once a day", telegrams.length === 1);

sub = makeSub(66, { status: "canceled" }); reset();
await run();
check("plan no longer active: alert", telegrams.length === 1 && telegrams[0].includes("The subscription is canceled."));

sub = makeSub(66, { checked_at: new Date(now - 4 * 24 * HOUR).toISOString() }); reset();
await run();
check("old subscription info: no alert", telegrams.length === 0);

sub = makeSub(66); reset();
prefs.notifications.types.subscription = false;
await run();
check("turned off in Settings: no alert", telegrams.length === 0);
prefs.notifications.types.subscription = true;

sub = null; reset();
r = await run();
check("no subscription info yet: nothing, no error", r.status === 200 && telegrams.length === 0);

legacyDb = true; reset();
r = await run();
check("database without migration 008: nothing, no error", r.status === 200 && telegrams.length === 0);
legacyDb = false;

sub = makeSub(66, { plan: "<b>x</b>" }); reset();
await run();
check("plan text is escaped for Telegram", telegrams[0].includes("&lt;b&gt;x&lt;/b&gt;"));

// --- 90% limit alerts remind you of free limit resets
sub = null; reset(); limits = [95, 92];
await run();
const limitMsgs = telegrams.filter((t) => t.includes("limit at"));
check("limit alerts at 90%+ mention free limit resets (5-hour and weekly)", limitMsgs.length === 2 &&
  limitMsgs.every((t) => t.includes("free limit resets") && t.includes("<b>Settings → Usage</b>")) &&
  limitMsgs.some((t) => t.includes("5-hour limit at 95%") && t.includes("<b>95%</b>")));
limits = [10, 20];

// --- the plan in Settings follows the one Claude reports
const callPrefs = async (method, body) => {
  const request = new Request("https://app.test/api/preferences", { method, headers: { Authorization: "Bearer t" }, ...(body ? { body: JSON.stringify(body) } : {}) });
  return (await prefsApi[method === "GET" ? "onRequestGet" : "onRequestPut"]({ request, env })).json();
};
let p;
patches = []; // the cron runs above saved the Telegram webhook
sub = makeSub(66, { plan: "Pro" });
prefs = { user_id: "u1", plan_name: "max5x", plan_cost: 100 };
p = await callPrefs("GET");
check("a plan picked by hand before gives way to the one Claude reports, with nothing to choose",
  p.plan_name === "auto" && p.plan_cost === 20 && p.plan_detected === "Pro" && prefs.plan_name === "auto" && prefs.plan_cost === 20);
for (const name of ["none", null]) {
  prefs = { user_id: "u1", plan_name: name, plan_cost: null };
  p = await callPrefs("GET");
  check(`... and so does "${name}"`, p.plan_name === "auto" && p.plan_cost === 20);
}
p = await callPrefs("PUT", { plan_name: "custom", plan_cost: 17 });
check("a custom price stays as typed", p.plan_name === "custom" && p.plan_cost === 17);
p = await callPrefs("GET");
check("... on later visits too", p.plan_name === "custom" && p.plan_cost === 17 && p.plan_detected === "Pro");
p = await callPrefs("PUT", { plan_name: "auto", plan_cost: null });
check("back to automatic: the detected plan's price", p.plan_name === "auto" && p.plan_cost === 20 && prefs.plan_cost === 20);
patches = [];
await callPrefs("GET");
check("... saved only when it changes", patches.length === 0);
sub = makeSub(66, { plan: "Max 20x" });
p = await callPrefs("GET");
check("changing plan: the price follows, and is kept for the MCP server", p.plan_cost === 200 && prefs.plan_cost === 200);
legacyDb = true;
p = await callPrefs("GET");
check("nothing read from Claude: the last known price stays", p.plan_cost === 200 && p.plan_detected === null);
legacyDb = false;
sub = makeSub(66, { plan: "Team" });
p = await callPrefs("GET");
check("a plan without a fixed price: no price instead of a wrong one", p.plan_cost === null && p.plan_detected === "Team");
prefs = { user_id: "u1", plan_name: "max5x", plan_cost: 100 };
p = await callPrefs("GET");
check("... but one picked by hand stays then", p.plan_name === "max5x" && p.plan_cost === 100);
sub = null;
p = await callPrefs("GET");
check("... and when Claude's plan isn't known", p.plan_name === "max5x" && p.plan_cost === 100 && p.plan_detected === null);
prefs = null; sub = makeSub(66, { plan: "Max 5x" });
p = await callPrefs("GET");
check("new users start on Automatic", p.plan_name === "auto" && p.plan_cost === 100);

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
