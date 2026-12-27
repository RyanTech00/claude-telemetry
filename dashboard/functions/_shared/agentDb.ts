/**
 * What an agent may do with the database through /api/agent-db.
 *
 * An agent describes an operation (the table, the rows, the filters it needs);
 * it never sends a query. planOperation() checks it against the few shapes the
 * agent uses and builds the PostgREST request itself, always limited to the
 * machine that asks. Anything else is refused: an unknown table, column or
 * filter is an error, not something passed along.
 *
 * No I/O here, so all of it can be tested.
 */

export interface AgentMachine {
  id: string;
  /** May read the usage of every machine (Settings), for the MCP server's answers. */
  readAll: boolean;
}

/** A PostgREST request, ready for sb(). */
export interface Planned {
  path: string;
  method: "GET" | "POST" | "PATCH";
  prefer?: string;
  body?: unknown;
  /** Keep only this machine's rows of the answer (functions with no machine filter). */
  ownRowsBy?: string;
}

export class Refused extends Error {
  constructor(
    message: string,
    readonly status = 400,
  ) {
    super(message);
  }
}

type Obj = Record<string, unknown>;

/** Rows in one request; the agent sends at most 500 at a time. */
export const MAX_ROWS = 2000;

const TOKENS = ["input_tokens", "output_tokens", "cache_creation_tokens", "cache_read_tokens", "total_tokens"];

/** The tables an agent fills, what makes a row unique, and the columns it may set. */
const UPSERTS: Record<string, { conflict: string; columns: Set<string> }> = {
  daily_usage: {
    conflict: "machine_id,date,project,model",
    columns: new Set(["machine_id", "date", "project", "model", ...TOKENS, "cost_usd"]),
  },
  effort_usage: {
    conflict: "machine_id,date,project,model,effort",
    columns: new Set(["machine_id", "date", "project", "model", "effort", "messages", ...TOKENS]),
  },
  sessions: {
    conflict: "machine_id,session_id",
    columns: new Set([
      "machine_id", "session_id", "project", "project_path", "models", "is_subagent", ...TOKENS, "cost_usd", "last_activity_at",
    ]),
  },
  rate_limits: {
    conflict: "machine_id,timestamp",
    columns: new Set([
      "machine_id", "timestamp", "window_5h_percent", "window_1w_percent", "session_cost_usd", "session_duration_seconds",
      "source", "five_hour_resets_at", "seven_day_resets_at", "details",
    ]),
  },
  stats_extra: {
    conflict: "machine_id",
    columns: new Set([
      "machine_id", "synced_at", "total_sessions", "total_messages", "longest_session_messages", "longest_session_duration_ms",
      "first_session_date", "hour_counts", "daily_activity", "model_usage",
    ]),
  },
  blocks: {
    conflict: "machine_id,block_start",
    columns: new Set([
      "machine_id", "block_start", "block_end", "is_active", "is_gap", ...TOKENS, "cost_usd", "models", "duration_minutes", "entries",
    ]),
  },
};
const SYNC_LOG = new Set(["machine_id", "source", "records_upserted", "errors", "duration_ms"]);

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const DATE = /^\d{4}-\d{2}-\d{2}$/;
const TIME = /^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2}(\.\d{1,9})?)?(Z|[+-]\d{2}:?\d{2})?$/;

const isObj = (v: unknown): v is Obj => !!v && typeof v === "object" && !Array.isArray(v);
const own = (o: object, k: string) => Object.prototype.hasOwnProperty.call(o, k);
const query = (q: Record<string, string>) => new URLSearchParams(q).toString();
const label = (v: string, max: number) => v.replace(/[\u0000-\u001f\u007f<>]/g, "").trim().slice(0, max);

function only(o: Obj, allowed: Iterable<string>, what: string): void {
  const set = allowed instanceof Set ? allowed : new Set(allowed);
  for (const k of Object.keys(o)) if (!set.has(k)) throw new Refused(`${what}: unknown column or field "${k.slice(0, 60)}"`);
}

function rowsOf(op: Obj, columns: Set<string>, machine: AgentMachine, table: string): Obj[] {
  const rows = Array.isArray(op.rows) ? op.rows : [op.rows];
  if (rows.length === 0 || rows.length > MAX_ROWS) throw new Refused(`${table}: send 1 to ${MAX_ROWS} rows at a time`);
  for (const r of rows) {
    if (!isObj(r)) throw new Refused(`${table}: a row must be an object`);
    only(r, columns, table);
    if (r.machine_id !== machine.id) throw new Refused(`${table}: a machine can only write its own rows`, 403);
  }
  return rows as Obj[];
}

/** The machine a read is about: the one asked for if allowed, else this one; null means all of them. */
function readScope(asked: unknown, machine: AgentMachine): string | null {
  if (asked == null) return machine.readAll ? null : machine.id;
  if (typeof asked !== "string" || !UUID.test(asked)) throw new Refused("Bad machine id");
  if (asked.toLowerCase() !== machine.id.toLowerCase() && !machine.readAll) {
    throw new Refused("This machine may only read its own usage. Allow it in Settings → Machines & versions.", 403);
  }
  return asked;
}

const UPDATE_STATUS = new Set(["running", "done", "failed"]);

function planUpdate(op: Obj, machine: AgentMachine): Planned {
  const patch = op.patch;
  if (!isObj(patch) || Object.keys(patch).length === 0) throw new Refused("Nothing to update");
  const where: Obj = isObj(op.where) ? op.where : {};
  const plan = (table: string, filters: Record<string, string>): Planned => ({
    path: `${table}?${query(filters)}`,
    method: "PATCH",
    prefer: "return=representation",
    body: patch,
  });
  const mine = { machine_id: `eq.${machine.id}` };

  switch (op.table) {
    case "machines": {
      only(where, [], "machines");
      only(patch, ["name", "hostname", "os", "agent_version", "last_sync_at", "sync_interval_minutes"], "machines");
      const clean: Obj = { ...patch };
      for (const k of ["name", "hostname", "os", "agent_version"]) {
        if (!own(patch, k)) continue;
        // Shown in the dashboard: printable and short, but a long name must not stop the sync.
        const v = typeof patch[k] === "string" ? label(patch[k] as string, k === "name" ? 64 : 255) : "";
        if (!v) throw new Refused(`machines: bad ${k}`);
        clean[k] = v;
      }
      // Never the whole row back: it holds the key.
      return { ...plan("machines", { id: `eq.${machine.id}`, select: "id" }), body: clean };
    }
    case "blocks": {
      // Close the blocks that are no longer running.
      only(patch, ["is_active"], "blocks");
      only(where, ["not_starting_at"], "blocks");
      if (patch.is_active !== false) throw new Refused("blocks: only is_active = false");
      const keep = where.not_starting_at ?? [];
      if (!Array.isArray(keep) || keep.length > 50 || !keep.every((t) => typeof t === "string" && TIME.test(t))) {
        throw new Refused("blocks: bad start times");
      }
      return plan("blocks", {
        ...mine,
        is_active: "eq.true",
        ...(keep.length ? { block_start: `not.in.(${keep.map((t) => `"${t}"`).join(",")})` } : {}),
        select: "id",
      });
    }
    case "rate_limits": {
      only(patch, ["details"], "rate_limits");
      only(where, ["timestamp"], "rate_limits");
      if (!isObj(patch.details)) throw new Refused("rate_limits: details must be an object");
      if (typeof where.timestamp !== "string" || !TIME.test(where.timestamp)) throw new Refused("rate_limits: bad timestamp");
      return plan("rate_limits", { ...mine, timestamp: `eq.${where.timestamp}`, select: "id" });
    }
    case "agent_updates": {
      only(patch, ["status", "started_at", "finished_at", "message"], "agent_updates");
      only(where, ["id", "status"], "agent_updates");
      if (!UPDATE_STATUS.has(String(patch.status))) throw new Refused("agent_updates: bad status");
      if (own(patch, "message") && (typeof patch.message !== "string" || patch.message.length > 500)) {
        throw new Refused("agent_updates: bad message");
      }
      for (const k of ["started_at", "finished_at"]) {
        if (own(patch, k) && !(typeof patch[k] === "string" && TIME.test(patch[k] as string))) throw new Refused(`agent_updates: bad ${k}`);
      }
      const id = String(where.id ?? "");
      if (!/^\d{1,18}$/.test(id)) throw new Refused("agent_updates: bad id");
      if (own(where, "status") && where.status !== "pending") throw new Refused("agent_updates: bad filter");
      return plan("agent_updates", {
        ...mine,
        id: `eq.${id}`,
        // A finished request stays as it ended.
        status: own(where, "status") ? "eq.pending" : "in.(pending,running)",
        select: "id",
      });
    }
    default:
      throw new Refused("This table can't be updated by an agent", 403);
  }
}

/** The named reads: what the agent needs, not what it may ask for. */
function planRead(op: Obj, machine: AgentMachine): Planned | { rows: unknown[] } {
  const get = (path: string): Planned => ({ path, method: "GET" });
  switch (op.name) {
    case "pending_update":
      return get(
        `agent_updates?${query({
          select: "id,machine_id,target_version,status,requested_via,requested_at",
          machine_id: `eq.${machine.id}`,
          status: "eq.pending",
          order: "requested_at.asc",
          limit: "1",
        })}`,
      );
    case "machines": {
      const id = readScope(null, machine);
      return get(`machines?${query({ select: "id", is_active: "eq.true", ...(id ? { id: `eq.${id}` } : {}) })}`);
    }
    case "latest_limits": {
      const id = readScope(op.machine_id ?? machine.id, machine);
      return get(
        `rate_limits?${query({ select: "*,machines(name)", machine_id: `eq.${id}`, order: "timestamp.desc", limit: "1" })}`,
      );
    }
    case "active_blocks": {
      const id = readScope(null, machine);
      return get(
        `blocks?${query({ select: "*,machines(name)", is_active: "eq.true", order: "block_start.desc", ...(id ? { machine_id: `eq.${id}` } : {}) })}`,
      );
    }
    case "plan":
      // What the owner pays: not for a machine that only sees itself.
      return machine.readAll ? get(`user_preferences?${query({ select: "plan_cost,plan_name", limit: "1" })}`) : { rows: [] };
    default:
      throw new Refused("Unknown read");
  }
}

const RPC: Record<string, { dates: boolean; machine: boolean }> = {
  get_usage_summary: { dates: true, machine: true },
  get_project_costs: { dates: true, machine: true },
  get_weekly_rate_estimate: { dates: false, machine: true },
  get_machine_summary: { dates: true, machine: false },
};

function planRpc(op: Obj, machine: AgentMachine): Planned {
  const name = String(op.name);
  if (!own(RPC, name)) throw new Refused("Unknown function", 403);
  const shape = RPC[name];
  const args: Obj = isObj(op.args) ? op.args : {};
  only(args, [...(shape.dates ? ["p_start_date", "p_end_date"] : []), ...(shape.machine ? ["p_machine_id"] : [])], name);
  for (const k of ["p_start_date", "p_end_date"]) {
    if (own(args, k) && !(typeof args[k] === "string" && DATE.test(args[k] as string))) throw new Refused(`${name}: bad ${k}`);
  }
  const body: Obj = { ...args };
  if (shape.machine) {
    const id = readScope(args.p_machine_id, machine);
    if (id) body.p_machine_id = id;
    else delete body.p_machine_id;
  }
  return {
    path: `rpc/${name}`,
    method: "POST",
    body,
    ...(!shape.machine && !machine.readAll ? { ownRowsBy: "machine_id" } : {}),
  };
}

/** The request for one operation, or a fixed answer. Throws Refused. */
export function planOperation(op: unknown, machine: AgentMachine): Planned | { rows: unknown[] } {
  if (!isObj(op)) throw new Refused("Expected an operation");
  switch (op.op) {
    case "upsert": {
      const table = String(op.table);
      if (!own(UPSERTS, table)) throw new Refused("This table can't be written by an agent", 403);
      const { conflict, columns } = UPSERTS[table];
      return {
        path: `${table}?${query({ on_conflict: conflict })}`,
        method: "POST",
        prefer: "resolution=merge-duplicates,return=minimal",
        body: rowsOf(op, columns, machine, table),
      };
    }
    case "log":
      return { path: "sync_log", method: "POST", prefer: "return=minimal", body: rowsOf(op, SYNC_LOG, machine, "sync_log") };
    case "update":
      return planUpdate(op, machine);
    case "read":
      return planRead(op, machine);
    case "rpc":
      return planRpc(op, machine);
    default:
      throw new Refused("Unknown operation");
  }
}
