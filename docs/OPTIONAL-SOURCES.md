# Optional sources

Every source below is off until its variable is set in `.env`.

| Source | Variables | Gives |
|---|---|---|
| Service health | `SERVICES=name=http://host:port,...` | Up/down per service from `GET /api/health`, latency, request rates from `/api/metrics` (Prometheus text), cron job and AI token counters |
| Outside checks | `EXTERNAL_CHECKS=name=https://url,...` | Status, latency, TLS days left, alerts |
| RabbitMQ | `RABBITMQ_URL` (management API), `RABBITMQ_USER`, `RABBITMQ_PASSWORD`, `RABBITMQ_QUEUE_PREFIX` | Queue depth, consumers, dead-letter alerts |
| Postgres | `POSTGRES_URL` | Database sizes, connections, long statements (kind only, never text) |
| Backup age | `BACKUP_METRIC_PATH` (add a mount in compose) | Alert when the last backup is 26 hours old |

## Postgres: a read-only login

```sql
create role ow_monitor login password '...';
grant pg_monitor to ow_monitor;
```

Then `POSTGRES_URL=postgresql://ow_monitor:...@host:5432/postgres`. The collector reads statistics only.

## Migration check (Drizzle)

`MIGRATION_DATABASES` and `MIGRATIONS_JOURNAL` compare `drizzle.__drizzle_migrations` with a journal file. This is
specific to Drizzle projects; ignore it otherwise.

## Backup metric file

```
openwatch_backup_last_success_timestamp_seconds 1700000000
openwatch_backup_last_size_bytes 2048
```

Write it after each verified backup. Files from older setups using the `vxe_` prefix are still read.
