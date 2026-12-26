# QLinks edge

This optional HTTP service replaces **only the short-link host**. Keep the admin host,
migrations, link checks and cache purging on Django. Run one edge process per site
behind nginx with a local MariaDB replica. No Django settings or admin credentials
are needed at the edge.

Every GET or HEAD performs a parameterized lookup against `qlinks_link`. There is
no application cache: edits and deletes take effect as soon as the replica applies
them. Matching uses the database's `short` column collation. Monitor replication
lag separately: a stale but reachable replica can still pass the health check.

* `/` looks up the empty slug. Nested paths are supported. Paths are percent-decoded
  once and the incoming query string is ignored.
* `/api/health_check` checks table access even on an empty replica and returns
  `qlinks seems to work!`. It takes precedence over a slug with that name.
* A hit returns an empty 302 with `Location` and `X-Powered-By`. Use absolute HTTP,
  HTTPS or FTP destinations. Unlike Django's general redirect helper, the edge
  rejects relative destinations and raw control characters (400).
* Misses return 404. Unsupported methods return 405. Database failures return 503
  with `Cache-Control: no-store`, not 404. Pool acquisition is limited to one
  second and the complete database operation to two seconds.
* This is not a Django middleware replacement. Error bodies are empty. Enforce
  allowed hostnames, HTTPS and security headers at nginx.

## Build and test

From `rust/`, using stable Rust on Linux:

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

The optional database test needs a **scratch** MariaDB instance with a `test`
database, `unix_socket` authentication for `$USER` and permission to create
temporary tables. It creates a connection-local fixture, not Django migrations.

```sh
QLINKS_TEST_SOCKET=/path/to/scratch/mysql.sock cargo test --locked -- --include-ignored
```

## Configuration

Command-line options override environment variables. Run `qlinks-edge --help`
for usage.

| Option | Environment variable | Default |
| --- | --- | --- |
| `-b`, `--bind` | `QLINKS_BIND_ADDR` | unset; listen on a Unix socket |
| `-s`, `--socket` | `QLINKS_SOCKET` | `/run/qlinks-edge/http.sock` (HTTP/1.1) |
| `--db-socket` | `QLINKS_DB_SOCKET` | `/run/mysqld/mysqld.sock` |
| `--db-name` | `QLINKS_DB_NAME` | `qlinks` |
| `--db-user` | `QLINKS_DB_USER` | `qlinks-edge` |
| `--db-password-file` | `QLINKS_DB_PASSWORD_FILE` | unset; use local socket authentication |
| `--db-pool-size` | `QLINKS_DB_POOL_SIZE` | `16` maximum connections per process |
| `--powered-by` | `QLINKS_POWERED_BY` | `QLinks <https://github.com/quantum5/qlinks>` |

By default the service speaks HTTP/1.1 over a Unix socket. To listen over TCP
instead, run `qlinks-edge --bind 127.0.0.1:8080` or set `QLINKS_BIND_ADDR=[::1]:8080`.
Do not explicitly set both `--bind` and `--socket` (including their environment
variables). The listener serves plain HTTP; keep it behind your TLS proxy.

Database connections always use a local Unix socket without TLS. Use a private
socket directory and a dedicated,
unprivileged OS user. For example, provision a matching MariaDB account with
only these privileges, following your deployment's replica provisioning policy:

```sql
CREATE USER 'qlinks-edge'@'localhost' IDENTIFIED VIA unix_socket;
GRANT SELECT (`short`, `long`) ON qlinks.qlinks_link TO 'qlinks-edge'@'localhost';
```

For password authentication instead, point `QLINKS_DB_PASSWORD_FILE` at a
service-readable secret file. Trailing CR/LF characters are removed.

## Admin error email

Set `QLINKS_ADMINS` to enable alerts for HTTP 503 responses from failed or timed
out replica queries, including `/api/health_check`. For example:

```sh
export QLINKS_ADMINS='Ops <ops@example.org>'
export QLINKS_SERVER_EMAIL='Short links on {hostname} <alerts@example.org>'
export QLINKS_EMAIL_THROTTLE=1,60
export QLINKS_EMAIL_HOST=mail.example.org
export QLINKS_EMAIL_PORT=465
export QLINKS_EMAIL_HOST_USER=alerts@example.org
export QLINKS_EMAIL_PASSWORD_FILE=/etc/qlinks-edge/smtp_password
```

| Option | Environment variable | Default |
| --- | --- | --- |
| `--admin` | `QLINKS_ADMINS` | disabled; repeat the flag or separate mailboxes with commas |
| `--server-email` | `QLINKS_SERVER_EMAIL` | `root@localhost`; `{hostname}` expands to the edge hostname |
| `--email-throttle` | `QLINKS_EMAIL_THROTTLE` | `2,60` (attempts, seconds) |
| `--email-host` | `QLINKS_EMAIL_HOST` | unset; use the local unauthenticated relay on port 25 |
| `--email-port` | `QLINKS_EMAIL_PORT` | `465` when a host is configured |
| `--email-host-user` | `QLINKS_EMAIL_HOST_USER` | no authentication |
| `--email-password-file` | `QLINKS_EMAIL_PASSWORD_FILE` | required with a username |

An explicit host always uses implicit TLS (Django `EMAIL_USE_SSL=True`), not
STARTTLS. Certificates are verified against the system trust store. Authentication
requires an explicit host. The service reads and trims the password at startup.
Use a private file readable by the service, outside `/home` with the example unit.

The first error starts a fixed window shared by all routes and recipients in
one process. Email is best-effort: a bounded background queue keeps SMTP off the
request path. Delivery errors are logged and count toward the limit. Restarting
resets the window. Use an external probe to detect a stopped or unreachable
edge. Broken-link notifications and `DEFAULT_FROM_EMAIL` remain on Django.

## Example deployment

Copy `target/release/qlinks-edge` to `/usr/local/bin/qlinks-edge` and use the
included `qlinks-edge.service` as a starting point. It assumes Debian's `www-data`
nginx group and a `qlinks-edge` user. The service manager creates a runtime
directory for the socket. SIGINT/SIGTERM drain requests and unlink the socket.
The process will not overwrite a pre-existing socket on startup.

```nginx
# http context
upstream qlinks_edge {
    server unix:/run/qlinks-edge/http.sock;
    keepalive 32;
}

# Inside the short-link server block only. Do not append a URI to proxy_pass.
location / {
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_set_header Host $host;
    proxy_pass http://qlinks_edge;
}
```

For TCP, replace the upstream's `server unix:...;` line with `server 127.0.0.1:8080;`
and check `http://127.0.0.1:8080/api/health_check` without `--unix-socket`.

Check the health endpoint and representative links before switching traffic:

```sh
curl -i --unix-socket /run/qlinks-edge/http.sock http://localhost/api/health_check
curl -I --unix-socket /run/qlinks-edge/http.sock http://localhost/example
```

The pool connects lazily. A running process does not imply a ready database.
Keep the existing Django short-link host available for rollback during rollout.
