# Macro private satellite — Nebulis-Cluster (Coolify)

Deploy an isolated Macro stack on the existing Hetzner **Nebulis-Cluster** (Ubuntu
24.04 **ARM64**, precedent [ONE-966](https://linear.app/one-web/issue/ONE-966))
via Coolify. This is **not** the Vercel shell: it runs a dedicated Postgres,
Redis, FusionAuth, local Rust services, and a same-origin proxy.

## Prerequisites

- Coolify API or UI access scoped to Nebulis-Cluster (destination id from ONE-966:
  `hkrcvln5isyy2tt0qn8igba9`).
- Cursor Cloud Agent secrets: `COOLIFY_URL`, `COOLIFY_API_TOKEN`, and/or SSH key
  allowed to reach `2.31.121.31` (this agent session did **not** have them).
- `OWEB_SATELLITE_ENABLED=true` on `authentication_service`.
- OWeb private allowlist **unset** until end-to-end redeem is verified.

## Compose artifact

Paste or attach `docker/satellite/docker-compose.coolify.yml` as a Coolify
**Docker Compose** service on Nebulis-Cluster (`platform: linux/arm64`). Give each
volume a dedicated name prefix (`macro-satellite-*`). Do **not** attach the live
One OS database.

Build strategy:

1. **Pin** the git ref (`MasterSoler/macro`, branch after merge).
2. Build Rust service images on ARM64 with `docker/Dockerfile` and
   `SERVICE_NAME=<binary>` (or CI `Dockerfile.prebuilt` artifacts).
3. Build the web bundle with Nix/`bun run build`, `VITE_LOCAL_BACKEND_ORIGIN`
   same-origin, and gateway hosts pointing at the proxy — not `*.macro.com`.

## Edge / SSO

OWeb launch URLs use `GET /sso?launch_token=…` on the satellite origin. The static
bridge is `apps/web/public/oweb-sso-bridge.html` (served at `/app/oweb-sso-bridge.html`;
ingress should map public `/sso` → that file). The bridge POSTs to
`POST /auth/login/oweb/launch` with **credentials**; launch tokens are not logged.

## OneID flow (implemented)

1. Browser opens `/sso?launch_token=…`.
2. Bridge redeems via auth service → `POST https://oweb.one/api/v1/ecosystem/redeem-launch-token`
   with `app_id: macro`, then `POST /api/v1/oneid/activate`.
3. Auth service provisions a FusionAuth user if needed and issues Macro session
   cookies (trusted passwordless complete server-side).
4. User lands on `/app/home` with Macro session; reload should persist until logout.

Direct password login still requires a follow-up: native login must call OWeb
`oneid/activate` with the user's bearer (not in this change).

## Secrets (app-scoped, Coolify)

| Variable | Purpose |
| --- | --- |
| `OWEB_SATELLITE_ENABLED` | `true` enables `/login/oweb/launch` |
| `OWEB_API_BASE_URL` | Default `https://oweb.one` |
| `OWEB_SATELLITE_APP_ID` | Default `macro` |
| `APP_SECRETS_JSON` / FusionAuth / DB / Redis | Per local stack docs |
| `BASE_URL` | Public origin of the satellite (cookies, redirects) |

## Rollback

1. Stop the Coolify service for Macro satellite only.
2. Remove volumes `macro-satellite-*` if destroying data is acceptable.
3. Confirm `coolify-proxy` and `coolify-sentinel` from ONE-966 remain healthy.
4. Leave OWeb `OWEB_PRIVATE_APP_USERS_MACRO` unset until a clean re-verify.

## Capacity (preflight)

Before first deploy, on-host check: `free -h`, `df -h`, `docker stats --no-stream`.
Minimal home + auth satellite needs several GB RAM for Postgres, OpenSearch (if
enabled), Kafka, and ~10 Rust containers — measure before enabling search/pdf
workers on ARM64.