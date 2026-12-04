# Migrations

Run in order. The dashboard bundles these files at build time and can apply the
ones a database is missing (*Settings → Database*); you can also paste them into
the Supabase SQL Editor yourself.

Rules for a new migration:

- Name it `NNN_short_name.sql`, numbered after the last one.
- Make it safe to run again (`IF NOT EXISTS`, `CREATE OR REPLACE`...): someone may
  have run it by hand before the dashboard does.
- No `BEGIN`/`COMMIT`: the dashboard runs each file in its own transaction and
  records it in `schema_migrations` in that same transaction.
- Add a marker to `MARKERS` in `dashboard/functions/_shared/dbMigrations.ts` (a
  table or column it creates), so databases updated by hand are recognised.
- `cd dashboard && npm test` runs every migration on a fresh Postgres.
