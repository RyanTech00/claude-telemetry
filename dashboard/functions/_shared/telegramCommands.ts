/**
 * The bot's commands: /status, /limits, /today, /mute, /unmute, /help.
 * Only the connected chat gets answers (checked by the webhook).
 */

import { onlineThresholdMinutes } from "../../src/lib/machineStatus";
import { pickLatest, rateLimitView } from "../../src/lib/rateLimits";
import { loadMachines } from "./agentUpdates";
import { agoLabel, dayIn, escapeHtml, money, whenLabel } from "./alertFormat";
import { sb, type SbEnv } from "./supabase";
import type { TelegramConfig } from "./telegramWebhook";

export interface Reply {
  text: string;
  reply_markup?: unknown;
}

/** "/mute@my_bot 2h" → { cmd: "mute", args: "2h" }; null for anything else. */
export function parseCommand(text: string | undefined, botUsername?: string | null): { cmd: string; args: string } | null {
  const m = /^\/([a-z_]{1,32})(?:@([A-Za-z0-9_]{3,64}))?(?:\s+(.*))?$/is.exec((text ?? "").trim());
  if (!m) return null;
  if (m[2] && botUsername && m[2].toLowerCase() !== botUsername.toLowerCase()) return null;
  return { cmd: m[1].toLowerCase(), args: (m[3] ?? "").trim() };
}

const MAX_MUTE_H = 30 * 24;

/** "2h", "90m", "1d", "3" (hours); empty → 24 h. null when unreadable. */
export function muteHours(arg: string): number | null {
  if (!arg) return 24;
  const m = /^(\d{1,4})\s*(m|min|h|d)?$/i.exec(arg.trim());
  if (!m) return null;
  const n = Number(m[1]);
  const unit = (m[2] ?? "h").toLowerCase();
  const h = unit === "d" ? n * 24 : unit === "h" ? n : n / 60;
  return h > 0 ? Math.min(h, MAX_MUTE_H) : null;
}

const LIMIT_COLUMNS = "id,machine_id,timestamp,window_5h_percent,window_1w_percent,source,five_hour_resets_at,seven_day_resets_at,details";

/** The freshest plan limits reading across machines (the same pick as the Limits page). */
export async function latestLimits(env: SbEnv): Promise<Record<string, unknown> | null> {
  let res = await sb(env, `rate_limits?select=${LIMIT_COLUMNS}&order=timestamp.desc&limit=10`);
  if (res.status === 400) res = await sb(env, "rate_limits?select=id,timestamp,window_5h_percent,window_1w_percent&order=timestamp.desc&limit=10");
  if (!res.ok) return null;
  const rows = await res.json();
  return Array.isArray(rows) ? pickLatest(rows as Array<Record<string, unknown>>) : null;
}

async function rpc<T>(env: SbEnv, fn: string, params: Record<string, unknown>): Promise<T[]> {
  const res = await sb(env, `rpc/${fn}`, { method: "POST", body: JSON.stringify(params) });
  if (!res.ok) return [];
  const rows = await res.json();
  return Array.isArray(rows) ? (rows as T[]) : [];
}

/** ▓▓▓▓▓▓▓░░░ */
export function bar(pct: number): string {
  const full = Math.max(0, Math.min(10, Math.round(pct / 10)));
  return "▓".repeat(full) + "░".repeat(10 - full);
}

async function limitLines(env: SbEnv, tz: string, now: Date, detailed: boolean): Promise<string[]> {
  const row = await latestLimits(env);
  const view = row ? rateLimitView(row, now.getTime()) : null;
  if (!view?.updatedAt) return ["No plan limits read yet. They appear once an agent has run."];
  const line = (name: string, pct: number | null, resets: Date | null) => {
    if (pct == null) return `${escapeHtml(name)}: <i>reset since the last reading</i>`;
    const p = Math.floor(pct);
    const note = p >= 100 ? " · limit reached" : p >= 90 ? " · almost at the limit" : "";
    const when = resets ? ` · resets ${escapeHtml(whenLabel(resets, tz, now))}` : "";
    return `${escapeHtml(name)}: <b>${p}%</b>${note}${detailed ? `\n<code>${bar(p)}</code>` : ""}${when}`;
  };
  const lines = [line("5-hour", view.fiveHour, view.fiveHourResetsAt), line("Weekly", view.weekly, view.weeklyResetsAt)];
  if (detailed) {
    for (const l of view.limits) {
      if (l.group !== "weekly" || l.kind === "weekly_all" || !l.label.startsWith("Weekly · ")) continue;
      lines.push(line(`Weekly ${l.label.slice(9)}`, l.percent, l.resetsAt));
    }
  }
  lines.push(`<i>Read ${escapeHtml(agoLabel(view.updatedAt, now))}</i>`);
  if (view.loginExpiredAt) lines.push("Warning: the Claude login has expired: run <code>claude auth login</code> on the computer with the agent.");
  return lines;
}

async function spendLines(env: SbEnv, tz: string, now: Date, detailed: boolean): Promise<string[]> {
  const today = dayIn(now, tz);
  const start = `${today.slice(0, 7)}-01`;
  const [month, projects] = await Promise.all([
    rpc<{ date: string; total_cost: number }>(env, "get_usage_summary", { p_start_date: start, p_end_date: today }),
    detailed ? rpc<{ project: string; total_cost: number }>(env, "get_project_costs", { p_start_date: today, p_end_date: today }) : Promise.resolve([]),
  ]);
  const sum = (rows: Array<{ total_cost: number }>) => rows.reduce((s, r) => s + (Number(r.total_cost) || 0), 0);
  const todayCost = sum(month.filter((r) => String(r.date).slice(0, 10) === today));
  const lines = [`Today: <b>${money(todayCost)}</b> · this month: <b>${money(sum(month))}</b>`];
  if (detailed) {
    const top = projects
      .map((p) => ({ name: p.project, cost: Number(p.total_cost) || 0 }))
      .filter((p) => p.cost > 0)
      .sort((a, b) => b.cost - a.cost)
      .slice(0, 5);
    if (top.length) lines.push("", "<b>Top projects today</b>", ...top.map((p) => `• ${escapeHtml(p.name)}: ${money(p.cost)}`));
    else lines.push("", "No usage synced today yet.");
  }
  return lines;
}

async function machineLines(env: SbEnv, now: Date): Promise<string[]> {
  const machines = (await loadMachines(env)).filter((m) => m.is_active !== false);
  if (!machines.length) return ["No machines yet."];
  return machines.map((m) => {
    const t = m.last_sync_at ? Date.parse(m.last_sync_at) : NaN;
    const online = !Number.isNaN(t) && (now.getTime() - t) / 60000 < onlineThresholdMinutes(null);
    const seen = Number.isNaN(t) ? "never synced" : online ? "online" : `last sync ${agoLabel(new Date(t), now)}`;
    return `${escapeHtml(m.name)} · ${seen}${m.agent_version ? ` · ${escapeHtml(m.agent_version)}` : ""}`;
  });
}

function alertsLine(cfg: TelegramConfig, tz: string, now: Date): string {
  if (!cfg.enabled) return "Alerts are off (turn them on in Settings).";
  const until = cfg.muted_until ? Date.parse(cfg.muted_until) : NaN;
  if (until > now.getTime()) return `Alerts muted until ${escapeHtml(whenLabel(new Date(until), tz, now))}. /unmute`;
  return "Alerts are on.";
}

const openButton = (dashboardUrl: string | null, path: string, label: string) =>
  dashboardUrl ? { reply_markup: { inline_keyboard: [[{ text: label, url: `${dashboardUrl}${path}` }]] } } : {};

export const HELP = [
  "<b>Claude Telemetry</b>",
  "Alerts come here when a plan limit or a project budget reaches 90%, before your plan renews, and when a new version is out.",
  "",
  "/status – limits, spend and machines",
  "/limits – plan limits and when they reset",
  "/today – spend today and this month",
  "/mute 2h – pause alerts (default 24 h)",
  "/unmute – turn alerts back on",
].join("\n");

export interface CommandContext {
  env: SbEnv;
  cfg: TelegramConfig;
  tz: string;
  now: Date;
  dashboardUrl: string | null;
  /** Saves a changed config (mute / unmute). */
  save: (cfg: TelegramConfig) => Promise<boolean>;
}

export async function mute(ctx: CommandContext, hours: number): Promise<Reply> {
  const until = new Date(ctx.now.getTime() + hours * 3_600_000);
  if (!(await ctx.save({ ...ctx.cfg, muted_until: until.toISOString() }))) return { text: "Couldn't save that. Try again in a minute." };
  return {
    text: `Alerts muted until <b>${escapeHtml(whenLabel(until, ctx.tz, ctx.now))}</b>.\nAlerts that still apply then will come after. /unmute to turn them back on now.`,
  };
}

export async function runCommand(ctx: CommandContext, cmd: string, args: string): Promise<Reply> {
  const { env, cfg, tz, now, dashboardUrl } = ctx;
  switch (cmd) {
    case "start":
    case "help":
      return { text: HELP, ...openButton(dashboardUrl, "/", "Open dashboard") };
    case "status": {
      const [limits, spend, machines] = await Promise.all([
        limitLines(env, tz, now, false),
        spendLines(env, tz, now, false),
        machineLines(env, now),
      ]);
      const text = [
        "<b>Status</b>",
        "",
        "<b>Plan limits</b>", ...limits,
        "",
        "<b>Spend</b>", ...spend,
        "",
        "<b>Machines</b>", ...machines,
        "",
        alertsLine(cfg, tz, now),
      ].join("\n");
      return { text, ...openButton(dashboardUrl, "/", "Open dashboard") };
    }
    case "limits":
      return { text: ["<b>Plan limits</b>", "", ...(await limitLines(env, tz, now, true))].join("\n"), ...openButton(dashboardUrl, "/limits", "Open Limits") };
    case "today":
      return { text: ["<b>Spend</b>", "", ...(await spendLines(env, tz, now, true))].join("\n"), ...openButton(dashboardUrl, "/projects", "Open Projects") };
    case "mute": {
      if (/^off$/i.test(args)) return runCommand(ctx, "unmute", "");
      const hours = muteHours(args);
      if (hours == null) return { text: "Say how long: <code>/mute 2h</code>, <code>/mute 30m</code> or <code>/mute 1d</code>." };
      return mute(ctx, hours);
    }
    case "unmute": {
      if (!cfg.muted_until) return { text: "Alerts are already on." };
      if (!(await ctx.save({ ...cfg, muted_until: null }))) return { text: "Couldn't save that. Try again in a minute." };
      return { text: "Alerts are back on." };
    }
    default:
      return { text: `I don't know /${escapeHtml(cmd)}.\n\n${HELP}` };
  }
}
