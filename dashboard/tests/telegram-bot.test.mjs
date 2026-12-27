// Tests the dashboard's one Telegram bot shared by several accounts: setting it
// up, connecting a chat, and that codes, alerts and answers only reach the
// account they are for (real code, fake Supabase/Telegram). Run with npm test.
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";

const slash = (p) => p.split("\\").join("/");
const repo = slash(join(dirname(fileURLToPath(import.meta.url)), "..", ".."));
const outDir = slash(mkdtempSync(join(tmpdir(), "cct-bot-")));
const { build } = createRequire(`${repo}/dashboard/package.json`)("esbuild");
const load = async (name, path) => {
  await build({ format: "esm", platform: "neutral", bundle: true, logLevel: "error", entryPoints: [`${repo}/dashboard/${path}`], outfile: `${outDir}/${name}.mjs` });
  return import(pathToFileURL(`${outDir}/${name}.mjs`).href);
};
const setup = await load("setup", "functions/api/telegram.ts");
const hook = await load("hook", "functions/api/telegram-webhook.ts");
const login = await load("login", "functions/api/auth/telegram.ts");
const cron = await load("cron", "functions/api/cron-check-notifications.ts");
const prefsApi = await load("prefs", "functions/api/preferences.ts");

const results = [];
const check = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };

const ORIGIN = "https://dash.test";
const token = (n) => `${n}:` + "A".repeat(35);
const BOT = token(111111), OWN = token(222222), NEW = token(333333);
const H = 3_600_000;
const env = { SUPABASE_URL: "https://sb.test", SUPABASE_SERVICE_KEY: "svc", ALLOWED_EMAILS: "owner@x.com" };
const types = { project_budget: true, rate_limit: true, subscription: false, release: false, limits_stopped: false };

let w;
const person = (id, telegram = null) => ({ user_id: id, project_budgets: {}, notifications: { webhook_enabled: false, webhook_url: null, types }, telegram });
const reset = (prefs = [person("owner"), person("ana"), person("rui")]) => {
  w = { prefs, settings: new Map([["allowed_email:ana@x.com", {}], ["allowed_email:rui@x.com", {}]]), tg: [], hooks: {}, history: [], limit: 95, down: false, foreign: null };
};
const row = (id) => w.prefs.find((p) => p.user_id === id).telegram;
const bot = () => w.settings.get("telegram_bot");
const sent = () => w.tg.filter((c) => c.m === "sendMessage");

globalThis.fetch = async (input, init = {}) => {
  const url = new URL(typeof input === "string" ? input : input.url);
  const method = init.method ?? "GET";
  const body = init.body ? JSON.parse(init.body) : undefined;
  const json = (d, status = 200) => new Response(JSON.stringify(d), { status });
  if (url.hostname === "api.github.com" || url.hostname === "github.com") return json({}, 404);
  if (url.hostname === "api.telegram.org") {
    const [, tok, m] = /^\/bot([^/]+)\/(\w+)$/.exec(url.pathname);
    w.tg.push({ tok, m, body });
    if (m === "getMe") return json({ ok: true, result: { username: `bot${tok.slice(0, 6)}` } });
    if (m === "getWebhookInfo") return json({ ok: true, result: { url: w.hooks[tok] ?? "" } });
    if (m === "setWebhook") w.hooks[tok] = body.url;
    if (m === "deleteWebhook") delete w.hooks[tok];
    if (m === "getUpdates") return json({ ok: true, result: w.updates ?? [] });
    return json({ ok: true, result: { message_id: w.tg.length } });
  }
  if (url.pathname === "/auth/v1/user") {
    const id = (new Headers(init.headers).get("Authorization") || "").slice(7);
    return w.prefs.some((p) => p.user_id === id) ? json({ id, email: `${id}@x.com` }) : json({}, 401);
  }
  if (url.pathname === "/auth/v1/admin/users") return json({ users: w.prefs.map((p) => ({ id: p.user_id, email: `${p.user_id}@x.com` })) });
  if (url.pathname === "/auth/v1/admin/generate_link") return json({ hashed_token: "h-" + body.email });
  if (url.pathname === "/auth/v1/verify") return json({ access_token: "session of " + body.token_hash.slice(2), refresh_token: "r" });
  const path = url.pathname.replace("/rest/v1/", ""), q = url.searchParams;
  if (path === "app_settings") {
    if (w.down) return json({}, 500);
    if (method === "POST") { w.settings.set(body.key, body.value); return new Response(null, { status: 201 }); }
    const k = q.get("key").slice(3);
    const hit = w.settings.has(k) ? [{ key: k, value: w.settings.get(k) }] : [];
    if (method === "DELETE") { w.settings.delete(k); return new Response(null, { status: 204 }); }
    return json(hit);
  }
  if (path === "user_preferences") {
    const at = (p, k) => k.split(/->>?/).reduce((v, part) => v?.[part], p);
    const rows = w.prefs.filter((p) => [...q].every(([k, v]) => ["select", "limit"].includes(k) || String(at(p, k)) === v.slice(3)));
    if (method === "PATCH") { rows.forEach((p) => Object.assign(p, structuredClone(body))); return json(rows); }
    return json(structuredClone(rows));
  }
  if (path === "rate_limits") return json([{ id: 1, timestamp: new Date(Date.now() - 60_000).toISOString(), window_5h_percent: w.limit, window_1w_percent: 10, source: "claude", five_hour_resets_at: new Date(Date.now() + H).toISOString(), seven_day_resets_at: new Date(Date.now() + 50 * H).toISOString(), details: { limits: [] } }]);
  if (path === "notification_history") {
    if (method === "POST") { w.history.push(body); return json(null, 201); }
    if (!q.get("type")) return json([]);
    return json(w.history.filter((h) => `eq.${h.type}` === q.get("type") && `eq.${h.user_id}` === q.get("user_id") && `eq.${h.channel}` === q.get("channel")));
  }
  return json([]);
};

const ask = async (mod, path, who, body, origin = ORIGIN) => {
  const res = await mod[body ? "onRequestPost" : "onRequestGet"]({ env, request: new Request(origin + path, { method: body ? "POST" : "GET", headers: { Authorization: `Bearer ${who}` }, body: body && JSON.stringify(body) }) });
  const text = await res.text();
  return { status: res.status, text, data: JSON.parse(text) };
};
const tele = (who, body, origin) => ask(setup, "/api/telegram", who, body, origin);
const post = async (update, secret = bot().webhook_secret) =>
  (await hook.onRequestPost({ env, request: new Request(`${ORIGIN}/api/telegram-webhook`, { method: "POST", headers: { "X-Telegram-Bot-Api-Secret-Token": secret }, body: JSON.stringify(update) }) })).status;
const say = (text, chat, { from = chat, type = "private" } = {}) => post({ update_id: 1, message: { message_id: 5, text, from: { id: from }, chat: { id: chat, type, first_name: "P" + chat } } });
const code = (r) => new URL(r.data.link).searchParams.get("start");

// ------------------------------------------------------------ the owner sets it up
reset();
let r = await tele("ana");
check("no bot yet: someone added is told to wait, and can't manage it", r.data.configured === false && r.data.can_manage === false && r.data.connected === false);
check("... nor connect", (await tele("ana", { action: "link" })).status === 409);
check("only an owner sets up the bot", (await tele("ana", { action: "connect", token: BOT })).status === 403 && !bot());
w.hooks[BOT] = "https://someone-else.example/hook";
check("a bot that works for something else is left alone", (await tele("owner", { action: "connect", token: BOT })).status === 400 && !bot());
w.hooks = {};
r = await tele("owner", { action: "connect", token: BOT });
check("the owner's token makes the dashboard's bot, which calls the dashboard", r.status === 200 && bot().bot_token === BOT && w.hooks[BOT] === `${ORIGIN}/api/telegram-webhook` && r.data.link.startsWith("https://t.me/bot111111?start="));
check("the token and the webhook's secret never reach a browser", !r.text.includes(BOT) && !r.text.includes(bot().webhook_secret) && !(await tele("ana")).text.includes(BOT) && !(await ask(prefsApi, "/api/preferences", "owner")).text.includes(BOT));

// ------------------------------------------------------------ each account connects its chat
const ownerCode = code(r);
await say(`/start ${ownerCode}`, 10);
check("Start connects the owner's chat", row("owner").chat_id === 10 && row("owner").enabled && row("owner").link_code === null && sent().at(-1).body.chat_id === 10);
check("... the owner's row keeps the token, for agents before 0.6", row("owner").bot_token === BOT);
r = await tele("ana", { action: "link" });
check("the others need no token: a button gives them their link", r.status === 200 && r.data.bot_username === "bot111111" && /^[a-f0-9]{18}$/.test(code(r)));
check("... the same one while it is open", code(await tele("ana", { action: "link" })) === code(r));
const before = sent().length;
await say(`/start ${"0".repeat(18)}`, 20);
await say(`/start ${ownerCode}`, 20);
await say("/start", 20);
await say("/status", 20);
check("a wrong or used code connects nothing, and a stranger gets no answer", row("ana").chat_id === null && row("owner").chat_id === 10 && sent().length === before);
await say(`/start ${code(r)}`, -500, { from: 20, type: "group" });
check("nor in a group", row("ana").chat_id === null);
await say(`/start ${code(r)}`, 20);
check("Ana's link connects Ana's chat", row("ana").chat_id === 20 && row("ana").enabled && row("owner").chat_id === 10);
check("... and her row has no token or webhook secret in it", !JSON.stringify(row("ana")).includes(BOT) && !("webhook_secret" in row("ana")) && !("shared" in row("ana")));
r = await tele("rui", { action: "link" });
row("rui").link_until = new Date(Date.now() - 1000).toISOString();
await say(`/start ${code(r)}`, 30);
check("an old link doesn't connect", row("rui").chat_id === null);
check("... and asking again gives a new one", code(await tele("rui", { action: "link" })) !== code(r));

// ------------------------------------------------------------ sign-in codes
const signIn = async (email, extra) => ask(login, "/api/auth/telegram", "", { email, ...extra });
w.tg = [];
r = await signIn("ana@x.com", { action: "send" });
check("a sign-in code goes only to the chat of the account that asked", r.status === 200 && sent().length === 1 && sent()[0].body.chat_id === 20 && sent()[0].tok === BOT);
check("... and says which account it is for", sent()[0].body.text.includes("for ana@x.com"));
const six = /<code>(\d{6})<\/code>/.exec(sent()[0].body.text)[1];
check("... her row still has no token after it", !JSON.stringify(row("ana")).includes(BOT) && row("ana").login.attempts === 0);
check("another account can't use it", (await signIn("owner@x.com", { action: "verify", code: six })).status === 400);
check("a wrong code is counted", (await signIn("ana@x.com", { action: "verify", code: six === "000000" ? "111111" : "000000" })).status === 401 && row("ana").login.attempts === 1);
r = await signIn("ana@x.com", { action: "verify", code: six });
check("the right one signs that account in, once", r.data.access_token === "session of ana@x.com" && (await signIn("ana@x.com", { action: "verify", code: six })).status === 400 && !JSON.stringify(row("ana")).includes(BOT));
check("an account without a chat is sent to the email link", (await signIn("rui@x.com", { action: "send" })).status === 404);
check("someone who isn't allowed gets nothing", (await signIn("eve@x.com", { action: "send" })).status === 403);

// ------------------------------------------------------------ commands and alerts
w.tg = [];
await say("/mute 2h", 20);
check("/mute from Ana mutes only Ana", row("ana").muted_until && !row("owner").muted_until && sent().every((c) => c.body.chat_id === 20));
const run = () => cron.runChecks(env, ORIGIN);
w.tg = []; await run();
check("alerts: the owner gets theirs, Ana's are muted", sent().length === 1 && sent()[0].body.chat_id === 10 && sent()[0].tok === BOT);
await say("/unmute", 20);
w.tg = []; await run();
check("... and unmuted she gets hers, in her chat", sent().length === 1 && sent()[0].body.chat_id === 20 && !JSON.stringify(row("ana")).includes(BOT));
check("a press on a button from another chat does nothing", (await post({ update_id: 2, callback_query: { id: "c", data: "mute:24", from: { id: 99 }, message: { message_id: 1, chat: { id: 20 } } } })) === 200 && !row("ana").muted_until);
check("a call without the secret is refused", (await post({ update_id: 3 }, "b".repeat(64))) === 401);

// ------------------------------------------------------------ two accounts, one person
r = await tele("rui", { action: "link" });
await say(`/start ${code(r)}`, 20);
check("a second account in the same chat: connected, without repeating the alerts", row("rui").chat_id === 20 && row("rui").enabled === false && /another account/.test(row("rui").last_error.message));
w.tg = []; w.history = []; await run();
check("... one alert in that chat, not two", sent().filter((c) => c.body.chat_id === 20).length === 1);
w.tg = [];
await signIn("rui@x.com", { action: "send" });
check("... its codes do come, with its name", sent().length === 1 && sent()[0].body.chat_id === 20 && sent()[0].body.text.includes("rui@x.com"));
await say("/mute 1h", 20);
check("... muting holds for the whole chat", row("ana").muted_until && row("rui").muted_until === row("ana").muted_until && row("rui").enabled === false);

// ------------------------------------------------------------ leaving and changing the bot
await tele("ana", { action: "disconnect" });
check("disconnecting forgets one chat; the bot and the others stay", row("ana") === null && bot() && w.hooks[BOT] && row("owner").chat_id === 10);
check("someone added can't remove the bot", (await tele("rui", { action: "remove_bot" })).status === 403 && bot());
r = await tele("owner", { action: "connect", token: NEW });
await say(`/start ${code(r)}`, 10);
r = await tele("rui");
check("another bot: the old one stops calling, and the others connect again", !w.hooks[BOT] && row("owner").chat_id === 10 && r.data.connected === false && r.data.configured && r.data.shared_bot_username === "bot333333");
check("... nothing is sent to a chat of the old bot", (await signIn("rui@x.com", { action: "send" })).status === 404);
await tele("owner", { action: "remove_bot" });
r = await tele("owner");
check("removing the bot: gone for everybody, and it doesn't come back by itself", !bot() && !w.hooks[NEW] && r.data.configured === false && r.data.connected === false);

// ------------------------------------------------------------ from before 0.6
const legacy = (tok, chat, secret) => ({ bot_token: tok, bot_username: "old", chat_id: chat, chat_name: "Me", enabled: true, link_code: null, webhook_secret: secret, webhook_url: `${ORIGIN}/api/telegram-webhook`, webhook_version: 2 });
const S1 = "1".repeat(64), S2 = "2".repeat(64);
reset([person("owner", legacy(BOT, 10, S1)), person("ana", legacy(OWN, 20, S2)), person("rui")]);
w.down = true;
await tele("owner");
w.down = false;
check("the database can't say: nothing is changed", !bot());
r = await tele("rui");
check("the owner's bot becomes the dashboard's, whoever opens Settings first", bot().bot_token === BOT && bot().webhook_secret === S1 && r.data.configured && !w.tg.some((c) => c.m === "setWebhook"));
r = await tele("owner");
check("... the owner stays connected and has nothing to do", r.data.connected && r.data.own_bot === false && row("owner").chat_id === 10);
r = await tele("ana");
check("an account with a bot of its own keeps it, and is offered the shared one", r.data.connected && r.data.own_bot && r.data.shared_bot_username === "old");
w.tg = []; await run();
check("... its alerts still come from its own bot", sent().find((c) => c.body.chat_id === 20)?.tok === OWN && sent().find((c) => c.body.chat_id === 10)?.tok === BOT);
w.tg = [];
await post({ update_id: 1, message: { message_id: 5, text: "/help", from: { id: 20 }, chat: { id: 20, type: "private" } } }, S2);
check("... and its commands still work", sent().length === 1 && sent()[0].tok === OWN);
w.hooks[OWN] = `${ORIGIN}/api/telegram-webhook`;
r = await tele("ana", { action: "link" });
await say(`/start ${code(r)}`, 20);
check("moving to the shared bot: its own stops calling and its token is forgotten", !w.hooks[OWN] && row("ana").chat_id === 20 && !JSON.stringify(row("ana")).includes(OWN));

// ------------------------------------------------------------ local dev, without a webhook
reset();
const LOCAL = "http://localhost:8788";
r = await tele("owner", { action: "connect", token: BOT }, LOCAL);
w.updates = [{ update_id: 9, message: { text: `/start ${code(r)}`, chat: { id: 10, type: "private", first_name: "Me" } } }];
r = await tele("owner", { action: "verify" }, LOCAL);
check("without https the page asks for the messages itself", r.data.connected && row("owner").chat_id === 10 && !w.tg.some((c) => c.m === "setWebhook"));

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
