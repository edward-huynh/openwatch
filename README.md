# OpenWatch

Self-hosted server monitoring: a small collector that runs in Docker on your server, and a desktop app (macOS, GPUI)
that reads it. You fork or clone this repo, start the collector, create your own tokens and enter them in the app.
Nothing is sent to anyone else.

What you get with only Docker: containers (state, CPU, memory, restarts, OOM kills, ports, mounts), images, host
memory and disk (with a "full in N days" estimate), what takes the disk, an event log, outside checks (status, latency,
TLS expiry), Discord alerts, and an optional action to clean unused images. RabbitMQ, Postgres, per-service health and
metrics are optional sources that switch on when you set their variables ([docs/OPTIONAL-SOURCES.md](docs/OPTIONAL-SOURCES.md)).

## Install (the collector)

Needs Docker with the compose plugin.

```bash
git clone https://github.com/edward-huynh/openwatch && cd openwatch
./scripts/init-env.sh --admin     # makes random OPS_TOKEN and OPS_ADMIN_TOKEN in .env (drop --admin for read-only)
docker compose up -d --build      # or set OPENWATCH_IMAGE to a published image and skip --build
curl -H "Authorization: Bearer $(sed -n 's/^OPS_TOKEN=//p' .env)" http://127.0.0.1:9200/v1/overview
```

Open `.env` to read your tokens and to set the optional values (Discord webhook, `EXTERNAL_CHECKS`, ...).

### Reach it from the app

The collector listens on `127.0.0.1:9200` only. To use it from your Mac, put HTTPS in front (Caddy, nginx, Cloudflare
Tunnel) or a VPN such as Tailscale, then enter the address and `OPS_TOKEN` in the app. The app accepts `http://` only for
localhost. Do not publish port 9200 to the internet without TLS: the token travels in a header.

### Security model

- Docker is reached only through `tecnativa/docker-socket-proxy`, never the socket. The reading proxy allows
  containers, images and system info; the admin proxy allows only POST on images and exists only if `OPS_ADMIN_TOKEN` is set.
- Two tokens: reading (`OPS_TOKEN`) and the single action (`OPS_ADMIN_TOKEN`). Neither has a default.
- The collector runs as an unprivileged user; host folders are mounted read-only.

## The app

```bash
cd app
export OPS_URL=https://ow.example.com/ops-api OPS_TOKEN=<your token>
cargo run --release
```

`app/scripts/bundle.sh` makes `OpenWatch.app`, `app/scripts/dmg.sh` a `.dmg`.

## API (bearer token `OPS_TOKEN`)

| Path | |
|---|---|
| `GET /healthz` | no token; for the container health check |
| `GET /v1/overview` | services up/down, containers needing attention, disk (with a "full in N days" line once there is an hour of history), host memory (`/proc/meminfo`, mounted at `MEMINFO_PATH`) |
| `GET /v1/containers` | containers (image tag = commit) with CPU and memory of the running ones, images, what Docker says it uses |
| `GET /v1/queues` | RabbitMQ queues (all, or those starting with `RABBITMQ_QUEUE_PREFIX`): ready, unacknowledged, consumers; `.dead` queues are flagged |
| `GET /v1/databases` | size and connections per database, total against `max_connections`, statements running over 5 s (kind only, never text) |
| `GET /v1/requests` | per service over the last 5 minutes, from its `/api/metrics` histogram: requests/s, p50, p95, 5xx rate, and the slowest routes. Needs a service to be reachable on `SERVICES`; the collector's own health calls are left out |
| `GET /v1/history?minutes=60` | a day of readings kept in the collector's memory (one every 30 s, lost on restart): disk, memory, queue backlog, connections, per service latency and p95 |
| `GET /v1/events` | up to 300 events, newest first, in memory (lost on restart): deploys (container recreated), restarts, stops, OOM kills, service down/up, alerts raised and resolved |
| `GET /v1/externals` | status, latency and certificate days left of each address in `EXTERNAL_CHECKS`, checked every minute from the collector |
| `GET /v1/jobs` | per service: scheduled job runs (ok, failed, skipped, failures in a row) and AI tokens by feature, both since the service started |
| `GET /v1/migrations` | per database: up to date, pending (names), ahead, or unreachable, against the journal of the code on the server |

Behind a reverse proxy that serves the collector under `/ops-api/`:

```bash
curl -H "Authorization: Bearer $OPS_TOKEN" https://ow.example.com/ops-api/v1/overview
```

## Alerts

The collector watches what it reads and posts to a Discord webhook (`DISCORD_WEBHOOK_URL`; without it they only go to the log):

| Alert | When |
|---|---|
| `disk` | disk used ≥ `DISK_ALERT_PERCENT` (80); clears 5 points lower |
| `service:<name>` | `/api/health` fails on 2 polls in a row |
| `container:<name>` | not running, unhealthy, or exited with a non-zero code, on 2 polls in a row |
| `docker`, `rabbitmq`, `postgres` | the source unreadable on 3 polls in a row |
| `queue:<name>.dead` | a dead-letter queue holds messages |
| `connections` | Postgres uses ≥ 80% of `max_connections` |
| `migration:<db>` | migrations pending for about 5 minutes (a deploy copies the code first, so a short gap is normal) |
| `migration-read:<db>` | the migration table cannot be read |

A memory alert fires when less than 10% of the RAM is available (clears at 15%).

One message when it starts, one when it ends, a reminder every `ALERT_REPEAT_MINUTES` (360) while it lasts. Active alerts are also in `/v1/overview`.

Planned: request times from each service's `/api/metrics`.

## The desktop app (details)

Reads the collector over HTTPS and shows Overview, Containers (with images), Queues, Databases and Migrations; active alerts are a red banner on top. It refreshes every 10 seconds (the button forces it).

```bash
cd app
export OPS_URL=https://<OPS_DOMAIN>/ops-api OPS_TOKEN=<OPS_TOKEN from deploy/.env>
cargo run --release
```

You can also skip the environment: open the app, go to **Cấu hình** in the sidebar, enter the address and the token, and press **Lưu và kết nối**. The address goes to `~/.config/openwatch/config.json`; the token goes to the macOS Keychain (service `openwatch`; macOS may ask you once to allow access). On other systems the token is kept in that file (mode 600). **Xoá cấu hình** removes both. The same screen has **Giao diện** (Tối, Sáng, Theo hệ thống); the choice is kept in `~/.config/openwatch/appearance` and survives **Xoá cấu hình**. `OPS_URL` and `OPS_TOKEN`, when set, win at start. `http://` is accepted only for localhost.

Built with [GPUI Kit](https://gpui-kit.com/) (`gpui-kit` 0.13: TabBar, Tag, Progress, Alert, Button, the dark theme). Needs, once: Xcode with the Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`). `app/rust-toolchain.toml` pins the Rust version, so rustup fetches it on first use. GPUI Kit pins its own GPUI snapshot (`gpui-pre`) and is pre-1.0: upgrading it can need code changes.

Not done yet: request times, and a build that is signed and notarized for sharing with others.

## Develop

```bash

cargo test && cargo clippy --all-targets
# against a local Docker through a read-only proxy:
docker run -d --rm -p 127.0.0.1:2375:2375 -e CONTAINERS=1 -e IMAGES=1 -e SYSTEM=1 \
  -v /var/run/docker.sock:/var/run/docker.sock:ro tecnativa/docker-socket-proxy:3.4
OPS_TOKEN=0123456789abcdef DOCKER_URL=http://127.0.0.1:2375 PORT=9299 cargo run -p ops-collector
```

## Deploy

See "Install" above.

## Restarts, OOM and fast disk growth

Each poll also reads `/containers/{id}/json` for restart count, the OOM-killed flag and start time. Alerts: a
container restarting 3 times in 10 minutes (`restart:<name>`), a stopped container that was OOM-killed (`oom:<name>`),
and a disk that grew 5 points in an hour (`disk-growth`, clears below 3). The app shows macOS notifications for new
alerts (Cấu hình > Thông báo; stored in `~/.config/openwatch/notifications`).

## Outside checks, backup age, saved state

- `EXTERNAL_CHECKS=name=https://url,...`: alert `external:<name>` after about a minute down, `tls:<name>` when the
  certificate has under 14 days left (clears at 21).
- `BACKUP_METRIC_PATH`: the `openwatch_backup.prom` file your backup script writes (`openwatch_backup_last_success_timestamp_seconds <unix time>`, optionally `openwatch_backup_last_size_bytes`), mounted read-only. Alert `backup` when the last verified backup is 26 hours old or more.
- `STATE_PATH`: history and events are written there every minute and read back at start (volume `ops-data`), so a
  deploy of Ops no longer empties the charts and the event list.

## Jobs, AI tokens, versions

Services export `cron_job_runs_total`, `cron_job_consecutive_failures` and `ai_tokens_total` on `/api/metrics`;
the collector reads them from its normal scrape. Alert `job:<service>:<job>` at 2 failures in a row. The app's
"Phiên bản" page compares image tags with the HEAD of the repository named by `OPS_REPO` (optional, set it in the
shell that starts the app). 

## Disk folders and app shortcuts

`SCAN_PATHS=label=path,...` (read-only mounts of host folders; the default compose mounts `/opt` and `/var/log`): every ten minutes
the collector sums disk blocks per folder (no file contents, symlinks not followed, unreadable folders counted) and
`GET /v1/diskscan` returns the biggest. Containers also carry their ports and mounts for the app's detail card.

App: ⌘R refresh, ⌘F search (Container, Image, Sự kiện pages), ⌘, settings, ⌘1…⌘9 and ⌘0 the pages in sidebar order.
Click a container tile for its detail card.

## App bundle (Dock icon and name)

`app/scripts/bundle.sh [--open]` builds `app/dist/OpenWatch.app` (release binary, `Info.plist`, icon, ad-hoc
signature). Run the bundle instead of `cargo run` to get the name "OpenWatch" and the app icon in the Dock.

## Actions in the app

Copy links (container name, commit, `docker logs` command, an alert's text), a click on an alert banner opens the
page that explains it (a container alert opens that container's card), a click on an outside check opens its address
in the browser, "Xoá" clears the search, and the page open at quit is restored (`~/.config/openwatch/page`).
None of them change anything on the server.

## The one action: clean unused images

`POST /v1/actions/prune-images` removes every image no container uses (Docker's `image prune` with `dangling=false`;
images a container uses are never touched) and writes an `action` event. It is the only thing the collector can
change, and it is locked three ways:

- its own token, `OPS_ADMIN_TOKEN` (the reading `OPS_TOKEN` is refused, and the admin token cannot read);
- its own Docker proxy, `docker-admin-proxy`, with only `IMAGES=1` and `POST=1`;
- with `OPS_ADMIN_TOKEN` empty, `DOCKER_ADMIN_URL` is empty too and the endpoint answers 403.

In the app: Image page > "Dọn image không dùng" > a list of what will go > "Xác nhận dọn". The token is entered once in
Cấu hình > Quyền thao tác and lives in the Keychain (service `openwatch`, account `admin-token`).

`app/scripts/dmg.sh` builds the bundle and packs it into `app/dist/OpenWatch-<version>.dmg` (app plus an
Applications shortcut).
