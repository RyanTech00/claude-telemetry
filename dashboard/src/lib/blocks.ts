// The 5-hour block that is running, for its card on the Blocks page.
//
// The agent starts a block on the hour of its first message (as ccusage does);
// Claude's own window starts at the message. When Claude's reset time is known
// the card uses that window, so its times match the Claude app.

export const BLOCK_MINUTES = 300;

export interface ActiveBlockView {
  /** When the window started. */
  start: Date;
  /** When it ends: Claude's reset time when known. */
  end: Date;
  /** The end is Claude's own, not worked out from the first message. */
  fromClaude: boolean;
  remainingMinutes: number;
  elapsedPct: number;
  tokensPerMinute: number;
  /** Cost and tokens at the end of the window, at the pace so far. */
  projectedCost: number;
  projectedTokens: number;
}

export function activeBlockView(
  block: { block_start: string; duration_minutes: number; cost_usd: number; total_tokens: number },
  claudeResetsAt: Date | null,
  now = Date.now(),
): ActiveBlockView {
  const window = BLOCK_MINUTES * 60_000;
  const blockStart = Date.parse(block.block_start);
  // Claude's window only if it is this block's: they start within the same hour.
  const claudeStart = claudeResetsAt ? claudeResetsAt.getTime() - window : null;
  const fromClaude = claudeStart != null && Math.abs(claudeStart - blockStart) <= 60 * 60_000;
  const start = fromClaude ? claudeStart : blockStart;
  const end = start + window;
  // Cost and tokens are as of the last sync, so the pace is measured up to there.
  const measured = Math.max(1, (blockStart - start) / 60_000 + block.duration_minutes);
  const perMinute = block.total_tokens / measured;
  const scale = Math.max(1, BLOCK_MINUTES / measured);
  return {
    start: new Date(start),
    end: new Date(end),
    fromClaude,
    remainingMinutes: Math.max(0, Math.round((end - now) / 60_000)),
    elapsedPct: Math.min(100, Math.max(0, ((now - start) / window) * 100)),
    tokensPerMinute: perMinute,
    projectedCost: block.cost_usd * scale,
    projectedTokens: block.total_tokens * scale,
  };
}
