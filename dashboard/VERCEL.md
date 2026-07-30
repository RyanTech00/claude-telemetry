# Vercel deployment

The dashboard uses `api/[...path].ts` as a compatibility adapter so the
Cloudflare-style function modules under `functions/` can run as Vercel
Functions. The agent and Supabase schema remain unchanged.

## Project settings

- Repository: `mundra-aman/claude-telemetry`
- Root Directory: `dashboard`
- Framework Preset: Vite
- Build Command: `npm run build`
- Output Directory: `dist`

## Environment variables

Configure these in Vercel for Production, Preview, and Development:

| Variable | Purpose |
| --- | --- |
| `SUPABASE_URL` | Supabase project URL |
| `SUPABASE_SERVICE_KEY` | Supabase `service_role` key |
| `ALLOWED_EMAILS` | Comma-separated dashboard email allowlist |
| `CRON_SECRET` | Random secret used to authenticate the notification cron |

Never expose `SUPABASE_SERVICE_KEY` as a `VITE_` variable and never commit any
of the values.

## Deploy

```bash
cd dashboard
npm ci
npm run build
npm run typecheck:server
npx vercel --prod
```

After deployment, set the Supabase Auth Site URL and Redirect URL to the
production Vercel URL.

The cron in `vercel.json` runs once daily. Use a paid Vercel plan or an
external scheduler if notifications must run more frequently.
