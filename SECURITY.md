# Security

Please don't open a public issue for a security problem. Report it privately
through GitHub instead: **Security → Report a vulnerability** on this
repository. You'll get an answer there.

## What to know when you host it

- Set `ALLOWED_EMAILS` to your own email. Without it the dashboard lets nobody
  in. The owners listed there can let other people in from Settings.
- In Supabase, turn off **Authentication → Sign In / Providers → Allow new users to sign up**.
  The dashboard makes the accounts it needs itself, for allowed emails only.
- The service key stays on the server (Cloudflare Pages Functions). Treat it
  like a database password. Agents before 0.6 also kept it on each machine;
  once all of them show "Own key" in *Settings → Machines & versions*, replace
  it in Supabase.
- Each machine has its own key (`~/.claude-telemetry/config.json`, readable
  only by you). It opens that machine's data only. If a computer is lost, give
  it a new key in the dashboard.
- Agent updates from GitHub are installed only if the release's `SHA256SUMS`
  is signed with the project's release key (Ed25519, checked by the agent).
  pip installs come from PyPI through trusted publishing.
- `CRON_SECRET` is only needed for an external scheduler; without it that route is off.
