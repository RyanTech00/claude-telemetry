# Supabase Setup

## 1. Create Project

1. Go to [supabase.com](https://supabase.com) and create a free account
2. Click **New Project** — choose a name and region
3. Wait for the project to provision

## 2. Run Migrations

Go to **SQL Editor** in the Supabase Dashboard and run each migration **in order**:

| # | Migration | Description |
|---|---|---|
| 1 | [`001_initial_schema.sql`](migrations/001_initial_schema.sql) | Base tables: machines, daily_usage, sessions, rate_limits, stats_extra, sync_log, RLS policies, RPC functions |
| 2 | [`002_stats_extra_unique.sql`](migrations/002_stats_extra_unique.sql) | Uniqueness constraint on stats_extra |
| 3 | [`003_user_preferences.sql`](migrations/003_user_preferences.sql) | User preferences table (plan, budgets, thresholds) |
| 4 | [`004_blocks.sql`](migrations/004_blocks.sql) | 5-hour block tracking |
| 5 | [`005_notifications.sql`](migrations/005_notifications.sql) | Notification history + notifications JSONB column on user_preferences |
| 6 | [`006_effort_usage.sql`](migrations/006_effort_usage.sql) | Daily usage per reasoning effort level + `get_effort_breakdown` RPC |
| 7 | [`007_retention_and_fixes.sql`](migrations/007_retention_and_fixes.sql) | v0.4.0: data retention policy (`retention_settings`, `apply_retention`, `get_storage_stats`), ORDER BY fixes in the summary RPCs, `machines.sync_interval_minutes`, RPCs restricted to `service_role` |
| 8 | [`008_plan_usage.sql`](migrations/008_plan_usage.sql) | plan limits as the Claude app shows them |
| 9 | [`009_versions_and_updates.sql`](migrations/009_versions_and_updates.sql) | agent versions and update requests |
| 10 | [`010_app_settings.sql`](migrations/010_app_settings.sql) | shared settings, alerts that replace each other, no access for the public keys |
| 11 | [`011_machine_keys.sql`](migrations/011_machine_keys.sql) | v0.6.0: each machine uses its own key instead of the service key |

> **Important:** Migrations must be applied sequentially — each builds on the previous.

## 3. Configure Authentication

1. Go to **Authentication** > **URL Configuration**
2. Set **Site URL** to your dashboard URL (e.g., `https://your-app.pages.dev`)
3. Add the same URL to **Redirect URLs**

## 4. Copy Keys

1. Go to **Settings** > **API**
2. Copy:
   - **Project URL** (e.g., `https://xxxxx.supabase.co`)
   - **service_role key** (starts with `eyJ...`)

These are used as Cloudflare Pages secrets (`SUPABASE_URL` and `SUPABASE_SERVICE_KEY`).

## Schema Overview

| Table | Source | Description |
|---|---|---|
| `machines` | Agent setup | Registered PCs |
| `daily_usage` | ccusage daily | Per-day, per-project, per-model usage |
| `sessions` | ccusage session | Individual conversation sessions |
| `blocks` | stats-cache.json | 5-hour usage block tracking |
| `rate_limits` | ccost (optional) | Rate limit window data |
| `stats_extra` | stats-cache.json | Hour counts, activity, model usage |
| `sync_log` | Agent sync | Sync history and errors (pruned by the retention policy) |
| `retention_settings` | Dashboard (Settings) | Single-row data retention policy; applied daily by the cron worker |
| `users` | Supabase Auth | Dashboard users |
| `machine_owners` | Auto | User-machine ownership |
| `user_preferences` | Dashboard | Plan selection, budgets, thresholds, notification settings |
| `notification_history` | Cron worker | Anti-spam tracking for webhook alerts |
