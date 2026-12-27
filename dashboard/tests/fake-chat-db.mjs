// The few PostgREST tables the Insights chat uses, in memory.
import { randomUUID } from "node:crypto";

export function chatDb({ machines, rpc = {}, limits = [], userOf }) {
  const tables = { machines, chat_questions: [], app_settings: [], rate_limits: limits };
  const reply = (data, status = 200) => new Response(data === null ? null : JSON.stringify(data), { status, headers: { "Content-Type": "application/json" } });
  const matches = (row, params) => [...params].every(([k, v]) => {
    if (["select", "order", "limit", "on_conflict"].includes(k)) return true;
    const i = v.indexOf("."), op = v.slice(0, i), want = v.slice(i + 1), have = String(row[k]);
    if (op === "eq") return have === want;
    if (op === "gt") return Date.parse(have) > Date.parse(want);
    if (op === "lt") return Date.parse(have) < Date.parse(want);
    throw new Error(`filter ${k}=${v}`);
  });
  async function fetch(input, init = {}) {
    const url = new URL(String(input)), method = init.method || "GET", body = init.body ? JSON.parse(init.body) : null;
    if (url.pathname === "/auth/v1/user") {
      const u = userOf((new Headers(init.headers).get("Authorization") || "").slice(7));
      return u ? reply(u) : reply({}, 401);
    }
    const path = url.pathname.replace("/rest/v1/", "");
    if (path.startsWith("rpc/")) return reply(rpc[path.slice(4)]?.(body) ?? []);
    const t = tables[path];
    if (!t) return reply({ message: `no table ${path}` }, 404);
    const hit = t.filter((r) => matches(r, url.searchParams));
    if (method === "GET") return reply(hit.slice(0, Number(url.searchParams.get("limit") || 1000)));
    if (method === "PATCH") { hit.forEach((r) => Object.assign(r, body)); return reply(hit); }
    if (method === "DELETE") { tables[path] = t.filter((r) => !hit.includes(r)); return reply(hit); }
    const key = url.searchParams.get("on_conflict");
    const old = key && t.find((r) => r[key] === body[key]);
    if (old) Object.assign(old, body);
    else t.push(path === "chat_questions" ? { id: randomUUID(), status: "pending", answer: null, evidence: [], created_at: new Date().toISOString(), ...body } : body);
    return reply(path === "chat_questions" ? [t.at(-1)] : [], 201);
  }
  return { tables, fetch };
}
