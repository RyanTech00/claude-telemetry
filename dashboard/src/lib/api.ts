import { TOKEN_KEY } from "./constants";

const API_BASE = "/api";

// Global auth expiry handler — set by AuthContext
let _onAuthExpired: (() => void) | null = null;
export function setOnAuthExpired(fn: () => void) {
  _onAuthExpired = fn;
}

function handleUnauthorized(): never {
  localStorage.removeItem(TOKEN_KEY);
  if (_onAuthExpired) _onAuthExpired();
  throw new Error("Session expired");
}

function getAuthHeaders(): Record<string, string> {
  const token = localStorage.getItem(TOKEN_KEY);
  return token ? { Authorization: `Bearer ${token}` } : {};
}

async function fetchJson<T>(path: string, params?: Record<string, string | undefined>): Promise<T> {
  const searchParams = new URLSearchParams();
  if (params) {
    for (const [key, value] of Object.entries(params)) {
      if (value !== undefined && value !== null) {
        searchParams.set(key, value);
      }
    }
  }
  const query = searchParams.toString();
  const url = query ? `${API_BASE}/${path}?${query}` : `${API_BASE}/${path}`;

  const res = await fetch(url, { headers: getAuthHeaders() });
  if (res.status === 401) {
    handleUnauthorized();
  }
  if (!res.ok) {
    const body = await res.text();
    throw new Error(`API error ${res.status}: ${body}`);
  }
  return res.json();
}

async function postJson<T>(path: string, body: Record<string, unknown>): Promise<T> {
  const res = await fetch(`${API_BASE}/${path}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...getAuthHeaders() },
    body: JSON.stringify(body),
  });
  if (res.status === 401) {
    handleUnauthorized();
  }
  if (!res.ok) {
    const text = await res.text();
    throw new Error(`API error ${res.status}: ${text}`);
  }
  return res.json();
}

/** "API error 409: {"error":"..."}" → the message in it. */
export function errorText(e: unknown): string {
  const text = e instanceof Error ? e.message : String(e);
  try {
    return (JSON.parse(text.slice(text.indexOf("{"))) as { error?: string }).error || text;
  } catch {
    return text;
  }
}

// --- RPC endpoints ---

export async function fetchUsageSummary(
  startDate: string,
  endDate: string,
  machineId?: string,
) {
  return fetchJson("usage-summary", {
    start_date: startDate,
    end_date: endDate,
    machine_id: machineId,
  });
}

export async function fetchProjectCosts(
  startDate: string,
  endDate: string,
  machineId?: string,
) {
  return fetchJson("project-costs", {
    start_date: startDate,
    end_date: endDate,
    machine_id: machineId,
  });
}

export async function fetchWeeklyEstimate(machineId?: string) {
  return fetchJson("weekly-estimate", {
    machine_id: machineId,
  });
}

export async function fetchMachineSummary(
  startDate?: string,
  endDate?: string,
) {
  return fetchJson("machine-summary", {
    start_date: startDate,
    end_date: endDate,
  });
}

// --- Table endpoints ---

export async function fetchDailyUsage(
  startDate: string,
  endDate: string,
  machineId?: string,
  project?: string,
  model?: string,
) {
  return fetchJson("daily-usage", {
    start_date: startDate,
    end_date: endDate,
    machine_id: machineId,
    project,
    model,
  });
}

export interface PaginatedSessions {
  data: SessionRow[];
  total: number;
  page: number;
  per_page: number;
}

export interface SessionRow {
  id: string;
  machine_id: string;
  session_id: string;
  project: string;
  project_path: string | null;
  models: string[];
  is_subagent: boolean;
  input_tokens: number;
  output_tokens: number;
  cache_creation_tokens: number;
  cache_read_tokens: number;
  total_tokens: number;
  cost_usd: number;
  last_activity_at: string | null;
  created_at: string;
}

export async function fetchSessions(opts?: {
  machineId?: string;
  project?: string;
  model?: string;
  isSubagent?: string;
  page?: number;
  perPage?: number;
  sort?: string;
  order?: string;
}): Promise<PaginatedSessions> {
  return fetchJson("sessions", {
    machine_id: opts?.machineId,
    project: opts?.project,
    model: opts?.model,
    is_subagent: opts?.isSubagent,
    page: opts?.page?.toString(),
    per_page: opts?.perPage?.toString(),
    sort: opts?.sort,
    order: opts?.order,
  });
}

export async function fetchMachines(activeOnly?: boolean) {
  return fetchJson("machines", {
    active_only: activeOnly === false ? "false" : undefined,
  });
}

export async function fetchStatsExtra(machineId?: string) {
  return fetchJson("stats-extra", {
    machine_id: machineId,
  });
}

export async function fetchRateLimits(machineId?: string, limit?: string, since?: string) {
  return fetchJson("rate-limits", {
    machine_id: machineId,
    limit,
    since,
  });
}

// --- Agent deployment ---

export interface AgentConfig {
  machine_id: string;
  /** This machine's own key, shown once */
  api_key: string;
  dashboard_url: string;
}

export async function generateAgentConfig(
  name: string,
  os: string,
): Promise<AgentConfig> {
  return postJson("generate-agent-config", { name, os });
}

/** Replaces a machine's key: the old one stops working at once. */
export function newMachineKey(id: string): Promise<AgentConfig & { machine: { id: string; name: string; os: string | null } }> {
  return postJson("machine-access", { action: "new_key", id });
}

/** A key for a machine that never connected: anyone who may sign in can ask for it. */
export function connectMachine(id: string): ReturnType<typeof newMachineKey> {
  return postJson("machine-access", { action: "connect", id });
}

/** Lets a machine read the usage of every machine (MCP answers), or only its own. */
export function setMachineReadAll(id: string, value: boolean): Promise<{ ok: true }> {
  return postJson("machine-access", { action: "read_all", id, value });
}

// --- Machine management ---

// --- Who may sign in (functions/api/allowed-emails.ts) ---

export interface AllowedEmails {
  /** From the ALLOWED_EMAILS secret, partly hidden */
  owners: string[];
  /** Added in Settings; in full only for an owner */
  added: string[];
  can_manage: boolean;
  error: string | null;
}

export function fetchAllowedEmails(): Promise<AllowedEmails> {
  return fetchJson("allowed-emails");
}

export function changeAllowedEmail(action: "add" | "remove", email: string): Promise<{ ok: true; alerts_stopped?: boolean }> {
  return postJson("allowed-emails", { action, email });
}

export async function deleteMachine(
  id: string,
): Promise<{ success: boolean; deleted: string }> {
  const res = await fetch(`${API_BASE}/delete-machine?id=${id}`, {
    method: "DELETE",
    headers: getAuthHeaders(),
  });
  if (res.status === 401) {
    handleUnauthorized();
  }
  if (!res.ok) {
    const text = await res.text();
    throw new Error(`API error ${res.status}: ${text}`);
  }
  return res.json();
}

// --- Blocks ---

export interface BlockRow {
  id: number;
  machine_id: string;
  block_start: string;
  block_end: string;
  is_active: boolean;
  is_gap: boolean;
  input_tokens: number;
  output_tokens: number;
  cache_creation_tokens: number;
  cache_read_tokens: number;
  total_tokens: number;
  cost_usd: number;
  models: string[];
  duration_minutes: number;
  entries: number;
}

export async function fetchBlocks(opts?: {
  machineId?: string;
  startDate?: string;
  endDate?: string;
  activeOnly?: boolean;
}): Promise<BlockRow[]> {
  return fetchJson("blocks", {
    machine_id: opts?.machineId,
    start_date: opts?.startDate,
    end_date: opts?.endDate,
    active_only: opts?.activeOnly ? "true" : undefined,
  });
}

// --- Effort ---

export interface EffortBreakdownRow {
  machine_id: string;
  model: string;
  effort: string;
  messages: number;
  input_tokens: number;
  output_tokens: number;
  cache_creation_tokens: number;
  cache_read_tokens: number;
  total_tokens: number;
}

export async function fetchEffortBreakdown(
  startDate: string,
  endDate: string,
  machineId?: string,
): Promise<EffortBreakdownRow[]> {
  return fetchJson("effort-breakdown", {
    start_date: startDate,
    end_date: endDate,
    machine_id: machineId,
  });
}

// --- Per-model usage (migration 007) ---

export async function fetchModelUsage(
  startDate: string,
  endDate: string,
  machineId?: string,
): Promise<import("./models").ModelUsageRow[]> {
  return fetchJson("model-usage", { start_date: startDate, end_date: endDate, machine_id: machineId });
}

// --- Data retention (migration 007) ---

export interface RetentionSettings {
  enabled: boolean;
  sync_log_days: number | null;
  rate_limits_raw_days: number | null;
  rate_limits_days: number | null;
  gap_blocks_days: number | null;
  notifications_days: number | null;
  blocks_days: number | null;
  sessions_days: number | null;
  last_run_at: string | null;
  last_result: Record<string, unknown> | null;
}

export interface StorageStats {
  database_bytes: number;
  tables: Array<{ table_name: string; row_estimate: number; total_bytes: number }>;
}

export interface RetentionInfo {
  settings: RetentionSettings | null;
  storage: StorageStats | null;
  migration_required: boolean;
}

export async function fetchRetention(): Promise<RetentionInfo> {
  return fetchJson("retention");
}

export async function updateRetention(
  settings: Partial<Omit<RetentionSettings, "last_run_at" | "last_result">>,
): Promise<RetentionSettings> {
  return postJson("retention", { settings });
}

export async function runRetentionNow(): Promise<Record<string, unknown>> {
  return postJson("retention", { action: "run" });
}

// --- Telegram (migration 007) ---

export interface TelegramStatus {
  /** The dashboard has a bot */
  configured: boolean;
  /** May set up or change that bot: owners */
  can_manage?: boolean;
  /** Connected to a bot of their own, from before 0.6 */
  own_bot?: boolean;
  shared_bot_username?: string | null;
  connected: boolean;
  enabled: boolean;
  bot_username: string | null;
  chat_name: string | null;
  link: string | null;
  /** Telegram alerts are muted until then (ISO), from the chat */
  muted_until?: string | null;
  /** Why alerts stopped (the bot was blocked...) */
  last_error?: { at: string; message: string } | null;
  error?: string;
}

/** Calls /api/telegram; throws an Error carrying the server's readable message. */
export async function telegramAction(
  action: "status" | "connect" | "remove_bot" | "link" | "verify" | "test" | "toggle" | "disconnect",
  extra: Record<string, unknown> = {},
): Promise<TelegramStatus> {
  const res = await fetch(`${API_BASE}/telegram`, {
    method: action === "status" ? "GET" : "POST",
    headers: { "Content-Type": "application/json", ...getAuthHeaders() },
    body: action === "status" ? undefined : JSON.stringify({ action, ...extra }),
  });
  if (res.status === 401) handleUnauthorized();
  const data = (await res.json().catch(() => ({}))) as TelegramStatus & { error?: string };
  if (!res.ok) throw new Error(data.error || `Telegram setup failed (${res.status})`);
  return data;
}

// --- Preferences ---

export interface NotificationPrefs {
  webhook_url: string | null;
  webhook_enabled: boolean;
  types: {
    project_budget: boolean;
    rate_limit: boolean;
    /** Claude plan renewal reminders and payment problems (default on) */
    subscription?: boolean;
    /** A new release is out (default on) */
    release?: boolean;
  };
  /** The browser's time zone: dates in alerts use it */
  time_zone?: string | null;
  /** Day of the month the Claude plan renews, as claude.ai shows it; without it, estimated */
  renewal_day?: number | null;
  /** Set by the server when the webhook refused for good; cleared on Save */
  webhook_error?: { at: string; message: string } | null;
}

export interface UserPreferences {
  user_id: string;
  plan_cost: number | null;
  /** "auto": the plan Claude says you have (plan_cost follows it) */
  plan_name: string;
  /** The plan the agent last read from Claude ("Pro", "Max 5x"...) */
  plan_detected?: string | null;
  project_budgets: Record<string, number>;
  alert_thresholds: { daily: number; weekly: number };
  week_start_day: string;
  theme: string;
  notifications: NotificationPrefs;
  updated_at: string;
}

export async function fetchPreferences(): Promise<UserPreferences> {
  return fetchJson("preferences");
}

export async function updatePreferences(
  data: Partial<Omit<UserPreferences, "user_id" | "updated_at">>,
): Promise<UserPreferences> {
  const res = await fetch(`${API_BASE}/preferences`, {
    method: "PUT",
    headers: { "Content-Type": "application/json", ...getAuthHeaders() },
    body: JSON.stringify(data),
  });
  if (res.status === 401) handleUnauthorized();
  if (!res.ok) {
    const text = await res.text();
    throw new Error(`API error ${res.status}: ${text}`);
  }
  return res.json();
}

// --- Analytics ---

export interface TrendsData {
  direction: "up" | "down" | "stable";
  slope: number;
  avg: number;
  stdev: number;
  first_half_avg: number;
  second_half_avg: number;
  half_change_pct: number;
  days: number;
  forecast: Array<{ day: number; predicted: number }>;
  forecast_total: number;
  forecast_low: number;
  forecast_high: number;
  daily_data: Array<{
    date: string;
    cost: number;
    tokens: number;
    z_score: number;
    is_anomaly: boolean;
  }>;
  error?: string;
}

export interface ComparePeriodsData {
  period_a: { label: string; cost: number; tokens: number };
  period_b: { label: string; cost: number; tokens: number };
  cost_change_pct: number;
  tokens_change_pct: number;
  movers: Array<{ project: string; cost_a: number; cost_b: number; diff: number }>;
}

export async function fetchTrends(days?: number, machineId?: string): Promise<TrendsData> {
  return fetchJson("analytics-trends", {
    days: days?.toString(),
    machine_id: machineId,
  });
}

export async function fetchComparePeriods(
  periodA: string = "last_week",
  periodB: string = "this_week",
  machineId?: string,
): Promise<ComparePeriodsData> {
  return fetchJson("analytics-compare-periods", {
    period_a: periodA,
    period_b: periodB,
    machine_id: machineId,
  });
}

// --- Notifications ---

/** Sends a test alert to this webhook from the server; throws with the reason when it fails. */
export async function testWebhook(webhookUrl: string): Promise<void> {
  const res = await fetch(`${API_BASE}/notifications`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...getAuthHeaders() },
    body: JSON.stringify({ action: "test_webhook", url: webhookUrl }),
  });
  if (res.status === 401) handleUnauthorized();
  const data = (await res.json().catch(() => ({}))) as { error?: string };
  if (!res.ok) throw new Error(data.error || `The test failed (${res.status})`);
}

export interface SentAlert {
  type: string;
  title: string | null;
  channel: string;
  sent_at: string;
}

export function fetchNotificationHistory(): Promise<{ history: SentAlert[] }> {
  return fetchJson("notifications");
}

// --- Exports ---

export async function downloadExport(
  type: "daily" | "sessions",
  format: "csv" | "json",
  params?: Record<string, string | undefined>,
): Promise<void> {
  const endpoint = type === "daily" ? "export-daily" : "export-sessions";
  const searchParams = new URLSearchParams({ format });
  if (params) {
    for (const [key, value] of Object.entries(params)) {
      if (value) searchParams.set(key, value);
    }
  }
  const url = `${API_BASE}/${endpoint}?${searchParams}`;
  const res = await fetch(url, { headers: getAuthHeaders() });
  if (res.status === 401) handleUnauthorized();
  if (!res.ok) {
    throw new Error(`Export failed: ${res.status}`);
  }
  const blob = await res.blob();
  const filename = `${type}_usage.${format}`;
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = filename;
  a.click();
  URL.revokeObjectURL(a.href);
}

// --- Database schema updates (functions/api/db-migrations.ts) ---

export interface PendingMigration {
  version: number;
  name: string;
  title: string;
}

export interface DbStatus {
  current: number;
  latest: number;
  pending: PendingMigration[];
  tracked: boolean;
  project_ref: string | null;
}

export interface DbUpdateResult {
  applied: PendingMigration[];
  skipped: PendingMigration[];
  failed: (PendingMigration & { error: string }) | null;
  current: number;
  latest: number;
}

export function fetchDbStatus(): Promise<DbStatus> {
  return fetchJson<DbStatus>("db-migrations");
}

/** Applies the pending migrations. The token is sent once and never stored. */
export async function applyDbMigrations(token: string): Promise<DbUpdateResult> {
  const res = await fetch(`${API_BASE}/db-migrations`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...getAuthHeaders() },
    body: JSON.stringify({ token }),
  });
  if (res.status === 401) handleUnauthorized();
  const data = (await res.json().catch(() => ({}))) as DbUpdateResult & { error?: string };
  if (res.status === 422 && data.failed) return data; // stopped at a failing migration
  if (!res.ok) throw new Error(data.error || `API error ${res.status}`);
  return data;
}

// --- Versions and agent updates (functions/api/versions.ts) ---

export interface AgentUpdate {
  target_version: string;
  status: "pending" | "running" | "done" | "failed";
  requested_via: string;
  message: string | null;
  requested_at: string;
  finished_at: string | null;
}

export interface VersionsInfo {
  dashboard: string;
  latest: { version: string; name: string; url: string; published_at: string | null } | null;
  database: { current: number; latest: number } | null;
  machines: Array<{
    id: string;
    name: string;
    agent_version: string | null;
    last_sync_at: string | null;
    is_active: boolean | null;
    update: AgentUpdate | null;
  }>;
}

export function fetchVersions(): Promise<VersionsInfo> {
  return fetchJson<VersionsInfo>("versions");
}

export function requestAgentUpdate(): Promise<{ message: string; requested: string[] }> {
  return postJson("versions", { action: "update_agents" });
}

export function sendReleasePreview(): Promise<{ ok: boolean }> {
  return postJson("versions", { action: "telegram_preview" });
}

// --- The Insights chat (functions/api/chat.ts) ---

export interface ChatDataset {
  id: string;
  title: string;
  unit: "usd" | "tokens" | "percent";
  kind: "bars" | "stacked" | "line";
  rows: Array<{ label: string; value: number; parts?: Record<string, number> }>;
}

export interface ChatStatus {
  /** The computer that answers, and when it last looked for questions */
  machine: { id: string; name: string; seen_at: string | null } | null;
  machines: Array<{ id: string; name: string; can_answer: boolean }>;
}

export interface ChatAnswer {
  status: "pending" | "running" | "done" | "failed";
  answer: string | null;
  evidence: ChatDataset[];
}

export const openChat = () => postJson<ChatStatus>("chat", { action: "open" });
export const chooseChatMachine = (id: string | null) => postJson<{ ok: true }>("chat", { action: "machine", id });
export const askChat = (question: string, history: Array<{ question: string; answer: string }>) =>
  postJson<{ id: string }>("chat", { action: "ask", question, history, time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone });
export const fetchChatAnswer = (id: string) => fetchJson<ChatAnswer>("chat", { id });
