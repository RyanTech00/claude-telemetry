// Tests how the dashboard reads plan limits that the agent keeps confirming
// (details.checked_at) and picks the freshest reading. Run with npm test.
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
const opts = { format: "esm", platform: "neutral", bundle: true, logLevel: "error", mainFields: ["module", "main"] };
await build({ ...opts, entryPoints: [`${repo}/dashboard/src/lib/rateLimits.ts`], outfile: `${outDir}/rateLimits.mjs` });
await build({
  ...opts,
  entryPoints: [`${repo}/dashboard/src/hooks/useLatestRateLimit.ts`],
  outfile: `${outDir}/hook.mjs`,
  // The hook's pure helpers need neither React nor the network: stub both.
  plugins: [{
    name: "stub-api",
    setup(b) {
      b.onResolve({ filter: /lib\/api$/ }, () => ({ path: "api", namespace: "stub" }));
      b.onResolve({ filter: /^react$/ }, () => ({ path: "react", namespace: "stub" }));
      b.onLoad({ filter: /^api$/, namespace: "stub" }, () => ({ contents: "export const fetchRateLimits = () => Promise.resolve([]);", loader: "js" }));
      b.onLoad({ filter: /^react$/, namespace: "stub" }, () => ({ contents: "const no = () => { throw new Error('no React here'); }; export const useEffect = no, useMemo = no, useRef = no, useState = no;", loader: "js" }));
    },
  }],
});
const rl = await import(pathToFileURL(`${outDir}/rateLimits.mjs`).href);
const hook = await import(pathToFileURL(`${outDir}/hook.mjs`).href);

const results = [];
const check = (name, cond) => { assert.ok(cond, name); results.push("ok  " + name); };
const T = (s) => Date.parse(s);

const row = (over = {}) => ({
  id: 1, machine_id: "m1", timestamp: "2026-12-04T10:00:00+00:00",
  window_5h_percent: 12, window_1w_percent: 40, source: null,
  five_hour_resets_at: null, seven_day_resets_at: null, details: {},
  ...over,
});

// --- when a reading was last known to be right
check("no checked_at: when it was taken", rl.readingTime(row()) === T("2026-12-04T10:00:00Z"));
check("checked later: that time", rl.readingTime(row({ details: { checked_at: "2026-12-04T10:45:00+00:00" } })) === T("2026-12-04T10:45:00Z"));
check("checked_at older than the row is ignored", rl.readingTime(row({ details: { checked_at: "2026-12-04T09:00:00+00:00" } })) === T("2026-12-04T10:00:00Z"));
check("garbage checked_at is ignored", rl.readingTime(row({ details: { checked_at: "soon" } })) === T("2026-12-04T10:00:00Z") &&
  rl.readingTime(row({ details: null })) === T("2026-12-04T10:00:00Z"));
check("no timestamp: nothing", rl.readingTime(row({ timestamp: null })) === null && rl.readingTime(undefined) === null);

// --- the view uses it
const checked = row({ details: { checked_at: "2026-12-04T14:50:00+00:00" } });
check("updated shows the last check", rl.rateLimitView(checked, T("2026-12-04T15:00:00Z")).updatedAt.getTime() === T("2026-12-04T14:50:00Z"));
// A status-line reading (no reset times) counts for 5 hours from when it was last confirmed.
check("a confirmed reading still counts past 5 h from the write", rl.rateLimitView(checked, T("2026-12-04T16:00:00Z")).fiveHour === 12);
check("without the check it would have expired", rl.rateLimitView(row(), T("2026-12-04T16:00:00Z")).fiveHour === null);
check("a known reset time still wins", rl.rateLimitView(row({
  five_hour_resets_at: "2026-12-04T11:00:00+00:00",
  details: { checked_at: "2026-12-04T10:50:00+00:00" },
}), T("2026-12-04T11:05:00Z")).fiveHour === null);

// --- the freshest reading across machines
const a = row({ id: 1, machine_id: "a", timestamp: "2026-12-04T10:00:00+00:00", window_1w_percent: 91 });
const b = row({ id: 2, machine_id: "b", timestamp: "2026-12-04T09:00:00+00:00", window_1w_percent: 0, details: { checked_at: "2026-12-04T10:30:00+00:00" } });
check("an older row confirmed later wins", hook.pickLatest([a, b]) === b);
check("otherwise the newest row", hook.pickLatest([row({ id: 3, timestamp: "2026-12-04T08:00:00+00:00" }), a]) === a);
check("empty or unreadable", hook.pickLatest([]) === null && hook.pickLatest([{ id: 9 }]) === null);

// --- what counts as a change for the page
check("same row, same key", hook.rowKey(a) === hook.rowKey({ ...a }));
check("a new check changes the key", hook.rowKey(b) !== hook.rowKey({ ...b, details: { checked_at: "2026-12-04T10:35:00+00:00" } }));
check("a new row changes the key", hook.rowKey(a) !== hook.rowKey({ ...a, id: 5, timestamp: "2026-12-04T10:05:00+00:00" }));
check("nothing: empty key", hook.rowKey(null) === "");
check("refreshes every minute", hook.REFRESH_MS === 60_000);

// --- the pages refresh in place, without a spinner
const src = (p) => readFileSync(`${repo}/dashboard/src/${p}`, "utf8");
for (const page of ["pages/Overview.tsx", "pages/Limits.tsx", "pages/Blocks.tsx", "pages/Insights.tsx"]) {
  check(`${page} uses the refreshing reading`, src(page).includes("useLatestRateLimit(machineId)") && !src(page).includes('fetchRateLimits(machineId, "1")'));
}
const hookSrc = src("hooks/useLatestRateLimit.ts");
check("only while the tab is visible", hookSrc.includes('document.visibilityState === "visible"') && hookSrc.includes("visibilitychange"));
check("no reload", !/location\.reload|window\.location\s*=/.test(hookSrc + src("pages/Limits.tsx")));
const limitsSrc = src("pages/Limits.tsx");
const quietRefetch = limitsSrc.slice(limitsSrc.indexOf("A new reading arrived"), limitsSrc.indexOf("const points"));
check("the chart's quiet refresh shows no spinner", quietRefetch.length > 0 && !quietRefetch.includes("setLoading"));

// --- the agent says its login was refused
const refused = { timestamp: new Date().toISOString(), source: "claude", details: { login_error: { at: "2026-12-16T09:41:51+00:00" } } };
check("a refused login: the view says since when", rl.rateLimitView(refused).loginExpiredAt?.toISOString() === "2026-12-16T09:41:51.000Z");
check("... and an open page notices, although the reading is the same",
  hook.rowKey(row({ details: { login_error: { at: "2026-12-16T09:41:51+00:00" } } })) !== hook.rowKey(row()));
check("... and nothing otherwise", rl.rateLimitView({ ...refused, details: {} }).loginExpiredAt === null && rl.rateLimitView(undefined).loginExpiredAt === null);

// --- the running 5-hour block
await build({ ...opts, entryPoints: [`${repo}/dashboard/src/lib/blocks.ts`], outfile: `${outDir}/blocks.mjs` });
const { activeBlockView } = await import(pathToFileURL(`${outDir}/blocks.mjs`).href);
const near = (a, b) => Math.abs(a - b) < 0.01;
// First message at 20:50: the agent's block starts at 20:00, Claude's window at 20:50.
const running = { block_start: "2026-12-23T20:00:00Z", duration_minutes: 230, cost_usd: 18, total_tokens: 180_000 };
const at = T("2026-12-23T23:50:00Z");
let v = activeBlockView(running, new Date("2026-12-24T01:50:00Z"), at);
check("active block: the times are Claude's when its reset is known",
  v.fromClaude && v.start.toISOString() === "2026-12-23T20:50:00.000Z" && v.remainingMinutes === 120 && near(v.elapsedPct, 60));
check("... and so is the pace", near(v.tokensPerMinute, 1000) && near(v.projectedCost, 30) && near(v.projectedTokens, 300_000));
v = activeBlockView(running, null, at);
check("... without it: 5 hours from the block's start", !v.fromClaude && v.remainingMinutes === 70 && near(v.projectedCost, 18 * 300 / 230));
v = activeBlockView(running, new Date("2026-12-24T04:00:00Z"), at);
check("... a reset from another window isn't used", !v.fromClaude && v.remainingMinutes === 70);
v = activeBlockView({ ...running, duration_minutes: 0 }, null, T("2026-12-24T03:00:00Z"));
check("... an ended or empty block gives sane numbers", v.remainingMinutes === 0 && v.elapsedPct === 100 && Number.isFinite(v.projectedCost));

console.log(results.join("\n"));
console.log(`\n${results.length} checks passed`);
