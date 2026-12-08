/**
 * Query parameters that go into a PostgREST filter. Each one is checked
 * against its kind and encoded, so a value can't add filters of its own.
 */
const KINDS = {
  uuid: /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i,
  date: /^\d{4}-\d{2}-\d{2}$/,
  text: /^[^\u0000-\u001f]{1,200}$/,
} as const;

export type ParamKind = keyof typeof KINDS;

/** The checked, URL-encoded values (null when absent), or a 400 response. */
export function readParams<K extends string>(
  url: URL,
  spec: Record<K, ParamKind>,
): Record<K, string | null> | Response {
  const out = {} as Record<K, string | null>;
  for (const name of Object.keys(spec) as K[]) {
    const raw = url.searchParams.get(name);
    if (raw === null || raw === "") {
      out[name] = null;
      continue;
    }
    if (!KINDS[spec[name]].test(raw)) {
      return new Response(JSON.stringify({ error: `Invalid ${name}` }), {
        status: 400,
        headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
      });
    }
    out[name] = encodeURIComponent(raw);
  }
  return out;
}
