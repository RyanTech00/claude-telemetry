/**
 * What each alert says, from the data the checks read. No I/O here.
 *
 * Every alert has a type that names exactly one event, and each goes out once
 * per channel. Its thread (the type without the level or reminder) groups the
 * alerts that replace each other in the chat, and `resolve` says when and how
 * the message is marked as over:
 *   rate_limit_<window>_<reset>_<90|100>  once per limit window and level
 *   project_budget_<project>_<YYYY-MM>_<90|100>  once per project, month and level
 *   subscription_renews_<date>_<3d|1d>  once per renewal and reminder
 *   subscription_problem_<day>          once a day while it lasts
 *   limits_stopped_<last reading>       once each time the readings stop
 *   release_<version>                   once per release
 */

import type { RateLimitView } from "../../src/lib/rateLimits";
import { planRenewal, subscriptionProblem, untilLabel, type Subscription } from "../../src/lib/subscription";
import { agoLabel, dateTimeLabel, dayIn, money, whenLabel, type Alert } from "./alertFormat";

/**
 * Claude sometimes gives free limit resets. Whether you have one is only shown
 * to Claude's own apps, so the alert reminds you to check instead of saying so.
 */
export const RESET_TIP =
  "Claude sometimes gives free limit resets. If you have one, the Claude app shows it under **Settings → Usage**, ready to use.";

const WARN = 90;

interface Window {
  key: string;
  name: string;
  percent: number | null;
  resetsAt: Date | null;
}

/** 5-hour, weekly and per-model weekly limits at 90% or more. */
export function limitAlerts(view: RateLimitView, tz: string, now = new Date()): Alert[] {
  if (!view.updatedAt) return [];
  const windows: Window[] = [
    { key: "5h", name: "5-hour limit", percent: view.fiveHour, resetsAt: view.fiveHourResetsAt },
    { key: "1w", name: "Weekly limit", percent: view.weekly, resetsAt: view.weeklyResetsAt },
    ...view.limits
      .filter((l) => l.group === "weekly" && l.kind !== "weekly_all" && l.label.startsWith("Weekly · "))
      .map((l) => ({
        key: `1w_${l.label.slice(9).toLowerCase().replace(/[^a-z0-9]+/g, "-")}`,
        name: `Weekly ${l.label.slice(9)} limit`,
        percent: l.percent,
        resetsAt: l.resetsAt,
      })),
  ];

  const alerts: Alert[] = [];
  for (const w of windows) {
    if (w.percent == null || w.percent < WARN) continue;
    const full = w.percent >= 100;
    const pct = Math.floor(w.percent);
    // Without a reset time (status line readings) the window is the reading's day.
    const windowId = w.resetsAt ? w.resetsAt.toISOString().slice(0, 16) : dayIn(view.updatedAt, tz);
    const resets = w.resetsAt ? whenLabel(w.resetsAt, tz, now) : null;
    alerts.push({
      type: `rate_limit_${w.key}_${windowId}_${full ? 100 : WARN}`,
      level: full ? "critical" : "warning",
      title: full ? `${w.name} reached` : `${w.name} at ${pct}%`,
      text: full
        ? `You've used all of your ${w.name.toLowerCase()}.${resets ? ` It resets **${resets}**.` : ""}`
        : `You've used **${pct}%** of your ${w.name.toLowerCase()}.${resets ? ` It resets **${resets}**.` : ""}`,
      fields: [
        { name: "Used", value: `${pct}%` },
        ...(resets ? [{ name: "Resets", value: resets }] : []),
        { name: "Read", value: agoLabel(view.updatedAt, now) },
      ],
      tip: RESET_TIP,
      link: { path: "/limits", label: "Open Limits" },
      mutable: true,
      thread: `rate_limit_${w.key}_${windowId}`,
      ...(w.resetsAt ? { resolve: { at: w.resetsAt, text: `The ${w.name.toLowerCase()} reset on ${dateTimeLabel(w.resetsAt, tz)}.` } } : {}),
    });
  }
  return alerts;
}

/** No reading for this long, with a machine that keeps syncing: something is wrong. */
export const LIMITS_STALE_MS = 3 * 3_600_000;
export const LIMITS_STOPPED_THREAD = "limits_stopped";
export const LIMITS_BACK_TEXT = "Plan limits are being read again.";

export interface LimitsStopped {
  lastReading: Date;
  /** The machines that can't read them (may be empty when the name isn't known). */
  machines: string[];
  /** The agent said so (0.5.2); otherwise it is only the likely reason. */
  loginExpired: boolean;
}

/**
 * The agents sync but no longer get the plan limits from Claude. Almost always
 * the login Claude Code saved on that computer has expired or was signed out;
 * the desktop app has its own login, so it keeps working and hides it.
 */
export function limitsStoppedAlert({ lastReading, machines, loginExpired }: LimitsStopped, tz: string, now = new Date()): Alert {
  const where = machines.length === 1 ? `**${machines[0]}**` : machines.length ? "your computers" : "one of your computers";
  return {
    type: `limits_stopped_${lastReading.toISOString().slice(0, 16)}`,
    level: "warning",
    title: "Plan limits stopped updating",
    text: loginExpired
      ? `The Claude Code login saved on ${where} has expired, so the agent can't read your plan limits. ` +
        "Run **claude auth login** in a terminal on that computer, with the account you use in the Claude app."
      : `The agent on ${where} is running but can't read your plan limits from Claude. ` +
        "Most likely the Claude Code login saved there has expired: run **claude auth login** in a terminal on that computer, " +
        "with the account you use in the Claude app.",
    fields: [
      { name: "Last reading", value: `${dateTimeLabel(lastReading, tz)} (${agoLabel(lastReading, now)})` },
      ...(machines.length ? [{ name: machines.length === 1 ? "Machine" : "Machines", value: machines.join(", ") }] : []),
    ],
    tip:
      "Until then, alerts about your plan limits can't be sent." +
      (loginExpired ? "" : " If it isn't the login, **cc-telemetry doctor** shows the reason."),
    link: { path: "/limits", label: "Open Limits" },
    mutable: true,
    thread: LIMITS_STOPPED_THREAD,
  };
}

export interface MonthSpend {
  project: string;
  cost: number;
}

/** Projects at 90% or more of their monthly budget, this calendar month (in the user's zone). */
export function budgetAlerts(spend: MonthSpend[], budgets: Record<string, number>, tz: string, now = new Date()): Alert[] {
  const today = dayIn(now, tz);
  const [y, m, d] = today.split("-").map(Number);
  const daysInMonth = new Date(Date.UTC(y, m, 0)).getUTCDate();
  const daysLeft = daysInMonth - d;
  const month = today.slice(0, 7);
  const monthName = new Date(Date.UTC(y, m - 1, 15)).toLocaleDateString("en-GB", { month: "long", timeZone: "UTC" });

  const alerts: Alert[] = [];
  for (const { project, cost } of spend) {
    const budget = Number(budgets[project]);
    if (!(budget > 0) || cost < budget * (WARN / 100)) continue;
    const pct = Math.floor((cost / budget) * 100);
    const over = cost >= budget;
    const pace = d > 0 ? (cost / d) * daysInMonth : cost;
    const left = daysLeft === 0 ? "today is the last day" : `${daysLeft} day${daysLeft === 1 ? "" : "s"} to go`;
    alerts.push({
      type: `project_budget_${project}_${month}_${over ? 100 : WARN}`,
      level: over ? "critical" : "warning",
      title: over ? `${project} is over budget` : `${project} at ${pct}% of its budget`,
      text: `**${project}** has spent **${money(cost)}** of its **${money(budget)}** budget for ${monthName}, with ${left}.`,
      fields: [
        { name: "Spent", value: `${money(cost)} (${pct}%)` },
        { name: "Budget", value: money(budget) },
        ...(daysLeft > 0 ? [{ name: "At this pace", value: `${money(pace)} by month end` }] : []),
      ],
      link: { path: "/projects", label: "Open Projects" },
      mutable: true,
      thread: `project_budget_${project}_${month}`,
      // Midnight UTC on the 1st: close enough to the user's own midnight for "the month is over".
      resolve: { at: new Date(Date.UTC(y, m, 1)), text: `${monthName} is over: the budget starts again for the new month.` },
    });
  }
  return alerts;
}

/** Renewal reminders (3 days and 1 day before) and plan problems. */
export function subscriptionAlerts(sub: Subscription, tz: string, now = new Date(), day: unknown = null): Alert[] {
  const plan = sub.plan ?? "Claude";
  const problem = subscriptionProblem(sub);
  if (problem) {
    return [{
      type: `subscription_problem_${dayIn(now, tz)}`,
      level: "critical",
      title: "Your Claude plan needs attention",
      text: `Your **${plan}** plan: ${problem} Claude may stop working until it's fixed on claude.ai.`,
      fields: [
        { name: "Plan", value: plan },
        { name: "Status", value: sub.status ?? "unknown" },
      ],
      link: { path: "https://claude.ai/settings/billing", label: "Open billing on claude.ai" },
      mutable: true,
      // Today's reminder replaces yesterday's.
      thread: "subscription_problem",
    }];
  }

  const next = planRenewal(sub, day, now);
  if (!next) return [];
  const renewal = next.at;
  const guess = next.estimated ? " (estimated)" : "";
  const hours = (renewal.getTime() - now.getTime()) / 3_600_000;
  if (hours > 72) return [];
  const which = hours <= 24 ? "1d" : "3d";
  const on = whenLabel(renewal, tz, now).replace(/ \d\d:\d\d( UTC)?$/, "");
  return [{
    type: `subscription_renews_${renewal.toISOString().slice(0, 10)}_${which}`,
    level: "info",
    title: `Your ${plan} plan renews ${untilLabel(renewal, now)}`,
    text:
      `Your **${plan}** plan renews **${on}**${guess}. ` +
      "If you don't want it to, cancel on claude.ai before then; the plan then ends that day.",
    fields: [
      { name: "Plan", value: plan },
      { name: "Renews", value: `${on}${guess}` },
    ],
    link: { path: "https://claude.ai/settings/billing", label: "Manage on claude.ai" },
    mutable: true,
    // The day-before reminder replaces the 3-day one.
    thread: `subscription_renews_${renewal.toISOString().slice(0, 10)}`,
    resolve: { at: renewal, text: `The renewal date has passed (${on}${next.estimated ? ", estimated" : ""}).` },
  }];
}

/** What every "Send test" sends: a real alert's layout, marked as a test. */
export function testAlert(channel: string, tz: string, now = new Date()): Alert {
  const resets = whenLabel(new Date(now.getTime() + 2 * 86_400_000), tz, now);
  return {
    type: "test",
    level: "test",
    title: `${channel} alerts are working`,
    text: `This is a test from Claude Telemetry. Real alerts look like this one, for example when the **weekly limit** reaches 90%.`,
    fields: [
      { name: "Example", value: "Weekly limit at 92%" },
      { name: "Resets", value: resets },
    ],
    link: { path: "/settings", label: "Open Settings" },
    // Each test replaces the last one.
    thread: "test",
  };
}
