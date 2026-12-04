import { useEffect, useState } from "react";
import { fetchModelUsage, fetchUsageSummary } from "../lib/api";
import { rowsFromSummary, type ModelUsageRow } from "../lib/models";
import { useMachineFilter } from "./useMachineFilter";

/**
 * Daily cost per model for the date range. Falls back to the fixed
 * Opus/Sonnet/Haiku split of get_usage_summary when the database does not have
 * migration 007 yet (then `exact` is false).
 */
export function useModelUsage(dateRange: { start: string; end: string }) {
  const { machineId } = useMachineFilter();
  const [rows, setRows] = useState<ModelUsageRow[]>([]);
  const [exact, setExact] = useState(true);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    fetchModelUsage(dateRange.start, dateRange.end, machineId)
      .then((data) => {
        if (cancelled) return;
        setRows(data);
        setExact(true);
      })
      .catch(async () => {
        const summary = (await fetchUsageSummary(dateRange.start, dateRange.end, machineId).catch(() => [])) as Parameters<
          typeof rowsFromSummary
        >[0];
        if (cancelled) return;
        setRows(rowsFromSummary(summary));
        setExact(false);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [dateRange.start, dateRange.end, machineId]);

  return { rows, exact, loading };
}
