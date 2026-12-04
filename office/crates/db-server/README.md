# Local DB-service diagnostics

The DB service writes metadata-only JSON Lines to `diagnostics/db-service.jsonl`
under the application data directory (`DB_STUDIO_DATA_DIR` when set, otherwise
`$HOME/.config/grow-db`, `%USERPROFILE%\.config\grow-db`, or `%APPDATA%\grow-db`
using the same precedence as the connection store). Rotation keeps the active
file and up to three numbered archives (`.1` is the most recent), each at most
1 MiB. Writers coordinate with a separate cross-process lock. On Unix, the log
directory and files are private to the account running the service.

`POST /api/query` and `POST /api/execute` accept an optional `diagnostic_id` in
canonical lowercase hyphenated UUID form. Clients should use a new random UUID
per request. If absent or invalid, the service generates a random ID. Standard
JSON responses include `diagnostic_id`; the `x-db-diagnostic-id` header also
covers request-body rejections where the existing response is not JSON.

Each tracked call has a `start` and a `finish` event with a UTC timestamp,
operation, and ID. The finish event includes the outcome, driver when resolved,
wall-clock time in milliseconds, and where available connect, pool acquisition
(including connection setup for a lazy pool), SQL, and encoding timings; page
offset and limit; returned or affected row counts; and encoded response byte
length (HTTP body or JSON-RPC envelope). Failures identify an allowlisted error category and phase. SQL, bind
parameters, result values, connection names, account names, hostnames, file
paths, and raw errors are never written to these logs. Health probes, connection
listing and UI focus are not logged.

The bounded in-process queue writes and syncs events off the request path and
drains on normal shutdown. Diagnostics are best-effort: overload, prolonged
lock contention, process crashes, and file errors can leave gaps without
changing the database response. Activity timestamps and counts are still
operational metadata; share the logs only with the intended recipients.

## QuickAgent desktop troubleshooting

Open **诊断日志** in the Database Studio header after reproducing the issue. The
folder contains `db-desktop.jsonl` (active plus up to two 1 MiB archives) and, for
an embedded/local DB service, `db-service.jsonl`. A remote service writes its
own file on the kernel host. The desktop records the time spent waiting for
response headers and reading the body, total time, HTTP status and response size.
Search both files for the diagnostic UUID shown on errors. If there is a desktop
request error but no service event, check whether the desktop reached the local
API proxy and whether the DB service could start; missing events can also result
from the best-effort log queue. These files are local and are not uploaded by
QuickAgent. Do not share nearby connection configuration files.

For a reproducible local browse baseline, with no real connection profile:

```sh
cargo test --offline --manifest-path office/Cargo.toml -p db-studio-engine --test large_table -- --ignored --nocapture
```

The test creates and deletes an isolated 5-million-row SQLite file and reports
five samples each for first page, deep OFFSET and keyset pages, and explicit count. This is
not a MySQL/PostgreSQL or end-to-end UI benchmark.

