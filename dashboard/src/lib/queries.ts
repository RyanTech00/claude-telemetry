import {
  fetchUsageSummary,
  fetchProjectCosts,
  fetchWeeklyEstimate,
  fetchMachineSummary,
} from "./api";

export interface UsageSummaryRow {
  date: string;
  total_cost: number;
  total_tokens: number;
  opus_cost: number;
  sonnet_cost: number;
  haiku_cost: number;
  machine_count: number;
}

export interface ProjectCostRow {
  project: string;
  total_cost: number;
  total_tokens: number;
  primary_model: string;
  machines_used: number;
}

export interface WeeklyRateRow {
  week_start: string;
  week_cost: number;
  week_tokens: number;
  avg_daily_cost: number;
  projected_weekly_cost: number;
  days_active: number;
}

export interface MachineSummaryRow {
  machine_id: string;
  machine_name: string;
  total_cost: number;
  total_tokens: number;
  days_active: number;
  last_activity: string;
  top_project: string;
  /** Full timestamp of the last sync (migration 007+). */
  last_sync_at?: string | null;
  /** Daemon sync interval reported by the agent (migration 007+). */
  sync_interval_minutes?: number | null;
}

// The SQL functions did not actually sort before migration 007 (their ORDER BY
// named a PL/pgSQL OUT variable). Sort here too, so the dashboard is right even
// on a database that has not been migrated yet.
const byCostDesc = <T extends { total_cost: number }>(rows: T[]) =>
  [...rows].sort((a, b) => Number(b.total_cost) - Number(a.total_cost));

export async function getUsageSummary(
  startDate: string,
  endDate: string,
  machineId?: string,
): Promise<UsageSummaryRow[]> {
  return fetchUsageSummary(startDate, endDate, machineId) as Promise<UsageSummaryRow[]>;
}

export async function getProjectCosts(
  startDate: string,
  endDate: string,
  machineId?: string,
): Promise<ProjectCostRow[]> {
  const rows = (await fetchProjectCosts(startDate, endDate, machineId)) as ProjectCostRow[];
  return byCostDesc(rows);
}

export async function getWeeklyRateEstimate(
  machineId?: string,
): Promise<WeeklyRateRow[]> {
  const rows = (await fetchWeeklyEstimate(machineId)) as WeeklyRateRow[];
  return [...rows].sort((a, b) => b.week_start.localeCompare(a.week_start));
}

export async function getMachineSummary(
  startDate?: string,
  endDate?: string,
): Promise<MachineSummaryRow[]> {
  const rows = (await fetchMachineSummary(startDate, endDate)) as MachineSummaryRow[];
  return byCostDesc(rows);
}
