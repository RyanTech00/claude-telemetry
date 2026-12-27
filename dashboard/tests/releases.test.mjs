// Tests release notices and remote agent updates: the Telegram message, the
// webhook behind its "Update agents now" button, /api/versions, the cron's
// release alert and the webhook setup (real code, fake GitHub/Supabase/Telegram).
// Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-test-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const opts = { format: "esm", platform: "neutral", bundle: true, logLevel: "error" };
const load = async (name, path) => {
  await build({ ...opts, entryPoints: [`${repo}/dashboard/${path}`], outfile: `${outDir}/${name}.mjs` });
  return import(pathToFileURL(`${outDir}/${name}.mjs`).href);
};
const rel = await load("releases", "functions/_shared/releases.ts");
const hook = await load("webhook", "functions/api/telegram-webhook.ts");
const versions = await load("versions", "functions/api/versions.ts");
const cron = await load("cron", "functions/api/cron-check-notifications.ts");
const telegram = await load("telegram", "functions/api/telegram.ts");

const results = [];
const check = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };

// ---------------------------------------------------------------- the message
const FENCE = "```";
const NOTES = [
  "## Highlights",
  "",
  "- **Plan limits from Claude.** The agent reads them from Claude itself.",
  "- **Telegram alerts:** renewal reminders.",
  "- plain bullet <script>alert(1)</script>",
  "",
  "## Upgrade",
  FENCE + "bash",
  "pip install --upgrade cc-telemetry",
  FENCE,
  "See [the docs](https://example.com/docs) and [the readme](./README.md). Run `cc-telemetry sync`.",
  "  - nested & indented",
].join("\n");

const lines = rel.markdownToTelegram(NOTES);
check("notes: headings in bold", lines.includes("<b>Highlights</b>") && lines.includes("<b>Upgrade</b>"));
check("notes: bullets with bold leads", lines.includes("• <b>Plan limits from Claude.</b> The agent reads them from Claude itself."));
check("notes: HTML in the notes is escaped", lines.some((l) => l.includes("&lt;script&gt;alert(1)&lt;/script&gt;")) && !lines.join("").includes("<script>"));
check("notes: code blocks and inline code", lines.includes("<code>pip install --upgrade cc-telemetry</code>") && lines.some((l) => l.includes("<code>cc-telemetry sync</code>")));
check("notes: https links kept, relative links become text",
  lines.some((l) => l.includes('<a href="https://example.com/docs">the docs</a>') && l.includes("the readme") && !l.includes("README.md")));
check("notes: nested bullets indented, & escaped", lines.includes("  • nested &amp; indented"));
check("notes: no runs of blank lines", !lines.some((l, i) => l === "" && lines[i - 1] === ""));
check("highlights: the bold leads, then the plain bullet",
  JSON.stringify(rel.highlights(NOTES)) === JSON.stringify(["Plan limits from Claude", "Telegram alerts", "plain bullet &lt;script&gt;alert(1)&lt;/script&gt;"]));
check("highlights: at most 6", rel.highlights("## Highlights\n" + "- x\n".repeat(10)).length === 6);

const RELEASE = { version: "0.5.0", name: "v0.5.0", url: "https://github.com/o/r/releases/tag/v0.5.0", published_at: null, body: NOTES };
const M = (name, agent_version, is_active = true) => ({ name, agent_version, is_active });
let msg = rel.releaseMessage(RELEASE, "0.4.0", [M("desktop", "0.4.0"), M("laptop", null), M("old-pc", "0.3.9", false), M("<b>work</b>", "0.5.0")]);
const buttons = msg.reply_markup.inline_keyboard.flat();
check("message: title, versions and what's new", msg.text.startsWith("<b>Claude Telemetry 0.5.0 is out</b>") &&
  msg.text.includes("dashboard 0.4.0") && msg.text.includes("<b>What's new</b>\n• Plan limits from Claude\n• Telegram alerts"));
check("message: full notes in an expandable quote", /<blockquote expandable><b>Full release notes<\/b>\n[\s\S]*<\/blockquote>/.test(msg.text));
check("message: update button for the outdated agents only", JSON.stringify(msg.canUpdate) === '["desktop"]' &&
  buttons.some((b) => b.callback_data === "upd:0.5.0" && b.text.includes("Update agents now")) && buttons.some((b) => b.url === RELEASE.url));
check("message: machine names are escaped, inactive machines left out", msg.text.includes("&lt;b&gt;work&lt;/b&gt;") && !msg.text.includes("old-pc"));
msg = rel.releaseMessage(RELEASE, "0.4.0", [M("laptop", null), M("work", "0.5.0")]);
check("message: no button when no agent can update itself", !msg.reply_markup.inline_keyboard.flat().some((b) => b.callback_data) &&
  msg.text.includes("pip install --upgrade cc-telemetry"));
msg = rel.releaseMessage({ ...RELEASE, body: "## Highlights\n" + Array.from({ length: 400 }, (_, i) => `- **Item ${i}** ${"x".repeat(40)}`).join("\n") }, "0.4.0", [M("desktop", "0.4.0")]);
check("message: long notes cut to fit Telegram (4096), tags still closed", msg.text.length <= 4096 && msg.text.includes("…</blockquote>") &&
  msg.text.split("<b>").length === msg.text.split("</b>").length && msg.text.includes("<b>How to update</b>"));

// ---------------------------------------------------------------- fake world
const BOT = "123456:" + "A".repeat(35);
const ORIGIN = "https://app.test";
const RELEASE_JSON = { tag_name: "v0.5.0", name: "v0.5.0", html_url: "https://github.com/o/r/releases/tag/v0.5.0", published_at: "2026-12-03T18:00:00Z", body: NOTES };
let w;
const resetWorld = () => {
  w = {
    release: { ...RELEASE_JSON },
    prefs: [{
      user_id: "u1", project_budgets: {},
      notifications: { webhook_url: null, webhook_enabled: false, types: { project_budget: true, rate_limit: true } },
      telegram: { bot_token: BOT, bot_username: "alerts_bot", chat_id: 42, chat_name: "Me", enabled: true, link_code: null },
    }],
    machines: [
      { id: "m1", name: "desktop", agent_version: "0.4.0", last_sync_at: null, is_active: true },
      { id: "m2", name: "laptop", agent_version: null, last_sync_at: null, is_active: true },
      { id: "m3", name: "old-pc", agent_version: "0.4.0", last_sync_at: null, is_active: false },
      { id: "m4", name: "work", agent_version: "0.5.0", last_sync_at: null, is_active: true },
    ],
    updates: [],
    no009: false,
    history: [],
    tg: [],
    webhooks: {}, // bot token → webhook url
    users: { "good-session": { id: "u1", email: "me@example.com" } },
  };
};
resetWorld();
const tgCalls = (method) => w.tg.filter((c) => c.method === method);

globalThis.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === "string" ? input : input.url);
  const method = init.method ?? "GET";
  const body = init.body ? JSON.parse(init.body) : undefined;
  const json = (d, status = 200) => new Response(JSON.stringify(d), { status });

  if (url.hostname === "api.github.com") {
    w.githubAuth = new Headers(init.headers).get("Authorization");
    if (w.apiLimited) return json({ message: "API rate limit exceeded" }, 403);
    return w.release ? json(w.release) : json({ message: "Not Found" }, 404);
  }
  if (url.hostname === "github.com" && url.pathname.endsWith("/releases.atom")) {
    return w.atom ? new Response(w.atom, { status: 200 }) : new Response("Not Found", { status: 404 });
  }

  if (url.hostname === "api.telegram.org") {
    const [, bot, m] = /^\/bot([^/]+)\/(\w+)$/.exec(url.pathname);
    w.tg.push({ token: bot, method: m, body });
    if (m === "getMe") return json({ ok: true, result: { username: "alerts_bot" } });
    if (m === "getUpdates") return w.webhooks[bot] ? json({ ok: false, error_code: 409, description: "Conflict: can't use getUpdates method while webhook is active" }, 409) : json({ ok: true, result: [] });
    if (m === "getWebhookInfo") return json({ ok: true, result: { url: w.webhooks[bot] ?? "" } });
    if (m === "setWebhook") { w.webhooks[bot] = body.url; return json({ ok: true, result: true }); }
    if (m === "deleteWebhook") { delete w.webhooks[bot]; return json({ ok: true, result: true }); }
    return json({ ok: true, result: { message_id: 1 } });
  }

  if (url.pathname === "/auth/v1/user") {
    const u = w.users[(new Headers(init.headers).get("Authorization") || "").replace("Bearer ", "")];
    return u ? json(u) : json({ msg: "invalid JWT" }, 401);
  }

  const path = url.pathname.replace("/rest/v1/", "");
  const p = url.searchParams;
  if (path === "user_preferences") {
    let rows = w.prefs;
    if (p.get("user_id")) rows = rows.filter((r) => `eq.${r.user_id}` === p.get("user_id"));
    if (p.get("telegram->>webhook_secret")) rows = rows.filter((r) => r.telegram?.webhook_secret && `eq.${r.telegram.webhook_secret}` === p.get("telegram->>webhook_secret"));
    if (method === "PATCH") { rows.forEach((r) => Object.assign(r, body)); return json([]); }
    return json(rows);
  }
  if (path === "app_settings" && method === "POST" && body.key === "telegram_bot") { w.bot = body.value; return new Response(null, { status: 201 }); }
  if (path === "app_settings" && p.get("key") === "eq.telegram_bot" && w.bot) return json([{ value: w.bot }]);
  if (path === "machines") {
    if (w.no009 && p.get("select").includes("agent_version")) return json({ code: "42703", message: "column machines.agent_version does not exist" }, 400);
    return json(w.machines.map((m) => (w.no009 ? { ...m, agent_version: undefined } : m)));
  }
  if (path === "agent_updates") {
    if (w.no009) return json({ code: "PGRST205", message: "Could not find the table 'public.agent_updates'" }, 404);
    if (method === "POST") {
      if (w.updates.some((u) => u.machine_id === body.machine_id && u.target_version === body.target_version && ["pending", "running"].includes(u.status))) {
        return json({ code: "23505" }, 409);
      }
      w.updates.push({ ...body, status: "pending", message: null, requested_at: new Date(Date.now() + w.updates.length).toISOString(), finished_at: null });
      return json(null, 201);
    }
    let rows = [...w.updates];
    if (p.get("status")) rows = rows.filter((u) => ["pending", "running"].includes(u.status));
    if (p.get("target_version")) rows = rows.filter((u) => `eq.${u.target_version}` === p.get("target_version"));
    return json(rows.sort((a, b) => b.requested_at.localeCompare(a.requested_at)));
  }
  if (path === "notification_history") {
    if (method === "POST") { w.history.push(body); return json(null, 201); }
    if (!p.get("type")) return json([]); // replacing earlier messages: covered in notifications.test.mjs
    const type = p.get("type").slice(3);
    const channel = p.get("channel")?.slice(3);
    return json(w.history.filter((h) => h.type === type && (!channel || h.channel === channel)));
  }
  if (path === "rate_limits") return json(p.get("select") === "details" ? [] : [{ window_5h_percent: 10, window_1w_percent: 20 }]);
  if (path === "rpc/apply_retention") return json({ skipped: true });
  if (path === "rpc/get_project_costs") return json([]);
  return json({ code: "PGRST205", message: "not in this fake" }, 404);
};

const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc", CRON_SECRET: "s3cret-0123456789", ALLOWED_EMAILS: "me@example.com" };
const call = async (handler, url, { method = "GET", body, session = "good-session", headers = {}, envOver = {} } = {}) => {
  const h = { ...headers };
  if (session) h.Authorization = `Bearer ${session}`;
  if (body !== undefined) h["Content-Type"] = "application/json";
  const r = await handler({ request: new Request(url, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) }), env: { ...env, ...envOver } });
  const text = await r.text();
  return { status: r.status, text, data: text ? JSON.parse(text) : null };
};

// ---------------------------------------------------------------- webhook setup
let r = await call(telegram.onRequestGet, `${ORIGIN}/api/telegram`);
const cfg = () => w.prefs[0].telegram;
const setCalls = tgCalls("setWebhook");
check("connected chat: webhook set once, for buttons and commands, with a random secret and the command menu",
  r.status === 200 && setCalls.length === 1 && setCalls[0].body.url === `${ORIGIN}/api/telegram-webhook` &&
  JSON.stringify(setCalls[0].body.allowed_updates) === '["callback_query","message"]' && /^[a-f0-9]{64}$/.test(setCalls[0].body.secret_token) &&
  cfg().webhook_secret === setCalls[0].body.secret_token && cfg().webhook_version === 2 &&
  tgCalls("setMyCommands")[0]?.body.commands.some((c) => c.command === "status"));
check("the secret never reaches the browser", !r.text.includes(cfg().webhook_secret) && !r.text.includes(BOT));
await call(telegram.onRequestGet, `${ORIGIN}/api/telegram`);
await call(telegram.onRequestGet, "http://localhost:8788/api/telegram");
await call(telegram.onRequestGet, "https://abc123.app.test/api/telegram");
check("... not set again: same site, local dev (http) or a preview deployment", tgCalls("setWebhook").length === 1);
const SECRET = cfg().webhook_secret;

// ---------------------------------------------------------------- the button
const press = (data, { chat = 42, from = 42, secret = SECRET, msgId = 77 } = {}) =>
  call(hook.onRequestPost, `${ORIGIN}/api/telegram-webhook`, {
    method: "POST", session: null,
    headers: secret == null ? {} : { "X-Telegram-Bot-Api-Secret-Token": secret },
    body: { update_id: 1, callback_query: { id: "cq1", data, from: { id: from }, message: { message_id: msgId, chat: { id: chat } } } },
  });
const answers = () => tgCalls("answerCallbackQuery").map((c) => c.body.text);

w.tg = [];
check("webhook: no secret → 401", (await press("upd:0.5.0", { secret: null })).status === 401);
check("webhook: malformed secret → 401", (await press("upd:0.5.0", { secret: "abc" })).status === 401);
check("webhook: unknown secret → 401", (await press("upd:0.5.0", { secret: "f".repeat(64) })).status === 401);
check("... and nothing sent or asked", w.tg.length === 0 && w.updates.length === 0);

await press("upd:0.5.0", { chat: 99, from: 99 });
await press("upd:0.5.0", { chat: 42, from: 7 });
check("webhook: presses from another chat or person are refused", w.updates.length === 0 && answers().every((a) => a.includes("only takes buttons from its own chat")));
w.tg = [];
await press("upd:0.3.9");
check("webhook: a button for an older release does nothing", w.updates.length === 0 && answers()[0].includes("latest release is 0.5.0"));
w.tg = [];
await press("upd:0.5.0;rm -rf /");
await press("something else");
check("webhook: unknown buttons do nothing", w.updates.length === 0 && answers().every((a) => a === "Unknown button."));

w.tg = [];
r = await press("upd:0.5.0");
const u = w.updates[0];
check("webhook: asks the outdated active agent only (not current, inactive or pre-0.4.0 ones)",
  r.status === 200 && w.updates.length === 1 && u.machine_id === "m1" && u.target_version === "0.5.0");
check("... recorded as from Telegram, by this user, for this message",
  u.requested_via === "telegram" && u.requested_by === "u1" && u.telegram_chat_id === 42 && u.telegram_message_id === 77);
const edit = tgCalls("editMessageReplyMarkup")[0];
check("... the button is removed from the message (release notes link stays)",
  edit && edit.body.message_id === 77 && !edit.body.reply_markup.inline_keyboard.flat().some((b) => b.callback_data) &&
  edit.body.reply_markup.inline_keyboard.flat().some((b) => b.url === RELEASE_JSON.html_url));
const reply = tgCalls("sendMessage")[0]?.body;
check("... and the chat is told what happens, as a reply",
  reply?.chat_id === 42 && reply.reply_parameters?.message_id === 77 && reply.text.includes("Updating desktop to 0.5.0") &&
  reply.text.includes("laptop runs an agent older than 0.4.0"));
// The redeploy hint shows only while the dashboard is behind the release (0.5.0 here).
const dashVersion = JSON.parse(readFileSync(`${repo}/dashboard/package.json`, "utf8")).version;
check("... with a redeploy hint only while the dashboard is behind",
  dashVersion === "0.5.0" ? !reply.text.includes("redeploy") : reply.text.includes("redeploy it for 0.5.0"));
w.tg = [];
await press("upd:0.5.0");
check("webhook: pressing again asks nothing new", w.updates.length === 1 && answers()[0].includes("desktop is already updating") && tgCalls("editMessageReplyMarkup").length === 0);
w.no009 = true; w.tg = [];
r = await press("upd:0.5.0");
check("webhook: database without migration 009 → says so, still 200", r.status === 200 && answers()[0].includes("database needs an update"));
w.no009 = false; w.release = null; w.tg = [];
await press("upd:0.5.0");
check("webhook: GitHub unreachable → asks to try again", w.updates.length === 1 && answers()[0].includes("Couldn't check the latest release"));
w.release = { ...RELEASE_JSON };

// ---------------------------------------------------------------- /api/versions
r = await call(versions.onRequestGet, `${ORIGIN}/api/versions`);
const m1 = r.data.machines.find((m) => m.id === "m1");
check("versions: dashboard, latest release and machines with their update",
  r.status === 200 && r.data.dashboard === JSON.parse(readFileSync(`${repo}/dashboard/package.json`, "utf8")).version && r.data.latest.version === "0.5.0" && r.data.latest.url === RELEASE_JSON.html_url &&
  m1.agent_version === "0.4.0" && m1.update?.status === "pending" && r.data.machines.find((m) => m.id === "m4").update === null &&
  "database" in r.data && !("body" in r.data.latest));
check("versions: POST needs a session", (await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", session: "nope", body: { action: "update_agents" } })).status === 401);
check("versions: POST only for ALLOWED_EMAILS", (await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", body: { action: "update_agents" }, envOver: { ALLOWED_EMAILS: "boss@example.com" } })).status === 403);
check("versions: unknown action → 400", (await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", body: { action: "drop" } })).status === 400);
w.updates = [];
r = await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", body: { action: "update_agents" } });
check("versions: update_agents asks the outdated agents, from the dashboard",
  r.status === 200 && JSON.stringify(r.data.requested) === '["desktop"]' && JSON.stringify(r.data.unsupported) === '["laptop"]' &&
  w.updates.length === 1 && w.updates[0].requested_via === "dashboard" && w.updates[0].telegram_chat_id === null && r.data.message.includes("Updating desktop"));
w.no009 = true;
check("versions: database without 009 → 409", (await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", body: { action: "update_agents" } })).status === 409);
w.no009 = false; w.updates = []; w.tg = [];
r = await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", body: { action: "telegram_preview" } });
const preview = tgCalls("sendMessage")[0]?.body;
check("versions: telegram_preview sends the release message with its button",
  r.status === 200 && preview?.chat_id === 42 && preview.parse_mode === "HTML" && preview.text.includes("<blockquote expandable>") &&
  preview.reply_markup.inline_keyboard.flat().some((b) => b.callback_data === "upd:0.5.0"));
w.release = null;
check("versions: GitHub unreachable → 502, nothing sent", (await call(versions.onRequestPost, `${ORIGIN}/api/versions`, { method: "POST", body: { action: "update_agents" } })).status === 502);
w.release = { ...RELEASE_JSON };

// ---------------------------------------------------------------- cron
const runCron = () => call(cron.onRequestPost, `${ORIGIN}/api/cron-check-notifications`, { method: "POST", session: null, headers: { "X-Cron-Secret": "s3cret-0123456789" } });
const releaseSends = () => tgCalls("sendMessage").filter((c) => c.body.text.includes("is out"));
w.tg = []; w.history = [];
r = await runCron();
check("cron: a new release goes out on Telegram once, with the update button",
  r.status === 200 && releaseSends().length === 1 && releaseSends()[0].body.reply_markup.inline_keyboard.flat().some((b) => b.callback_data === "upd:0.5.0") &&
  w.history.filter((h) => h.type === "release_0.5.0").length === 1);
await runCron();
check("cron: ... and not again on later runs", releaseSends().length === 1);
check("cron: the webhook is already set: not set again", tgCalls("setWebhook").length === 0);
w.tg = []; w.history = []; w.prefs[0].notifications.types.release = false;
await runCron();
check("cron: release notices can be turned off", releaseSends().length === 0);
w.prefs[0].notifications.types.release = true;
w.release = { ...RELEASE_JSON, tag_name: "v0.4.0", name: "v0.4.0" };
w.machines.find((m) => m.id === "m3").agent_version = "0.3.9"; // inactive and behind
await runCron();
check("cron: nothing is behind (inactive machines don't count) → no notice", releaseSends().length === 0);
w.release = null;
check("cron: GitHub unreachable → the other alerts still run", (await runCron()).status === 200);
w.release = { ...RELEASE_JSON };

// ---------------------------------------------------------------- linking a bot again
const NEW_BOT = "654321:" + "B".repeat(35);
w.tg = []; w.webhooks = { [BOT]: `${ORIGIN}/api/telegram-webhook`, [NEW_BOT]: `${ORIGIN}/api/telegram-webhook` };
r = await call(telegram.onRequestPost, `${ORIGIN}/api/telegram`, { method: "POST", body: { action: "connect", token: NEW_BOT } });
check("connect: the new bot is the dashboard's and calls it; the old one stops calling",
  r.status === 200 && r.data.configured === true && !w.webhooks[BOT] && w.webhooks[NEW_BOT] === `${ORIGIN}/api/telegram-webhook` &&
  w.bot.bot_token === NEW_BOT && cfg().bot_token === NEW_BOT && cfg().chat_id === null && !r.text.includes(NEW_BOT) && !r.text.includes(w.bot.webhook_secret));
const OTHER_BOT = "777777:" + "C".repeat(35);
w.webhooks[OTHER_BOT] = "https://someone-else.example/hook";
r = await call(telegram.onRequestPost, `${ORIGIN}/api/telegram`, { method: "POST", body: { action: "connect", token: OTHER_BOT } });
check("connect: a bot with someone else's webhook is left alone", r.status === 400 && w.webhooks[OTHER_BOT] === "https://someone-else.example/hook" && cfg().bot_token === NEW_BOT);

// ---------------------------------------------------------------- GitHub API rate limited → releases feed
const esc = (h) => h.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
w.atom = `<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom">
  <entry><updated>2026-12-09T10:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/RyanTech00/claude-telemetry/releases/tag/v0.6.0-rc.1"/>
    <title>v0.6.0-rc.1</title><content type="html">${esc("<p>rc</p>")}</content></entry>
  <entry><updated>2026-12-08T12:17:39Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/RyanTech00/claude-telemetry/releases/tag/v0.5.0"/>
    <title>v0.5.0 — Native agent &amp; more</title>
    <content type="html">${esc("<h2>Highlights</h2><ul><li><strong>Native agent.</strong> One small binary</li><li>Uses <code>cargo</code> &amp; pip</li></ul><h2>Other</h2><ul><li>ignored</li></ul>")}</content></entry>
</feed>`;
w.apiLimited = true;
let latest = await rel.latestRelease({});
check("latest release: API rate-limited → read from the releases feed, pre-releases skipped",
  latest?.version === "0.5.0" && latest.name === "v0.5.0 — Native agent & more" &&
  latest.url === "https://github.com/RyanTech00/claude-telemetry/releases/tag/v0.5.0" && latest.published_at === "2026-12-08T12:17:39Z");
check("... with the notes kept as headings and list items for Telegram",
  JSON.stringify(rel.highlights(latest.body)) === JSON.stringify(["Native agent", "Uses <code>cargo</code> &amp; pip"]));
w.atom = null;
check("latest release: API and feed both down → null", (await rel.latestRelease({})) === null);
w.apiLimited = false;
await rel.latestRelease({ GITHUB_TOKEN: " ghp_test " });
check("latest release: an optional GITHUB_TOKEN is sent to the API", w.githubAuth === "Bearer ghp_test");
await rel.latestRelease({});
check("... and nothing is sent without one", w.githubAuth === null);

// ---------------------------------------------------------------- one version everywhere
// From 0.5.0 the release is the native agent (agent-rs); agent/ is the old Python
// agent, kept for 0.4.x fixes only, so it has its own version.
const dash = JSON.parse(readFileSync(`${repo}/dashboard/package.json`, "utf8")).version;
const crate = /^version\s*=\s*"([^"]+)"/m.exec(readFileSync(`${repo}/agent-rs/Cargo.toml`, "utf8"))[1];
const py = /^version\s*=\s*"([^"]+)"/m.exec(readFileSync(`${repo}/agent/pyproject.toml`, "utf8"))[1];
const init = /__version__\s*=\s*"([^"]+)"/.exec(readFileSync(`${repo}/agent/claude_telemetry/__init__.py`, "utf8"))[1];
check(`dashboard and native agent share one version (${dash})`, dash === crate);
check(`the Python agent's package and code agree (${py})`, py === init);

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
