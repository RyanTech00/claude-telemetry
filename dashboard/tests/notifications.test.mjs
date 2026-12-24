// Tests the alerts: what they say, how each channel shows them, when they go
// out (once per channel and event), channels that stop working, muting, the
// bot's commands and the test messages (real code, fake Supabase/Telegram/webhooks).
// Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-notif-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const load = async (name, path) => {
  await build({ format: "esm", platform: "neutral", bundle: true, logLevel: "error", entryPoints: [`${repo}/dashboard/${path}`], outfile: `${outDir}/${name}.mjs` });
  return import(pathToFileURL(`${outDir}/${name}.mjs`).href);
};
const fmt = await load("format", "functions/_shared/alertFormat.ts");
const alerts = await load("alerts", "functions/_shared/alerts.ts");
const cmds = await load("commands", "functions/_shared/telegramCommands.ts");
const cron = await load("cron", "functions/api/cron-check-notifications.ts");
const hook = await load("hook", "functions/api/telegram-webhook.ts");
const notifications = await load("notifications", "functions/api/notifications.ts");
const telegram = await load("telegram", "functions/api/telegram.ts");

const results = [];
const check = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };

const ORIGIN = "https://dash.example.com";
const NOW = new Date("2026-12-10T14:00:00Z"); // a Thursday
const H = 3_600_000;

// ------------------------------------------------------------------ the formats
const sample = {
  type: "rate_limit_1w_x_90",
  level: "warning",
  title: "Weekly limit at 92%",
  text: "You've used **92%** of your weekly limit. It resets **Sat 12 Dec 18:00**.",
  fields: [{ name: "Used", value: "92%" }, { name: "Resets", value: "Sat 12 Dec 18:00" }],
  tip: "Look under **Settings → Usage**.",
  link: { path: "/limits", label: "Open Limits" },
  mutable: true,
};
let t = fmt.toTelegram(sample, ORIGIN);
check("Telegram: icon and bold title, bold from **, fields, tip in italics",
  t.text.startsWith("<b>Warning · Weekly limit at 92%</b>") && t.text.includes("<b>92%</b>") && t.text.includes("Used: <b>92%</b>") &&
  t.text.includes("<i>Look under <b>Settings → Usage</b>.</i>"));
const row = t.reply_markup.inline_keyboard[0];
check("Telegram: an Open Limits button to the dashboard and a Mute 24 h button",
  row[0].url === `${ORIGIN}/limits` && row[0].text === "Open Limits" && row[1].callback_data === "mute:24");
check("Telegram: no dashboard address → no link button", fmt.toTelegram(sample, null).reply_markup.inline_keyboard[0].length === 1);
check("Telegram: text is escaped", fmt.toTelegram({ ...sample, title: "<b>x</b>", text: "a < b & c" }, null).text.includes("&lt;b&gt;x&lt;/b&gt;") &&
  fmt.toTelegram({ ...sample, text: "a < b & c" }, null).text.includes("a &lt; b &amp; c"));

const d = fmt.toDiscord(sample, ORIGIN, NOW).embeds[0];
check("Discord: one embed with a clickable title, colour by level, link and tip in the text, inline fields",
  d.title === "Warning · Weekly limit at 92%" && d.url === `${ORIGIN}/limits` && d.color === 0xf59e0b &&
  d.description.includes("*Look under **Settings → Usage**.*") && d.description.includes(`[Open Limits →](${ORIGIN}/limits)`) &&
  d.fields.length === 2 && d.fields.every((f) => f.inline) && d.footer.text === "Claude Telemetry" && d.timestamp === NOW.toISOString());
check("Discord: Discord's limits are respected",
  fmt.toDiscord({ ...sample, title: "x".repeat(400), text: "y".repeat(5000), fields: Array.from({ length: 30 }, (_, i) => ({ name: `f${i}`, value: "z".repeat(2000) })) }, null).embeds[0].title.length === 256);
const s = fmt.toSlack(sample, ORIGIN);
check("Slack: header, text with Slack bold, fields, tip and link in a context block",
  s.blocks[0].type === "header" && s.blocks[1].text.text.includes("*92%*") && s.blocks[2].fields.length === 2 &&
  s.blocks[3].elements.some((e) => e.text === `<${ORIGIN}/limits|Open Limits>`) && s.text.startsWith("Weekly limit at 92%: You've used 92%"));
const g = fmt.toGeneric(sample, ORIGIN, NOW);
check("other webhooks: plain JSON (event, level, text without markup, url) plus the embed",
  g.event === "rate_limit_1w_x_90" && g.level === "warning" && g.text.startsWith("You've used 92%") && g.url === `${ORIGIN}/limits` && g.embeds.length === 1);
check("webhook kind from the address",
  fmt.webhookKind("https://discord.com/api/webhooks/1/x") === "discord" && fmt.webhookKind("https://discordapp.com/api/webhooks/1/x") === "discord" &&
  fmt.webhookKind("https://hooks.slack.com/services/x") === "slack" && fmt.webhookKind("https://n8n.example.com/hook") === "generic" &&
  fmt.webhookKind("https://discord.com.evil.example/x") === "generic");
check("a full https link is used as is", fmt.linkUrl({ ...sample, link: { path: "https://claude.ai/settings/billing", label: "x" } }, ORIGIN) === "https://claude.ai/settings/billing");

check("times: today / tomorrow / weekday, in the user's zone",
  fmt.whenLabel(new Date("2026-12-10T18:00:00Z"), "Europe/Lisbon", NOW) === "today 18:00" &&
  fmt.whenLabel(new Date("2026-12-11T09:30:00Z"), "Europe/Lisbon", NOW) === "tomorrow 09:30" &&
  fmt.whenLabel(new Date("2026-12-12T18:00:00Z"), "Europe/Lisbon", NOW) === "Sat 12 Dec 18:00" &&
  fmt.whenLabel(new Date("2026-12-10T23:30:00Z"), "Asia/Tokyo", NOW) === "tomorrow 08:30");
check("times: UTC says so; an unknown zone falls back to UTC",
  fmt.whenLabel(new Date("2026-12-10T18:00:00Z"), "UTC", NOW) === "today 18:00 UTC" && fmt.zoneOf("Mars/Olympus") === "UTC" && fmt.zoneOf(undefined) === "UTC");

// ------------------------------------------------------------------ what alerts say
const view = (o) => ({ fiveHour: null, weekly: null, updatedAt: new Date(NOW.getTime() - 5 * 60_000), fiveHourResetsAt: null, weeklyResetsAt: null, limits: [], ...o });
let a = alerts.limitAlerts(view({ fiveHour: 93.6, fiveHourResetsAt: new Date("2026-12-10T17:00:00Z") }), "Europe/Lisbon", NOW);
check("limit at 93.6%: a warning that says when it resets",
  a.length === 1 && a[0].level === "warning" && a[0].title === "5-hour limit at 93%" && a[0].text.includes("It resets **today 17:00**") &&
  a[0].type === "rate_limit_5h_2026-12-10T17:00_90" && a[0].tip.includes("free limit resets"));
a = alerts.limitAlerts(view({ fiveHour: 100, fiveHourResetsAt: new Date("2026-12-10T17:00:00Z") }), "UTC", NOW);
check("limit at 100%: critical, its own event in the same window", a[0].level === "critical" && a[0].title === "5-hour limit reached" && a[0].type.endsWith("_100"));
a = alerts.limitAlerts(view({ weekly: 91 }), "UTC", NOW);
check("no reset time (status line): the window is the day", a[0].type === "rate_limit_1w_2026-12-10_90" && !a[0].fields.some((f) => f.name === "Resets"));
a = alerts.limitAlerts(view({ weekly: 50, limits: [{ kind: "weekly_scoped", group: "weekly", label: "Weekly · Opus", percent: 95, resetsAt: new Date("2026-12-12T18:00:00Z") }] }), "UTC", NOW);
check("a model's weekly limit counts too", a.length === 1 && a[0].title === "Weekly Opus limit at 95%" && a[0].type.startsWith("rate_limit_1w_opus_"));
check("under 90% or reset since the reading: nothing", alerts.limitAlerts(view({ fiveHour: 89.9, weekly: null }), "UTC", NOW).length === 0);

a = alerts.budgetAlerts([{ project: "my-project", cost: 46 }, { project: "other", cost: 10 }], { "my-project": 50, other: 100 }, "UTC", NOW);
check("budget at 92% this month: warning with spend, budget, days left and the pace",
  a.length === 1 && a[0].title === "my-project at 92% of its budget" && a[0].type === "project_budget_my-project_2026-12_90" &&
  a[0].text.includes("**$46.00** of its **$50.00** budget for December, with 21 days to go") &&
  a[0].fields.some((f) => f.name === "At this pace" && f.value === "$143 by month end"));
a = alerts.budgetAlerts([{ project: "my-project", cost: 51 }], { "my-project": 50 }, "UTC", NOW);
check("over budget: critical, its own event", a[0].level === "critical" && a[0].title === "my-project is over budget" && a[0].type.endsWith("_100"));
check("the month is the user's: 31 Dec 23:30 UTC is still December in Lisbon, already January in Tokyo",
  alerts.budgetAlerts([{ project: "p", cost: 95 }], { p: 100 }, "Europe/Lisbon", new Date("2026-12-31T23:30:00Z"))[0].type === "project_budget_p_2026-12_90" &&
  alerts.budgetAlerts([{ project: "p", cost: 95 }], { p: 100 }, "Asia/Tokyo", new Date("2026-12-31T23:30:00Z"))[0].type === "project_budget_p_2027-01_90");

const test = alerts.testAlert("Discord", "UTC", NOW);
check("the test alert has a real alert's layout and says it's a test",
  test.level === "test" && test.title === "Discord alerts are working" && test.text.includes("This is a test") && test.fields.length === 2 && !test.mutable);

// ------------------------------------------------------------------ the world
let w;
const reset = () => {
  w = {
    prefs: [{
      user_id: "u1",
      project_budgets: { "my-project": 50 },
      notifications: { webhook_url: "https://discord.com/api/webhooks/1/tok", webhook_enabled: true, types: { project_budget: true, rate_limit: true, subscription: true, release: true }, time_zone: "Europe/Lisbon" },
      telegram: { bot_token: "123456:" + "A".repeat(35), bot_username: "alerts_bot", chat_id: 42, enabled: true, webhook_secret: "a".repeat(64), webhook_url: `${ORIGIN}/api/telegram-webhook`, webhook_version: 2 },
    }],
    limits: { id: 1, timestamp: new Date(Date.now() - 5 * 60_000).toISOString(), window_5h_percent: 95, window_1w_percent: 40, source: "claude", five_hour_resets_at: new Date(Date.now() + 2 * H).toISOString(), seven_day_resets_at: new Date(Date.now() + 50 * H).toISOString(), details: { limits: [] } },
    costs: [{ project: "my-project", total_cost: 10 }],
    summary: [],
    machines: [{ id: "m1", name: "Desktop", agent_version: "0.5.1", last_sync_at: new Date(Date.now() - 3 * 60_000).toISOString(), is_active: true }],
    syncLog: [], // synced_at times
    history: [],
    rowId: 0,
    msgId: 0,
    hookId: 0,
    no010: false,
    tg: [], // Telegram calls
    hooks: [], // webhook posts
    hookStatus: 204,
    tgFail: null, // { error_code, description } for sendMessage
    users: { "good-session": { id: "u1", email: "me@example.com" } },
  };
};
reset();
const tgCalls = (m) => w.tg.filter((c) => c.method === m);
const sends = () => tgCalls("sendMessage").map((c) => c.body);

globalThis.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === "string" ? input : input.url);
  const method = init.method ?? "GET";
  const body = init.body ? JSON.parse(init.body) : undefined;
  const json = (dd, status = 200) => new Response(JSON.stringify(dd), { status });
  if (url.hostname === "api.github.com" || url.hostname === "github.com") return json({ message: "Not Found" }, 404);
  if (url.hostname === "api.telegram.org") {
    const [, , m] = /^\/bot([^/]+)\/(\w+)$/.exec(url.pathname);
    w.tg.push({ method: m, body });
    if (m === "sendMessage" && w.tgFail) return json({ ok: false, ...w.tgFail }, w.tgFail.error_code);
    return json({ ok: true, result: m === "sendMessage" ? { message_id: ++w.msgId } : true });
  }
  if (url.hostname === "discord.com" || url.hostname === "hooks.slack.com") {
    w.hooks.push({ url: url.href, method, body });
    // ?wait=true: Discord answers with the message (its id lets us edit or delete it).
    if (w.hookStatus === 204 && method === "POST" && url.searchParams.get("wait") === "true") return json({ id: `13000000000000000${++w.hookId}` });
    return new Response(null, { status: method === "POST" ? w.hookStatus : 204 });
  }
  if (url.pathname === "/auth/v1/user") {
    const u = w.users[(new Headers(init.headers).get("Authorization") || "").replace("Bearer ", "")];
    return u ? json(u) : json({ msg: "invalid JWT" }, 401);
  }
  const path = url.pathname.replace("/rest/v1/", "");
  const p = url.searchParams;
  if (path === "user_preferences") {
    if (method === "PATCH") {
      Object.assign(w.prefs[0], body);
      return new Response(null, { status: 204 });
    }
    const secret = p.get("telegram->>webhook_secret");
    if (secret) return json(w.prefs.filter((u) => u.telegram?.webhook_secret === secret.slice(3)));
    return json(w.prefs);
  }
  if (path === "rate_limits") return json(w.limits ? [w.limits] : []);
  if (path === "machines") return json(w.machines);
  if (path === "sync_log") return json(w.syncLog.filter((s) => matches(s, p.get("synced_at"))).sort().slice(0, 1).map((synced_at) => ({ synced_at })));
  if (path === "notification_history") {
    if (method === "POST") {
      if (w.no010 && "thread" in body) return json({ code: "PGRST204", message: "Could not find the 'thread' column" }, 400);
      w.history.push({ id: ++w.rowId, ...body, sent_at: new Date().toISOString() });
      return json(null, 201);
    }
    if (w.no010 && [...p.keys()].some((k) => ["thread", "resolved_at", "message_ref", "resolve_at"].includes(k))) return json({ code: "42703" }, 400);
    let rows = w.history.filter((h) => [...p.entries()].every(([k, v]) => ["select", "order", "limit"].includes(k) || matches(h[k], v)));
    if (method === "PATCH") { rows.forEach((h) => Object.assign(h, body)); return new Response(null, { status: 204 }); }
    if (p.get("order") === "sent_at.desc") rows = [...rows].reverse();
    return json(rows);
  }
  if (path === "rpc/get_project_costs") return json(w.costs);
  if (path === "rpc/get_usage_summary") return json(w.summary);
  if (path === "rpc/apply_retention") return json({ skipped: true });
  if (path === "agent_updates") return json([]);
  throw new Error(`unexpected ${method} ${url}`);
};

// Enough of PostgREST's filters for these queries.
function matches(value, f) {
  if (f === "is.null") return value == null;
  if (f === "not.is.null") return value != null;
  const [op, ...rest] = f.split(".");
  const arg = rest.join(".");
  if (op === "eq") return String(value) === arg;
  if (op === "neq") return String(value) !== arg;
  if (op === "lt") return value != null && Date.parse(value) < Date.parse(arg);
  if (op === "gte") return value != null && Date.parse(value) >= Date.parse(arg);
  throw new Error("filter not in this fake: " + f);
}

const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc" };
const run = () => cron.runChecks(env, ORIGIN);
const prefs = () => w.prefs[0];

// ------------------------------------------------------------------ when alerts go out
let r = await run();
check("5-hour limit at 95%: one alert on Telegram and one on Discord",
  r.notifications_sent === 2 && sends().length === 1 && w.hooks.length === 1 &&
  sends()[0].text.includes("5-hour limit at 95%") && w.hooks[0].body.embeds[0].title === "Warning · 5-hour limit at 95%");
check("... the Telegram alert has the dashboard and mute buttons; Discord links to the dashboard",
  sends()[0].reply_markup.inline_keyboard[0][0].url === `${ORIGIN}/limits` && w.hooks[0].body.embeds[0].url === `${ORIGIN}/limits`);
await run();
check("... and not again in the same window", sends().length === 1 && w.hooks.length === 1);
w.limits.window_5h_percent = 100;
await run();
check("reaching 100% in that window: one more, critical", sends().length === 2 && sends()[1].text.startsWith("<b>Critical · 5-hour limit reached</b>"));
w.limits.five_hour_resets_at = new Date(Date.now() + 7 * H).toISOString();
w.limits.window_5h_percent = 92;
await run();
check("the next window at 92%: a new alert (the old scheme sent one a day)", sends().length === 3);

reset();
w.hookStatus = 500;
await run();
check("Discord fails, Telegram works: only Telegram is recorded", w.history.length === 1 && w.history[0].channel === "telegram");
w.hookStatus = 204;
await run();
check("... the next run gives Discord the alert, and Telegram doesn't get it twice",
  w.history.length === 2 && w.history[1].channel === "webhook" && sends().length === 1);

reset();
w.hookStatus = 404;
await run();
check("a deleted Discord webhook: turned off, with the reason for Settings",
  prefs().notifications.webhook_enabled === false && /deleted/.test(prefs().notifications.webhook_error.message) && w.history.every((h) => h.channel === "telegram"));
const posts = w.hooks.length;
await run();
check("... and not called again", w.hooks.length === posts);

reset();
w.tgFail = { error_code: 403, description: "Forbidden: bot was blocked by the user" };
await run();
check("a blocked bot: Telegram alerts turned off, with the reason", prefs().telegram.enabled === false && /blocked/.test(prefs().telegram.last_error.message));
w.tgFail = { error_code: 400, description: "Bad Request: something else" };
prefs().telegram.enabled = true;
w.history = [];
await run();
check("other Telegram errors: tried again later, alerts stay on", prefs().telegram.enabled === true && !w.history.some((h) => h.channel === "telegram"));
w.tgFail = null;

reset();
prefs().telegram.muted_until = new Date(Date.now() + H).toISOString();
await run();
check("muted: nothing on Telegram (Discord still gets it), nothing recorded for Telegram",
  sends().length === 0 && w.hooks.length === 1 && !w.history.some((h) => h.channel === "telegram"));
prefs().telegram.muted_until = new Date(Date.now() - 1000).toISOString();
await run();
check("... after the mute: the alert that still applies comes", sends().length === 1);

reset();
w.limits.window_5h_percent = 10;
w.costs = [{ project: "my-project", total_cost: 47 }];
await run();
check("a project at 94% of its budget this month: alert on both channels",
  sends().length === 1 && sends()[0].text.includes("my-project at 94% of its budget") && w.hooks.length === 1);
await run();
check("... once a month, not every day", sends().length === 1);

reset();
w.limits = { id: 1, timestamp: new Date(Date.now() - 6 * H).toISOString(), window_5h_percent: 97, window_1w_percent: 20, source: "claude", five_hour_resets_at: new Date(Date.now() - H).toISOString(), seven_day_resets_at: null, details: { limits: [] } };
await run();
check("a reading from a window that has reset: no alert", sends().length === 0);

reset();
prefs().notifications.webhook_url = "https://hooks.slack.com/services/T/B/x";
await run();
check("Slack webhooks get Slack blocks", w.hooks[0].body.blocks?.[0].type === "header");

// ------------------------------------------------------------------ one message per subject
reset();
await run();
const first = w.history.find((h) => h.channel === "telegram");
const firstHook = w.history.find((h) => h.channel === "webhook");
check("each sent alert keeps its message id and thread, and when it will be over",
  first.message_ref === "1" && first.thread.startsWith("rate_limit_5h_") && Date.parse(first.resolve_at) > Date.now() &&
  /^The 5-hour limit reset on /.test(first.resolved_text) && /^13\d{16,}$/.test(firstHook.message_ref) && w.hooks[0].url.endsWith("?wait=true"));
w.limits.window_5h_percent = 100;
await run();
check("100% in the same window: the 90% message is deleted on Telegram, the new one rings",
  tgCalls("deleteMessage").length === 1 && tgCalls("deleteMessage")[0].body.message_id === 1 && sends().length === 2 && first.resolved_at);
check("... and on Discord the old message is deleted too",
  w.hooks.some((h) => h.method === "DELETE" && h.url === `https://discord.com/api/webhooks/1/tok/messages/${firstHook.message_ref}`) && firstHook.resolved_at);
for (const h of w.history) if (!h.resolved_at) h.resolve_at = new Date(Date.now() - 1000).toISOString();
w.limits.window_5h_percent = 10;
await run();
const edit = tgCalls("editMessageText").at(-1)?.body;
check("once the window is over: the message is edited to say so, quietly, without buttons",
  edit?.message_id === 2 && edit.text.startsWith("<b>Resolved</b> · <s>5-hour limit reached</s>\nThe 5-hour limit reset on ") && !edit.reply_markup &&
  tgCalls("sendMessage").length === 2);
const patch = w.hooks.find((h) => h.method === "PATCH");
check("... on Discord too", patch?.body.embeds[0].title === "Resolved · 5-hour limit reached" && patch.url.includes("/messages/13"));
check("... and only once", w.history.every((h) => h.resolved_at));
await run();
check("... later runs leave them alone", tgCalls("editMessageText").length === 1);

reset();
w.no010 = true;
r = await run();
check("without migration 010: alerts still go out and are recorded, just not replaced",
  r.notifications_sent === 2 && w.history.length === 2 && !("thread" in w.history[0]));
w.limits.window_5h_percent = 100;
await run();
check("... (nothing deleted)", tgCalls("deleteMessage").length === 0 && sends().length === 2);

// ------------------------------------------------------------------ the limits stop coming in
const ago = (ms) => new Date(Date.now() - ms).toISOString();
const stale = (readAgo, syncs) => {
  reset();
  Object.assign(w.limits, { timestamp: ago(readAgo), window_5h_percent: 3, five_hour_resets_at: ago(readAgo - 2 * H) });
  w.syncLog = syncs.map(ago);
};
stale(8 * 24 * H, [100 * 60_000, 50 * 60_000, 3 * 60_000]);
await run();
check("syncing for a while with no limits read for 8 days: one alert that says how to fix it",
  sends().length === 1 && w.hooks.length === 1 && sends()[0].text.includes("Plan limits stopped updating") &&
  sends()[0].text.includes("<b>claude auth login</b>") && sends()[0].text.includes("Desktop"));
await run();
check("... once, not on every run", sends().length === 1 && w.hooks.length === 1);
w.limits.details = { limits: [], checked_at: ago(60_000) };
await run();
check("... and once they are read again the message says so, quietly",
  tgCalls("editMessageText").at(-1)?.body.text.includes("Plan limits are being read again.") && sends().length === 1 && w.history.every((h) => h.resolved_at));
w.limits.details = { limits: [], checked_at: ago(4 * H) };
await run();
check("... stopping again later is a new alert", sends().length === 2);

// Agents from 0.5.2 mark the last reading when Claude refuses their login.
stale(20 * 60_000, [10 * 60_000]);
Object.assign(w.limits, { machine_id: "m1", details: { limits: [], login_error: { at: ago(5 * 60_000) } } });
await run();
check("the agent says its login was refused: the alert comes at once and is sure of the reason",
  sends().length === 1 && sends()[0].text.includes("login saved on <b>Desktop</b> has expired") && !sends()[0].text.includes("Most likely"));
Object.assign(w.limits, { timestamp: ago(10 * H) });
w.syncLog = [ago(100 * 60_000), ago(3 * 60_000)];
await run();
check("... and isn't marked resolved while it lasts", tgCalls("editMessageText").length === 0);
Object.assign(w.limits, { timestamp: ago(60_000), details: { limits: [] } });
await run();
check("... only once there is a new reading", tgCalls("editMessageText").length === 1);
stale(20 * 60_000, []);
Object.assign(w.limits, { machine_id: "gone", details: { limits: [], login_error: { at: ago(0) } } });
await run();
check("... a machine that was deleted: the alert still reads well",
  sends()[0].text.includes("on one of your computers has expired") && !sends()[0].text.includes("Machine"));

stale(14 * H, [20 * 60_000, 3 * 60_000]);
await run();
check("a computer just turned on: no alert yet", sends().length === 0);
stale(14 * H, [100 * 60_000]);
w.machines[0].last_sync_at = ago(100 * 60_000);
await run();
check("a computer that is off: no alert", sends().length === 0);
stale(2 * H, [100 * 60_000, 3 * 60_000]);
await run();
check("a reading from 2 h ago: no alert", sends().length === 0);
stale(8 * 24 * H, [100 * 60_000, 3 * 60_000]);
w.limits.source = null;
await run();
check("limits that never came from Claude (status line only): no alert", sends().length === 0);
stale(8 * 24 * H, [100 * 60_000, 3 * 60_000]);
prefs().notifications.types.rate_limit = false;
await run();
check("plan limit alerts turned off in Settings: no alert", sends().length === 0);

// ------------------------------------------------------------------ webhook set before 0.5.1
reset();
delete prefs().telegram.webhook_version;
await run();
check("a webhook set before 0.5.1 (buttons only) is set again for commands too",
  tgCalls("setWebhook")[0]?.body.allowed_updates.includes("message") && prefs().telegram.webhook_version === 2 && tgCalls("setMyCommands").length === 1);

// ------------------------------------------------------------------ the bot's commands
check("commands parse: /mute@alerts_bot 2h, other bots ignored",
  JSON.stringify(cmds.parseCommand("/mute@alerts_bot 2h", "alerts_bot")) === '{"cmd":"mute","args":"2h"}' &&
  cmds.parseCommand("/status@other_bot", "alerts_bot") === null && cmds.parseCommand("hello", "alerts_bot") === null);
check("mute lengths", cmds.muteHours("") === 24 && cmds.muteHours("2h") === 2 && cmds.muteHours("30m") === 0.5 && cmds.muteHours("1d") === 24 &&
  cmds.muteHours("999d") === 720 && cmds.muteHours("soon") === null);

reset();
const SECRET = prefs().telegram.webhook_secret;
const say = (text, from = 42, chat = from) => hook.onRequestPost({
  request: new Request(`${ORIGIN}/api/telegram-webhook`, {
    method: "POST",
    headers: { "X-Telegram-Bot-Api-Secret-Token": SECRET, "Content-Type": "application/json" },
    body: JSON.stringify({ update_id: 1, message: { message_id: 3, text, from: { id: from }, chat: { id: chat, type: "private" } } }),
  }),
  env,
});
w.summary = [{ date: "2026-12-01", total_cost: 20 }, { date: new Date().toISOString().slice(0, 10), total_cost: 4.5 }];
w.costs = [{ project: "my-project", total_cost: 3 }, { project: "other", total_cost: 1.5 }];
await say("/status");
let out = sends().at(-1);
check("/status: limits, spend, machines and the alert state, with an Open dashboard button",
  out.text.includes("<b>Status</b>") && out.text.includes("5-hour: <b>95%</b>") && out.text.includes("this month: <b>$24.50</b>") &&
  out.text.includes("Desktop · online · 0.5.1") && out.text.includes("Alerts are on.") && out.reply_markup.inline_keyboard[0][0].url === `${ORIGIN}/`);
await say("/limits");
check("/limits: each limit with a bar and its reset", sends().at(-1).text.includes("<code>▓▓▓▓▓▓▓▓▓▓</code>") && sends().at(-1).text.includes("resets"));
await say("/today");
check("/today: spend today and the top projects", sends().at(-1).text.includes("Today: <b>$4.50</b>") && sends().at(-1).text.includes("• my-project: $3.00"));
await say("/mute 2h");
check("/mute 2h: saved, and the reply says until when",
  Math.abs(Date.parse(prefs().telegram.muted_until) - (Date.now() + 2 * H)) < 60_000 && sends().at(-1).text.startsWith("Alerts muted until"));
await say("/status");
check("... /status shows it", sends().at(-1).text.includes("Alerts muted until"));
await say("/unmute");
check("/unmute: cleared", prefs().telegram.muted_until === null && sends().at(-1).text === "Alerts are back on.");
await say("hi");
check("anything else: the help", sends().at(-1).text.startsWith("<b>Claude Telemetry</b>") && sends().at(-1).text.includes("/mute 2h"));
const before = sends().length;
await say("/status", 999);
check("someone else writing to the bot gets no answer", sends().length === before);
r = await hook.onRequestPost({
  request: new Request(`${ORIGIN}/api/telegram-webhook`, { method: "POST", headers: { "X-Telegram-Bot-Api-Secret-Token": "b".repeat(64) }, body: "{}" }),
  env,
});
check("a wrong secret is refused", r.status === 401);

await hook.onRequestPost({
  request: new Request(`${ORIGIN}/api/telegram-webhook`, {
    method: "POST",
    headers: { "X-Telegram-Bot-Api-Secret-Token": SECRET },
    body: JSON.stringify({ update_id: 2, callback_query: { id: "cq1", data: "mute:24", from: { id: 42 }, message: { message_id: 7, chat: { id: 42 } } } }),
  }),
  env,
});
check("the Mute 24 h button mutes for a day", Math.abs(Date.parse(prefs().telegram.muted_until) - (Date.now() + 24 * H)) < 60_000 &&
  tgCalls("answerCallbackQuery").at(-1).body.text === "Muted.");

// ------------------------------------------------------------------ test messages from Settings
const call = async (handler, path, body) => {
  const res = await handler({
    request: new Request(`${ORIGIN}${path}`, {
      method: body ? "POST" : "GET",
      headers: { Authorization: "Bearer good-session", "Content-Type": "application/json" },
      body: body ? JSON.stringify(body) : undefined,
    }),
    env,
  });
  return { status: res.status, data: await res.json() };
};
reset();
r = await call(notifications.onRequestPost, "/api/notifications", { action: "test_webhook", url: "https://discord.com/api/webhooks/1/tok" });
check("webhook test: sent from the server in the real layout",
  r.status === 200 && w.hooks[0].body.embeds[0].title === "Discord alerts are working" && w.hooks[0].body.embeds[0].url === `${ORIGIN}/settings`);
w.hookStatus = 404;
r = await call(notifications.onRequestPost, "/api/notifications", { action: "test_webhook", url: "https://discord.com/api/webhooks/1/tok" });
check("... a refused test says why", r.status === 502 && /deleted/.test(r.data.error));
r = await call(notifications.onRequestPost, "/api/notifications", { action: "test_webhook", url: "http://insecure.example/x" });
check("... http or other junk is refused before sending", r.status === 400);
r = await call(telegram.onRequestPost, "/api/telegram", { action: "test" });
check("Telegram test: the real layout, marked as a test, no mute button",
  r.status === 200 && sends().at(-1).text.startsWith("<b>Telegram alerts are working</b>") &&
  sends().at(-1).reply_markup.inline_keyboard[0].length === 1);
const testRef = sends().length;
await call(telegram.onRequestPost, "/api/telegram", { action: "test" });
check("a second Telegram test replaces the first", tgCalls("deleteMessage").length === 1 && sends().length === testRef + 1);
w.hookStatus = 204;
await call(notifications.onRequestPost, "/api/notifications", { action: "test_webhook", url: "https://discord.com/api/webhooks/1/tok" });
check("... and a second webhook test replaces the first on Discord", w.hooks.some((h) => h.method === "DELETE"));
w.history.push({ user_id: "u1", type: "release_0.5.1", title: "Claude Telemetry 0.5.1 is out", channel: "telegram", sent_at: "2026-12-09T10:00:00Z" });
r = await call(notifications.onRequestGet, "/api/notifications");
check("recent alerts for Settings, without the tests", r.status === 200 && r.data.history[0].title === "Claude Telemetry 0.5.1 is out" &&
  r.data.history.every((h) => h.type !== "test"));

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
