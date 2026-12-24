/**
 * The latest release on GitHub, and the Telegram message that announces it.
 */

export interface Release {
  version: string; // "0.4.1"
  name: string;
  url: string;
  published_at: string | null;
  body: string;
}

export interface ReleaseEnv {
  /** owner/name of the repository whose releases to follow (forks set their own) */
  GITHUB_REPO?: string;
  /** optional GitHub token (no scopes needed): 5,000 API requests an hour instead of 60 per IP */
  GITHUB_TOKEN?: string;
}

export const DEFAULT_REPO = "RyanTech00/claude-telemetry";
const VERSION = /^v?(\d{1,4}\.\d{1,4}\.\d{1,4})$/;
const CACHE_S = 3600;

export function compareVersions(a: string, b: string): number {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] || 0) - (pb[i] || 0);
    if (d) return d < 0 ? -1 : 1;
  }
  return 0;
}

export const isVersion = (v: unknown): v is string => typeof v === "string" && /^\d{1,4}\.\d{1,4}\.\d{1,4}$/.test(v);

function repoOf(env: ReleaseEnv): string {
  const r = env.GITHUB_REPO?.trim();
  return r && /^[\w.-]+\/[\w.-]+$/.test(r) ? r : DEFAULT_REPO;
}

const decodeXml = (s: string) =>
  s.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&");

/** Release notes HTML from the feed, reduced to the headings and list items highlights() reads. */
function feedNotes(html: string): string {
  const text = (h: string) =>
    decodeXml(
      h
        .replace(/<strong>([\s\S]*?)<\/strong>/g, "**$1**")
        .replace(/<code>([\s\S]*?)<\/code>/g, "`$1`")
        .replace(/<[^>]+>/g, ""),
    ).replace(/\s+/g, " ").trim();
  const out: string[] = [];
  for (const [, tag, inner] of html.matchAll(/<(h[1-6]|li)>([\s\S]*?)<\/\1>/g)) {
    out.push(tag === "li" ? `- ${text(inner)}` : `## ${text(inner)}`);
  }
  return out.join("\n");
}

/**
 * Fallback when the API refuses: the public releases feed, which has no API rate limit.
 * Anonymous API calls get 60 an hour per IP, and Cloudflare shares its IPs (and the
 * Cache API does nothing on *.pages.dev), so the API alone often failed and Settings
 * showed "Couldn't check GitHub". Its notes are HTML, kept as headings and list items.
 */
async function latestFromFeed(env: ReleaseEnv): Promise<Release | null> {
  const repo = repoOf(env);
  const res = await fetch(`https://github.com/${repo}/releases.atom`, {
    headers: { Accept: "application/atom+xml", "User-Agent": "cc-telemetry-dashboard" },
  });
  if (!res.ok) return null;
  const xml = await res.text();
  for (const [, entry] of xml.matchAll(/<entry>([\s\S]*?)<\/entry>/g)) {
    const href = /<link[^>]*href="(https:\/\/github\.com\/[^"]+\/releases\/tag\/([^"]+))"/.exec(entry);
    const m = href ? VERSION.exec(decodeURIComponent(href[2])) : null;
    if (!href || !m) continue; // pre-releases such as v0.5.0-rc.1 don't match
    const title = /<title>([\s\S]*?)<\/title>/.exec(entry)?.[1]?.trim();
    const updated = /<updated>([^<]+)<\/updated>/.exec(entry)?.[1] ?? null;
    const content = /<content[^>]*>([\s\S]*?)<\/content>/.exec(entry)?.[1];
    return {
      version: m[1],
      name: title ? decodeXml(title) : `v${m[1]}`,
      url: href[1],
      published_at: updated,
      body: content ? feedNotes(decodeXml(content)) : "",
    };
  }
  return null;
}

/** The newest published (non-draft, non-prerelease) release, cached for an hour. null if none or unreachable. */
export async function latestRelease(env: ReleaseEnv): Promise<Release | null> {
  try {
    return (await latestFromApi(env)) ?? (await latestFromFeed(env));
  } catch {
    try {
      return await latestFromFeed(env);
    } catch {
      return null;
    }
  }
}

async function latestFromApi(env: ReleaseEnv): Promise<Release | null> {
  const url = `https://api.github.com/repos/${repoOf(env)}/releases/latest`;
  const cache = typeof caches !== "undefined" ? (caches as unknown as { default?: Cache }).default : undefined;
  const token = env.GITHUB_TOKEN?.trim();
  let res = cache ? await cache.match(url) : undefined;
  if (!res) {
    res = await fetch(url, {
      headers: {
        Accept: "application/vnd.github+json",
        "User-Agent": "cc-telemetry-dashboard",
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
    });
    if (res.ok && cache) {
      const copy = new Response(res.clone().body, res);
      copy.headers.set("Cache-Control", `max-age=${CACHE_S}`);
      await cache.put(url, copy);
    }
  }
  if (!res.ok) return null;
  const r = (await res.json()) as { tag_name?: unknown; name?: unknown; html_url?: unknown; published_at?: unknown; body?: unknown };
  const m = typeof r.tag_name === "string" ? VERSION.exec(r.tag_name) : null;
  if (!m) return null;
  const htmlUrl = typeof r.html_url === "string" && r.html_url.startsWith("https://github.com/") ? r.html_url : `https://github.com/${repoOf(env)}/releases`;
  return {
    version: m[1],
    name: typeof r.name === "string" && r.name ? r.name : `v${m[1]}`,
    url: htmlUrl,
    published_at: typeof r.published_at === "string" ? r.published_at : null,
    body: typeof r.body === "string" ? r.body : "",
  };
}

export function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** One line of Markdown as Telegram HTML. Tags never span lines, so lines can be cut anywhere. */
function inline(line: string): string {
  let s = escapeHtml(line);
  s = s.replace(/`([^`]+)`/g, "<code>$1</code>");
  s = s.replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>");
  s = s.replace(/\[([^\]]+)\]\((https:\/\/[^\s)]+)\)/g, '<a href="$2">$1</a>');
  s = s.replace(/\[([^\]]+)\]\(([^)]+)\)/g, "$1"); // relative links: text only
  return s;
}

/** Release notes (GitHub Markdown) as Telegram HTML lines. */
export function markdownToTelegram(md: string): string[] {
  const out: string[] = [];
  let inFence = false;
  for (const raw of md.replace(/\r\n/g, "\n").split("\n")) {
    if (/^\s*```/.test(raw)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) {
      if (raw.trim()) out.push(`<code>${escapeHtml(raw.trim())}</code>`);
      continue;
    }
    const h = /^\s*#{1,6}\s+(.*)$/.exec(raw);
    if (h) {
      out.push(`<b>${inline(h[1])}</b>`);
      continue;
    }
    const b = /^(\s*)[-*]\s+(.*)$/.exec(raw);
    if (b) {
      out.push(`${b[1].length >= 2 ? "  " : ""}• ${inline(b[2])}`);
      continue;
    }
    out.push(inline(raw.trim()));
  }
  // No runs of blank lines.
  return out.filter((l, i, a) => l !== "" || (i > 0 && a[i - 1] !== ""));
}

/** The "Highlights" bullets, shortened to their bold lead ("**Telegram alerts.** ..." → "Telegram alerts"). */
export function highlights(md: string, max = 6): string[] {
  const lines = md.replace(/\r\n/g, "\n").split("\n");
  const start = lines.findIndex((l) => /^\s*#{1,6}\s+highlights\b/i.test(l));
  const section = start >= 0 ? lines.slice(start + 1) : lines;
  const items: string[] = [];
  for (const l of section) {
    if (start >= 0 && /^\s*#{1,6}\s/.test(l)) break;
    const b = /^[-*]\s+(.*)$/.exec(l.trim());
    if (!b) continue;
    const lead = /^\*\*(.+?)\*\*/.exec(b[1]);
    const text = lead ? lead[1].replace(/[.:]\s*$/, "") : b[1].length > 110 ? `${b[1].slice(0, 107)}…` : b[1];
    items.push(inline(text));
    if (items.length >= max) break;
  }
  return items;
}

export interface MachineVersion {
  name: string;
  agent_version: string | null;
  /** inactive machines are left out */
  is_active?: boolean | null;
}

const TELEGRAM_LIMIT = 4000; // Telegram allows 4096 characters

/** The new-release message: what's new, full notes behind an expandable quote, and an "Update now" button. */
export function releaseMessage(
  release: Release,
  dashboardVersion: string,
  allMachines: MachineVersion[],
): { text: string; reply_markup: unknown; canUpdate: string[] } {
  const machines = allMachines.filter((m) => m.is_active !== false);
  const canUpdate = machines.filter((m) => m.agent_version && compareVersions(m.agent_version, release.version) < 0).map((m) => m.name);
  const agents = machines.length
    ? machines.map((m) => `${escapeHtml(m.name)} ${m.agent_version ? escapeHtml(m.agent_version) : "(older than 0.4.0)"}`).join(", ")
    : "none yet";
  const what = highlights(release.body);

  const head = [
    `🚀 <b>Claude Telemetry ${escapeHtml(release.version)} is out</b>`,
    `You have: dashboard ${escapeHtml(dashboardVersion)} · agents: ${agents}`,
    "",
    ...(what.length ? ["<b>What's new</b>", ...what.map((w) => `• ${w}`), ""] : []),
  ];
  const tail = [
    "",
    "<b>How to update</b>",
    canUpdate.length
      ? `• Agents (${canUpdate.map(escapeHtml).join(", ")}): press <b>Update agents now</b>. Each PC needs to be on.`
      : "• Agents: <code>cc-telemetry update</code> on each PC (or <code>pip install --upgrade cc-telemetry</code> if that is older than 0.4.0).",
    "• Dashboard: redeploy it, then open <b>Settings → Data</b> if it asks for an update.",
  ];

  // The full notes go in an expandable quote, cut to fit Telegram's limit.
  const notes = markdownToTelegram(release.body);
  const fixed = head.join("\n").length + tail.join("\n").length + 80;
  const kept: string[] = [];
  let used = 0;
  for (const l of notes) {
    if (fixed + used + l.length + 1 > TELEGRAM_LIMIT) {
      kept.push("…");
      break;
    }
    kept.push(l);
    used += l.length + 1;
  }
  const quote = kept.length ? [`<blockquote expandable><b>Full release notes</b>\n${kept.join("\n")}</blockquote>`] : [];

  const buttons: Array<Array<Record<string, string>>> = [];
  if (canUpdate.length) buttons.push([{ text: "⬆️ Update agents now", callback_data: `upd:${release.version}` }]);
  buttons.push([{ text: "Release notes", url: release.url }]);

  return { text: [...head, ...quote, ...tail].join("\n"), reply_markup: { inline_keyboard: buttons }, canUpdate };
}
