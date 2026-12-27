# Installation & Deployment

This page is the complete install-and-operate guide for all three delivery forms: **desktop** (Windows / macOS / Linux), **server** (Windows / Linux, headless) and **Docker**. If you are not sure which one to pick, start with the table below.

Every form is managed from the **browser panel** afterwards (accounts, gateway keys, reports) — the panel shares the gateway's port; the desktop form additionally has an app window.

[简体中文](./install.md) | **English** | [繁體中文](./install.zh-Hant.md) | [日本語](./install.ja.md) | [한국어](./install.ko.md) | [Português (BR)](./install.pt-BR.md)

## Channel and model setup (this fork)

Model management maintains the upstream directory: browse, fetch, select and test models by provider. Routing groups remain the single place for public model IDs, upstream bindings and selection strategies, with chat, image generation/editing and single-member groups supported. Fetching or enabling an upstream model does not create a public ID.

Accounts and provider groups also offer upstream discovery. Custom channels select allowed models per Key group. In account settings, open Credentials and choose View credential details to read, copy or hide saved credentials without filling the replacement input. The mobile account sheet offers the same view. Reading requires an administrator session or the environment management Key; ordinary gateway Keys cannot read it. Hiding, leaving the view or closing clears the displayed values.

1. On Accounts, click Add custom channel (also available under Add account → API template), choose an API provider or template, and enter the API URL and named Key groups. Each group accepts multiple keys, with Keys and Supported models managed in separate sections. You can save a channel without selected models and configure them later. Fetch models for one group or choose Fetch models for all groups, then select and confirm the models. Fetching a list does not select models automatically; groups without selected models and disabled groups do not forward requests.
2. In Routing → Create routing group, enter a name and public model ID, choose Chat or Image, then select fetched upstream models by account provider and choose participating accounts. Use one member for a single model or multiple members for multiple channels. A public ID may equal an upstream ID; only saved groups reserve public IDs. Members and nested groups must have the same type.
3. Create, edit or view a gateway Key separately, then use Allowed scope in the list to choose allowed channels and public models independently. Selection panels support search, a selection preview and confirmation. Both restrictions apply together. An empty channel selection allows all channels; an empty model selection allows all published models. Deleting a channel preserves existing Key restrictions.
4. Manage subscriptions and install or import the proxy kernel on the Proxies page. Subscription nodes can serve accounts and proxy pools. Stopping the kernel or disabling a node does not make bound requests fall back to a direct connection.

Channels use a centered form with adjacent panels for Key editing and model selection. Choices require enabled accounts with credentials and permission for the upstream model. Client and gateway Key model lists contain only enabled groups with usable upstreams. Unavailable existing Key restrictions are retained without widening access.

### Routing migration during upgrades

Before upgrading, stop the container and back up the complete data directory, including the database and account encryption key. First startup atomically converts managed models and independent model routes into groups, preserving public ID casing, enabled state, account scope and strategies. Profiles without a published model become disabled drafts. Original model and route configuration is retained in the database configuration field `routingGroupsMigrationV1`; accounts and gateway Keys are unchanged. Restarts do not repeat migration. Corrupt input or duplicate names stop migration with an explicit error and leave the original configuration untouched. Use the complete pre-upgrade backup when rolling back to an older program.

The Routing page identifies developers and suggests groups for the same model across channels. Suggestions are not published by default. Enable automatic groups explicitly, or save and enable a custom group. Groups support hide/restore, copy, ordering, import and export. Copies and imports start disabled. Exports omit account IDs and rules tied to local directories; review channel and account scopes before enabling an import.

Strategies include order, rotate, smart, least-used, pace, free, fast, weight, manual and provider priority. Members can use selected accounts or all accounts of a channel, nested groups and model patterns. Rules support token counts, images, reasoning effort, client, intent, compact requests, time zones and directories. Intent and automatic effort require a classifier and make an additional upstream call; timeout or invalid output falls back to normal routing.

Preview accepts request conditions and shows matching rules, preferred targets and skip reasons without sending requests or advancing rotation. First-content timeout switches upstreams only before any content is emitted; strict affinity never changes accounts. New groups can configure a transient-error wait budget, while old groups retain their waiting behavior. On mobile, open More → Routing. Disabled groups or groups without eligible accounts are absent from client and Key model lists. Key model and channel restrictions always apply.

Order tries the first eligible member and advances only after a failure that permits fallback; it does not distribute successive requests across all members. If an upstream returns HTTP 200 but no meaningful content, set First content timeout (for example, 20 seconds). Zero disables that deadline and may leave the request waiting until the client disconnects. Transient failure wait 0 means a 60-second retry budget after failure, not a first-content deadline per member. Turn affinity off to start each request at the head; use rotation to alternate members between requests. Routing never switches upstream after content starts.

## Contents

- [Which form to pick](#which-form-to-pick)
- [Desktop (Windows / macOS / Linux)](#desktop-windows--macos--linux)
- [Server (Windows / Linux, headless)](#server-windows--linux-headless)
- [Docker](#docker)
- [Verification and client setup](#verification-and-client-setup)
- [Network access](#network-access)
- [Mobile](#mobile)

## Which form to pick

Releases ship the artifacts below; pick the row that matches your machine:

| Form | Artifact | Interface | Notes |
| --- | --- | --- | --- |
| **Windows desktop** | `Agent2API_<version>_x64-setup.exe` | App window | NSIS installer, installs to `C:\\Program Files\Agent2API` by default, needs administrator approval |
| **macOS desktop** | `Agent2API_<version>_universal.dmg` | App window | Universal binary (Apple Silicon and Intel each built, then merged); macOS 10.15+ |
| **Linux desktop** | `Agent2API_<version>_amd64.deb` or `Agent2API_<version>_amd64.AppImage` | App window | deb installs system-wide (needs webkit2gtk-4.1 / gtk3); the AppImage is a single self-contained file that runs on any distro |
| **Windows server** (no GUI) | `agent2api-server-windows-amd64.zip` | **Browser panel** | Command-line install, registered as a Windows service — see [Server](#server-windows--linux-headless) |
| **Linux server** (no GUI) | `agent2api-server-linux-<arch>.tar.gz` | **Browser panel** | Command-line install, run under systemd; the same package is also the in-container update payload |
| **Docker** | `ghcr.io/shifuf/agent2api:latest` | **Browser panel** | amd64 / arm64 images — see [Docker](#docker) |

> Which one: **you have a desktop** (want the tray, launch-at-login, local login-state import) → the desktop app;
> **the server has no graphical interface** (Windows Server / a Linux box) → the server package;
> **you already run Docker** → the image.
>
> The desktop form needs a graphical session and **cannot be installed on a headless server**.
> The server package links no WebView / GTK at all: one executable plus a `ui/` directory is everything it needs.

## Desktop (Windows / macOS / Linux)

**Desktop apps** (Windows / macOS / Linux) simply launch after installation — **no Node or any other runtime required**; the gateway runs inside the app process and stays in the tray.

1. First launch starts the local gateway (port 3065) inside the app process and opens the main window. If an older version's data directory or data files are found, a dialog walks you through the migration.
2. Click "Add account" on the Accounts page, pick a provider and follow the dialog: sign in or fill in credentials (web login / SMS code / pasted credentials / importing this machine's desktop login state).
3. Set your OpenAI client's `base_url` to `http://127.0.0.1:3065/v1` and put anything in `api_key` (for example `sk-local`; the server does not check it while authentication is disabled).

Closing the window minimizes to the tray by default and the gateway keeps forwarding in the background; to quit for real, right-click the tray icon and choose "Exit".

> **First launch on macOS**: the app inside the dmg is neither code-signed nor notarized (signing needs a paid Apple Developer account — see `.github/workflows/build.yml`), so Gatekeeper blocks the first launch. Allow it once under "System Settings → Privacy & Security" and it opens normally afterwards.
>
> **Linux desktop notes**: the tray needs `libayatana-appindicator3` (most desktops ship it; install `libayatana-appindicator3-1` if the tray icon does not appear, then restart). An AppImage needs the executable bit before its first run (`chmod +x`; the app sets it automatically when you pick "Open installer"). Updates: deb goes through the system installer (it asks for your password once), while an AppImage is upgraded by replacing the file.
>
> **Desktop differences**: "import desktop login state" for AutoClaw and ChatGLM (智谱清言) is Windows-only (it reads Windows DPAPI ciphertext, so that section is hidden on macOS / Linux); the others (Raccoon / CatPaw / Cline) read plaintext files under `HOME` and work on all three platforms. Tray, launch-at-login, network access and web-panel hosting are supported on macOS / Linux too.

## Server (Windows / Linux, headless)

For **servers without a graphical interface** (Windows Server, Linux boxes, cloud instances). The artifacts are one and the same `agent2api-server` binary: no window, no tray, no WebView / GTK linkage, and no Node or any other runtime at run time. The command only **installs**; everything after that (accounts, keys, reports) happens in the browser panel.

The service runs as a system service: launched at boot, restarted automatically after a crash, no console in the background.

### Windows Server

Download `agent2api-server-windows-amd64.zip`, unpack it and open PowerShell **as administrator**:

```powershell
Expand-Archive agent2api-server-windows-amd64.zip -DestinationPath C:\agent2api-pkg
cd C:\agent2api-pkg
.\install-service.ps1
```

The script installs the program to `C:\Agent2API`, puts data in `C:\ProgramData\Agent2API`, registers a Windows service named `Agent2API` (`LocalSystem`, starts at boot), adds a firewall inbound rule, then starts it.

```powershell
# Custom location and port
.\install-service.ps1 -InstallDir D:\apps\agent2api -DataDir D:\data\agent2api -Port 8080

# Day-to-day management
Get-Service Agent2API
Restart-Service Agent2API
Stop-Service Agent2API

# Uninstall (keeps data); add -Purge to delete program and data together
.\install-service.ps1 -Uninstall
```

**One-click updates**: standard Windows service installations offer “One-click update” under Settings → Updates. After confirmation, the server package is downloaded and independently verified against the official digest. A temporary updater stops the service, waits for file handles to close, backs up and replaces files, and starts it again. The page refreshes after confirming the new service version; accounts, settings and data are preserved.

**Existing installations / manual upgrade**: extract the new server package into a new directory and run `install-service.ps1` once as administrator. It preserves registered install and data paths, ports, environment settings and the service account by default. Only explicit options such as the port override existing values; directory migration is separate. Subsequent upgrades can use the panel.

Only SYSTEM and administrators can write program files. Update work files are under `<install directory>\.service-update`; no persistent service is added. Set `AGENT2API_WINDOWS_UPDATE=0` in the service environment to disable the entry. Custom service accounts, directory links, network paths and external job-managed deployments remain manual without automatic elevation. Replacement failures restore old files; startup failures retain logs and backups without rolling back the database.

> **Two Windows-specific traps that the script already handles**:
> a service process's working directory is `C:\Windows\system32`, not the folder the exe lives in — the UI directory is located from the exe path, so it is unaffected; the data directory is written explicitly into the service's registry entry as `AGENT2API_PROXY_HOME` (without it, data would land under LocalSystem's `C:\Windows\system32\config\systemprofile`, where nobody would ever find it).
> A service has no console, so logs also go to the file `C:\ProgramData\Agent2API\logs\server.log`.

### Linux (systemd)

```bash
tar -xzf agent2api-server-linux-amd64.tar.gz
cd agent2api-server-linux-amd64      # or whatever the unpacked directory is called
sudo bash install.sh
```

The script runs the service under your **current login account** by default (no dedicated non-login account is created; it picks the invoking `sudo` user, or `root` when run directly as root, and you can pass `sudo bash install.sh --user <username>` to target another existing login account). It installs the program to `/opt/agent2api`, puts data in `/var/lib/agent2api`, writes config to `/etc/agent2api/agent2api.env`, and installs the systemd unit with `enable + start`.

Write access is restricted to the data directory and that user's home directory (the program directory, system paths, and other users' homes remain read-only). This enables **remote client account switching, remote client configuration, MCP/Skill installation, and direct usage collection** out of the box. For fully isolated deployments, use Docker instead.

```bash
# Upgrade (keeps data and config; old binary is backed up as .bak; legacy isolated installs auto-migrate to your login account)
sudo bash install.sh --upgrade

# Uninstall (keeps data); add --purge to delete data and config (never deletes personal login users)
sudo bash install.sh --uninstall

# Day-to-day management
systemctl status agent2api
systemctl restart agent2api
journalctl -u agent2api -f
```

Launch at boot, automatic restart after a crash (`Restart=always`) and graceful shutdown on SIGTERM (it waits for in-flight requests, so long-lived SSE connections are not cut off) are all preconfigured. After editing `/etc/agent2api/agent2api.env`, run `systemctl restart agent2api` to apply it.

> **systemd one-click updates**: standard installations include a restricted update helper. Click “One-click update” and confirm to download, independently verify official checksums, back up and replace files, restart and confirm the new service. The service account, accounts, and settings are preserved, and program files stay root-owned.
>
> Legacy installations using the isolated `agent2api` account can still use one-click updates; to migrate automatically to your current login account and unlock remote client features, download a new server package and run `sudo bash install.sh --upgrade` once from the extracted directory (all accounts and settings are preserved). Unmanaged custom service accounts or paths are not overwritten; keep using your existing deployment procedure. Set `AGENT2API_SYSTEMD_UPDATE=0` to hide the panel entry, or disable `agent2api-updater.socket` to disable the helper. `AGENT2API_SELF_UPDATE` remains Docker-only; do not enable it on bare metal.
>
> The helper uses a local socket, not a network port. Release policies and checksums come only from the official website. Set `HTTPS_PROXY` in `/etc/agent2api/updater.env` if independent verification needs a proxy. Replacement failures restore the old files. If the new service cannot be confirmed ready, recovery files remain in `/opt/agent2api/.before-update-*` and failure is reported; the database is never rolled back automatically.

### After installing

`/` is the public homepage. `/shifufadmin` is the only web sign-in page for administrators. If you set `AGENT2API_PANEL_PORT`, use that port in the URL below.

```
http://<server-ip>:3065/shifufadmin
```

1. Sign in with the administrator account if one exists. With a configured gateway key and no administrator, the default is a Key form that accepts a valid unrestricted key for browser access. If neither is configured, standard authentication shows the registration form. In that case, setting `AGENT2API_ALLOW_NO_KEY=1` opens the management panel directly at `/shifufadmin`. You can still register an administrator at `/shifufadmin?setup=1`.
2. Once logged in, create a client API key on the "Gateway Keys" page or use an existing key
3. Point your client's `base_url` at `http://<server-ip>:3065/v1` and use the selected gateway key as `api_key`

While no administrator exists, including after a reset, use the registration link or open `/shifufadmin?setup=1` directly. The public `POST /api/panel/setup` endpoint keeps its existing registration checks and requires no prior gateway-key validation.

> ⚠️ **`/v1/*` refuses service until a key exists** (fail-closed). That is deliberate: the server form binds `0.0.0.0`, and exposing upstream quota to the whole network without a key is not acceptable.

### Unattended deployment

Both the administrator and the gateway key can be preset with environment variables, skipping the manual browser steps:

| Variable | Description |
| --- | --- |
| `AGENT2API_ADMIN_USER` + `AGENT2API_ADMIN_PASSWORD` | Preset the administrator (password in plain text, converted to bcrypt at startup); `AGENT2API_ADMIN_PASSWORD_HASH` takes a ready-made hash instead |
| `AGENT2API_PROXY_API_KEY` | Preset a gateway key, skipping "create the first one in the panel". With no administrator, the Key sign-in form appears by default |
| `AGENT2API_PROXY_HOME` | Data directory |
| `AGENT2API_HOST` / `AGENT2API_PROXY_PORT` | Listen address (default `0.0.0.0`) / port (default `3065`) |
| `AGENT2API_TLS_CERT` / `AGENT2API_TLS_KEY` | Paths to the PEM certificate chain and unencrypted private key. Set both to serve the gateway and panel over HTTPS on their existing ports. Leave both empty for HTTP. A missing half or a load error prevents startup. |
| `AGENT2API_TRUSTED_PROXIES` | Comma-separated trusted reverse-proxy IP/CIDR allowlist (e.g. `127.0.0.1/32,10.0.0.0/8`). Empty by default (forwarding headers are ignored); when the direct peer matches, the client IP is resolved right-to-left from `X-Forwarded-For` |
| `AGENT2API_GATEWAY_MAX_BODY_BYTES` | Maximum inference request body size in bytes (positive integer, unlimited by default). Larger requests return HTTP 413. |
| `AGENT2API_PANEL_PORT` | Split the panel onto its own port: the management plane listens there and the main port only serves `/v1/*` |
| `AGENT2API_ALLOW_NO_KEY` | Set to `1` to turn fail-closed off (private networks only) |
| `AGENT2API_LOG_FILE` | Log file path, default `{data directory}/logs/server.log` |
| `AGENT2API_VERBOSE` | Set to `1` for debug logging |
| `AGENT2API_BUN_PATH` | Absolute path to a local Bun executable (1.2.0+) for third-party script plugins; takes precedence over UI settings |
| `AGENT2API_AGY_MAX_POOLED_PROCS` | Upper bound of the Antigravity `agy acp` idle process pool (default `4`, range 0–64; `0` closes idle processes immediately after use) |
| `AGENT2API_AGY_IDLE_TTL_SECS` | Idle timeout before reclaiming Antigravity `agy acp` processes (seconds, default `180`, range 10–3600) |

**HTTPS**

- The same port now accepts only HTTPS. Plain HTTP connections close without a redirect. Change `http://` to `https://` in browser bookmarks, AI clients and the mobile app. For local agents using `https://127.0.0.1`, the client must trust the certificate and the certificate must cover that IP.
- The server checks both files every 30 seconds. On Unix, send `SIGHUP` for an immediate check. Only a matching pair takes effect on new connections. Failed reloads keep the previous certificate and retry without interrupting existing connections. In Docker, mount the entire certificate directory read-only (e.g. `./certs:/tls:ro`) so the container sees files replaced during renewal.
- On Linux, `install.sh` runs the systemd service as the current login user by default. If that account cannot read Certbot’s `/etc/letsencrypt/live` or `archive` directories, deploy the chain and key after each renewal to a dedicated directory the service can read, such as `/etc/agent2api/tls`. Restrict read access to the key. Only HTTPS mode handles `SIGHUP`. In HTTP mode the signal terminates the process by default.

On Linux put them in `/etc/agent2api/agent2api.env`; on Windows edit the service registry key `HKLM\SYSTEM\CurrentControlSet\Services\Agent2API\Environment` (`install-service.ps1` writes the basic settings and preserves existing configuration on reruns, changing only settings explicitly supplied as parameters).

> **Accounts cannot be preset**: they need a QR scan / SMS code / pasted credentials, which the upstream protocols decide, so there is no way around it. For bulk deployment, copy a fully configured **data directory** over (the SQLite database and `account.key` live side by side), and the accounts move with it.

**Trae response completeness check (desktop / server / Docker)**: enabled by default. Only when investigating compatibility false positives, set `AGENT2API_TRAE_NO_REQUIRE_TERMINAL=1` in the gateway process environment (`true`, `yes` and `on` are also accepted), then restart the gateway so the plugin inherits the new environment. Disabling it may once again accept partial replies without an upstream completion signal as successful; remove the variable and restart to restore the check. This switch requires the provider plugin package containing this fix.

## Docker

This fork has removed its GitHub Actions workflows. Build the image from the source directory of the desired release. Check the published version before using a tag from `ghcr.io/shifuf/agent2api`.

```bash
docker build -t agent2api:local .
```

The repository Compose file accepts `AGENT2API_IMAGE` (default `ghcr.io/shifuf/agent2api`) and `AGENT2API_VERSION` (default `latest`). These select the image and are not passed to the application. Pull and deploy:

```bash
docker compose up -d --pull always --no-build
AGENT2API_VERSION=beta docker compose up -d --pull always --no-build
```

```bash
docker run -d --name agent2api --restart unless-stopped \
  -p 3065:3065 -v ./data:/data \
  ghcr.io/shifuf/agent2api:latest
```

Open `http://<host>:3065/shifufadmin` and follow the administrator, Key or registration mode described above. Once signed in, manage client keys on the "Gateway Keys" page. `http://<host>:3065/v1` is the OpenAI-compatible endpoint (it refuses to forward until the first key exists). All state (SQLite database / config / logs) lives in the `./data` volume.

Compose users (images are published for amd64 and arm64):

```yaml
services:
  agent2api:
    image: ghcr.io/shifuf/agent2api:latest
    container_name: agent2api
    restart: unless-stopped
    ports:
      - "3065:3065"
    volumes:
      - ./data:/data
```

Environment variables (all optional):

| Variable | Description |
| --- | --- |
| `AGENT2API_ADMIN_USER` + `AGENT2API_ADMIN_PASSWORD` | Preset the admin account and password (password in plain text, hashed at startup). With no administrator, use the registration link or `/shifufadmin?setup=1` |
| `AGENT2API_PANEL_PORT` | Serve the panel (UI + `/api/*`) on its own port; map only the main port publicly to keep the management plane internal (bind the panel port as `127.0.0.1:3066:3066`) |
| `AGENT2API_HOST` / `AGENT2API_PROXY_PORT` | Listen address (default `0.0.0.0`) / port (default `3065`) |
| `AGENT2API_TLS_CERT` / `AGENT2API_TLS_KEY` | Paths to the PEM certificate chain and unencrypted private key. Set both to serve the gateway and panel over HTTPS on their existing ports. Leave both empty for HTTP. A missing half or a load error prevents startup. |
| `AGENT2API_TRUSTED_PROXIES` | Comma-separated trusted reverse-proxy IP/CIDR allowlist (e.g. `127.0.0.1/32,10.0.0.0/8`). Empty by default (forwarding headers are ignored); when the direct peer matches, the client IP is resolved right-to-left from `X-Forwarded-For` |
| `AGENT2API_GATEWAY_MAX_BODY_BYTES` | Maximum inference request body size in bytes (positive integer, unlimited by default). Larger requests return HTTP 413. |
| `AGENT2API_ALLOW_NO_KEY` | Set to `1` to serve `/v1` without any key — private networks only |
| `AGENT2API_CAPTCHA_ENABLED` | Login-page human verification widget: `1` enabled (default), `0` disabled |
| `TZ` | Container process time zone (default `Asia/Shanghai`). Daily report / request-log day boundaries, account warm-up, credit daily report, key usage & limiter windows and log retention all follow it. Outside China set it explicitly (e.g. `UTC`); changing it shifts all those day boundaries |
| `AGENT2API_SELF_UPDATE` | In-container update entry: this fork defaults to `0`; update by pulling your own image with Compose. Configure your own Release source before explicitly enabling it with `1` |
| `AGENT2API_IMAGE_CACHE_MB` | Upper bound of the in-memory download cache for generated images (MiB, default `128`, range 8–4096). Invalid or out-of-range values fall back to the default |
| `AGENT2API_IMAGE_COMPRESS_CACHE_MB` | Upper bound of the in-memory cache for compressed session images (MiB, default `128`, range 8–4096, same rules) |
| `AGENT2API_AGY_MAX_POOLED_PROCS` | Upper bound of the Antigravity `agy acp` idle process pool (default `4`, range 0–64; `0` closes idle processes immediately after use) |
| `AGENT2API_AGY_IDLE_TTL_SECS` | Idle timeout before reclaiming Antigravity `agy acp` processes (seconds, default `180`, range 10–3600) |

The image and repository Compose file default to `TZ=Asia/Shanghai`. Override it through the Compose `.env` file or `docker run -e TZ=UTC`. On Linux, you can follow the host time zone by mounting `/etc/localtime:/etc/localtime:ro` and setting `TZ=:/etc/localtime`. An explicit named `TZ` takes precedence over that mount. Keep the existing time zone when upgrading to preserve report and log day boundaries.

Software and plugin updates check versions and download packages only through the [Agent2API website](https://agent2api.dev/downloads). Custom update sources and GitHub accelerators are no longer supported, and no GitHub token is required. Select an outbound proxy for website access in Update settings.

Build from source: clone this repository and run `docker compose up -d --build --pull never`. The Dockerfile installs dependencies from lockfiles and rebuilds the UI. The final image contains the gateway and panel, without the Node or Rust toolchains.

### Migrating an upstream container to this fork

Verify that you can pull the chosen image or adapt the commands to use a local build. This example assumes Linux, a container named `agent2api` created with `docker run`, port mapping `3065:3065`, `AGENT2API_PROXY_HOME=/data`, and the bind mount `/www/server/panel/data:/data`. Check your actual mount first; the current directory does not tell you where the original `./data` resolved:

```bash
docker inspect --format '{{.Config.Image}}{{println}}{{range .Mounts}}{{println .Type .Source "->" .Destination}}{{end}}' agent2api
```

Preserve the whole data directory, including `agent2api.db`, any `-wal` / `-shm` files, `account.key`, `update-token.key`, `cloud-sync.key`, plugins and legacy configuration. If the old container sets `AGENT2API_ACCOUNT_KEY`, retain its exact value: a valid environment key takes precedence over `account.key`. Do not generate a replacement key. The commands save only this variable to a protected file without displaying it. Also retain any other custom environment variables, ports, networks and additional mounts.

The new container uses a copy in a separate directory; the original stays available to the old container. `/www/server/panel/data` may also belong to a server control panel, so do not move, overwrite or empty that directory. The copy and archive may contain unrelated files; protect the migration directory and key file as sensitive backups. Run the commands in a **root Bash** shell on the server and replace the image placeholder. Pull first, then stop the old container, copy and archive the data. Any failure stops the sequence. Allow space for both the copy and archive; downtime includes copying, backup and startup.

```bash
set -euo pipefail
umask 077
NEW_IMAGE='ghcr.io/shifuf/agent2api:sha-<PUBLISHED_FULL_40_CHARACTER_SHA>'
SOURCE_DATA='/www/server/panel/data'
test "$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Source}}{{end}}{{end}}' agent2api)" = "$SOURCE_DATA"
test -d "$SOURCE_DATA"
docker pull "$NEW_IMAGE"

STAMP=$(date +%Y%m%d-%H%M%S)
MIGRATION_DIR="/opt/agent2api/migrations/$STAMP"
FORK_DATA="$MIGRATION_DIR/data"
OLD_CONTAINER="agent2api-before-fork-$STAMP"
test ! -e "$MIGRATION_DIR"
mkdir -p "$FORK_DATA"
chmod 700 "$MIGRATION_DIR"
printf '%s\n' "$OLD_CONTAINER" > "$MIGRATION_DIR/old-container-name.txt"
docker inspect --format 'container={{.Id}} image={{.Config.Image}} imageId={{.Image}}' agent2api > "$MIGRATION_DIR/container-image.txt"
docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' agent2api |
  sed -n '/^AGENT2API_ACCOUNT_KEY=/p' > "$MIGRATION_DIR/account-key.env"

docker stop --time 60 agent2api
cp -a -- "$SOURCE_DATA/." "$FORK_DATA/"
tar --numeric-owner -cpf "$MIGRATION_DIR/data-before-fork.tar" -C "$FORK_DATA" .
tar -tf "$MIGRATION_DIR/data-before-fork.tar" >/dev/null
docker rename agent2api "$OLD_CONTAINER"
docker run -d --name agent2api --restart unless-stopped \
  -p 3065:3065 \
  --env-file "$MIGRATION_DIR/account-key.env" \
  -e AGENT2API_SELF_UPDATE=0 \
  -e AGENT2API_CAPTCHA_ENABLED=1 \
  -v "$FORK_DATA:/data" \
  "$NEW_IMAGE"
printf 'old_container=%s\nmigration_dir=%s\n' "$OLD_CONTAINER" "$MIGRATION_DIR"
```

Keep the printed `migration_dir`. If copying or archiving fails, the old container has not yet been renamed: run `docker start agent2api` to restore service before investigating the backup failure. Do not continue with the replacement commands. Keeping the old container also preserves its writable layer; if the panel previously updated it in place, this restores the original program more accurately than pulling its old image tag.

After startup, check `/health` and verify accounts, credentials, gateway Keys, plugins and routing groups in the panel. Accounts and Keys are retained; existing managed public models migrate into routing groups as described above. The upstream directory manages sources without publishing them. Review the migration in Routing and create or enable groups as needed, retaining the original client model IDs. Verify a real request with an existing Key; health alone does not establish restored service. For later upgrades, keep mounting `data` inside the printed migration directory and retain `AGENT2API_SELF_UPDATE=0`.

To roll back, replace the migration-directory placeholder with the recorded path. Stop the new container, then start the preserved old container. Its original data has not been upgraded by the fork, so no database needs to be overwritten:

```bash
set -euo pipefail
MIGRATION_DIR='/opt/agent2api/migrations/<MIGRATION_TIMESTAMP>'
OLD_CONTAINER=$(cat "$MIGRATION_DIR/old-container-name.txt")
docker container inspect "$OLD_CONTAINER" >/dev/null
STAMP=$(date +%Y%m%d-%H%M%S)
if docker container inspect agent2api >/dev/null 2>&1; then
  docker stop --time 60 agent2api
  docker rename agent2api "agent2api-fork-stopped-$STAMP"
fi
docker rename "$OLD_CONTAINER" agent2api
docker start agent2api
```

Keep the old container, original data directory, `data-before-fork.tar` and `account-key.env`. Do not run both instances together. If you instead upgrade the original directory in place, rollback requires the complete pre-upgrade data and original key, as well as the old program: schema 22 in `3.3.0-beta.5/.6`, for example, upgrades to schema 24 in `3.4.2`, and older programs reject newer databases. For Compose, likewise stop the service, back up and copy data to a separate directory, then update the image, data mount and `AGENT2API_SELF_UPDATE`; retain the original Compose configuration for rollback.

### Memory usage

The gateway in the image (Linux targets) ships with the jemalloc allocator built in. Over long uptimes and under concurrent multi-account forwarding it fragments far less than the system allocator, so RSS no longer creeps upward — the single most common way a small machine gets dragged down or OOM-killed.

On small machines, cap the container's memory: when it goes over, the kernel kills the process and `restart: unless-stopped` brings it back, which shows up as one restart instead of taking the host (or other services on it) down.

```bash
# docker run
docker run -d --name agent2api --restart unless-stopped --memory=1g \
  -p 3065:3065 -v ./data:/data \
  ghcr.io/shifuf/agent2api:latest
```

For compose, add `mem_limit: 1g` to the service (a commented example is in `docker-compose.yml`); on swarm or `docker compose --compatibility`, use `deploy.resources.limits.memory`. Treat 1g as a starting point and tune it to your concurrency.

Both in-memory image caches can be shrunk with environment variables (128 MiB each by default): `AGENT2API_IMAGE_CACHE_MB` (download cache for generated images) and `AGENT2API_IMAGE_COMPRESS_CACHE_MB` (cache of compressed session images). Invalid or out-of-range values fall back to the default and never prevent startup.

glibc allocator tuning such as `MALLOC_ARENA_MAX=2` only matters for builds **without** jemalloc (older images, a self-compiled server, desktop); this image no longer needs it.

**Web panel capability notes** (these stem from having no local desktop client): web login (WorkBuddy / Qoder / Cline), SMS codes and pasted credentials work fully; web logins that need a callback on this machine (AutoClaw / CatPaw / Accio / CodeArts / Trae) and "import desktop login state" are unavailable — use pasted credentials instead. A desktop app with "expose the web management panel" turned on shows the same differences in a browser: one interface, one set of rules.

### In-container updates (optional)

This fork defaults to `AGENT2API_SELF_UPDATE=0`. Update with `docker compose up -d --pull always --no-build`, retaining `./data`. The running code then matches the image tag and your maintained features are not replaced with an upstream Release.

If you need in-place container updates, explicitly set `AGENT2API_SELF_UPDATE=1` and point `WORKBUDDY_UPDATE_REPO` / `WORKBUDDY_UPDATE_API_BASE` at your own release source. The panel downloads `agent2api-server-linux-<arch>.tar.gz`, verifies `.sha256`, replaces the executable and `ui/`, then relies on the restart policy to start the new process.

The same `agent2api-server-linux-<arch>.tar.gz` is also the installer package for the [Linux server](#linux-systemd): its `agent2api-server` and `ui/` entries are exactly what the update chain reads by name, and it additionally ships `install.sh` / `agent2api.service` / `agent2api.env.example`. The update chain only reads the first two (the rest are discarded — see `selfupdate::extract_bundle`), so one artifact serves both purposes: unpack and replace inside a container, unpack and run `install.sh` on a bare-metal host.

Be aware of the trade-off: after an in-container update the image tag and the version actually running **drift apart** (`docker inspect` still reports the old tag), and `docker compose pull && up -d` rebuilds the container back to the version baked into the image. If you want pinned versions, leave this entry point off.

## Verification and client setup

Once the gateway is up, use curl to confirm connectivity (put any name that actually exists in `GET /v1/models` into `model`):

```bash
curl http://127.0.0.1:3065/health
curl http://127.0.0.1:3065/v1/models

curl http://127.0.0.1:3065/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"deepseek-v4.1-flash","messages":[{"role":"user","content":"Hello"}],"stream":true}'
```

Client example (Python SDK):

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:3065/v1", api_key="sk-local")
resp = client.chat.completions.create(
    model="deepseek-v4.1-flash",     # whichever provider owns it — see GET /v1/models
    messages=[{"role": "user", "content": "Hello"}],
)
print(resp.choices[0].message.content)
```

**Pages running in a browser** (a self-built web UI, …) that call this endpoint with `fetch` hit a cross-origin preflight rejection — the gateway does **not** answer CORS by default, so the preflight lands on the API-key check and gets a 401. Two ways out: ① turn on "Security → Gateway CORS" in Settings (origin `*`; with `*` any web page could drive your local gateway, so set a "Gateway Key" too); ② make the page same-origin — serve it from a small local static server that reverse-proxies `/v1` to `127.0.0.1:3065`.

<a id="lan-access"></a>

## Network access

The desktop app listens only on `127.0.0.1` by default. Under "Settings → Gateway → Network access", enable "Allow other devices to access the gateway" to listen on all IPv4 interfaces (`0.0.0.0`). **This does not restrict access to the LAN or automatically expose the gateway to the internet**; actual reachability depends on routing, port forwarding, and firewall settings. The UI displays separate API and web management addresses for this machine. Use an address reachable from the connecting device; the displayed address does not guarantee public internet access. A panel administrator must be registered first. Management endpoints require an admin session or gateway key; API calls require an enabled gateway key, with a default key created automatically if needed. The web management panel is off by default. Either switch requires an app restart.

Desktop packages include the web panel's `ui/` resources. Enabling "Also expose the web management panel" lets devices that can reach the gateway open the panel in a browser and sign in. Its access scope is the same as the gateway's. Disabling it only stops serving the web UI; API forwarding and local desktop management remain available. **The desktop window uses its own local session and does not require a separate web sign-in**; browser access requires an administrator account.

### Reverse proxy (Nginx)

When exposing the panel or gateway behind Nginx, increasing `proxy_read_timeout` alone is not enough:

- **Disable buffering and gzip for `/api/panel/events`**: the server sends a heartbeat every 15 seconds and sets `X-Accel-Buffering: no` plus `Cache-Control: no-cache, no-store, no-transform`, but if Nginx has `gzip on` (or an upstream CDN/proxy buffers or compresses responses), small SSE chunks can still be held in the buffer until the frontend times out and reconnects.
- **Forward `/health` as-is**: the web panel periodically checks `/health` for its JSON status payload. If a proxy blocks, rewrites, or omits `/health`, the top banner will repeatedly report that the server is disconnected. In split-port deployments (`AGENT2API_PANEL_PORT`), the panel port also serves `/health` (versions `3.6.3` and earlier did not mount `/health` on the panel port, so older deployments must proxy `location = /health` to the gateway port).
- **Preserve real client IPs (opt-in)**: by default, the gateway uses only the direct TCP peer address and ignores `X-Forwarded-For` / `X-Real-IP` to prevent header spoofing. Behind Nginx or another reverse proxy, set `AGENT2API_TRUSTED_PROXIES` on the gateway process (for example `127.0.0.1/32` on the same host, or your container/proxy CIDR; multi-hop chains are stripped right-to-left across trusted entries, and `X-Real-IP` is intentionally not used alone). Add only proxy addresses you control.

Reference configuration:

```nginx
location / {
    proxy_pass http://127.0.0.1:3065;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $http_connection;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
}

# Panel SSE stream: disable buffering and gzip so heartbeats flush immediately
location = /api/panel/events {
    proxy_pass http://127.0.0.1:3065;
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_buffering off;
    proxy_cache off;
    gzip off;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
}
```

> If another CDN, WAF, or reverse proxy sits in front of Nginx, disable response buffering and compression for `/api/panel/events` (and `/v1/` streaming endpoints) there as well.

## Mobile

There are three forms — pick what you need:

| Form | How to install | Good for |
| --- | --- | --- |
| **Browser / PWA** | Open `/m` in a phone browser; optionally "Add to Home Screen" | Quick look, nothing to install, the easiest option on iPhone |
| **Android APK** | Install `Agent2API-<version>.apk` from [Downloads](https://agent2api.dev/downloads) or Release | Home-screen icon, full screen, multiple servers |
| **iOS IPA** | Install `Agent2API-<version>.ipa` from [Downloads](https://agent2api.dev/downloads) or Release (unsigned — you re-sign it) | Home-screen icon, full screen |

All three run the same UI code. The difference is who serves the page: the PWA is served by the gateway (so "also expose the web management panel" must be on), while the APK / IPA ship the UI inside the package (so they can start the UI offline and do not need that switch).

### Prerequisites (by form)

**Desktop (Windows / macOS / Linux)**: enable network access first. Browser / PWA use also requires the web management panel.

1. "Settings → Gateway → Network access → Allow other devices to access the gateway" — lets other devices connect, subject to network and firewall settings. Register a panel administrator first; a default gateway key is created automatically if no enabled key exists.
2. "Settings → Gateway → Network access → also expose the web management panel" — serves the `ui/` static folder. **Required for the browser / PWA form** (`/m` is served by the gateway, so it returns 404 while this switch is off). **The APK / IPA do not need it** (the UI is inside the package), but they still need switch 1 — otherwise the gateway only listens on `127.0.0.1` and the phone cannot reach it.

Both require a restart to take effect.

**Server / Docker**: no extra switches — both forms already listen on all adapters and serve `ui/` by default (`AGENT2API_UI_DIR=/app/ui` is hard-coded in the Dockerfile). You only need the container's or service's port to be reachable from the LAN. If you manually set `AGENT2API_HOST=127.0.0.1`, change it to `0.0.0.0`; if `AGENT2API_UI_DIR` points to a missing directory the panel returns 404 while the API keeps working.

### Open it on the phone (browser / PWA)

`http://<LAN IP of the machine running the gateway>:3065/m`

On desktop, that is the address shown in the settings pane above (for example `192.168.1.23`) — replace the trailing `/v1` with `/m`. For Docker / server use the host machine's LAN IP and the mapped port.

When authentication is required, you are redirected to `/shifufadmin?next=%2Fm` without a session and return to the mobile UI after signing in. Use the password if an administrator exists. With a configured key and no administrator, the default Key form accepts a valid unrestricted key. With neither, standard authentication shows the registration form. If neither is configured and `AGENT2API_ALLOW_NO_KEY=1` is set, `/m` opens the mobile management page directly. To create an administrator, use the registration link or `/shifufadmin?setup=1&next=%2Fm`.

### Install the APK (Android)

On first launch you get a "Servers" screen. Three steps:

1. Tap "Add" and enter the gateway's `IP or domain:port` (e.g. `192.168.1.23:3065`). The scheme may be `http://` or `https://` (http is assumed if omitted); without a port, http gets 3065 and https uses the standard 443;
2. Tap "Connect & save" — it probes the gateway first, so a wrong address or a gateway without network access is reported right there;
3. A login page appears. Enter this gateway's administrator account and password (if none exists yet, it becomes "Create admin account").

**Multiple servers**: tap "Add" again. Each server keeps its own sign-in — switching over does not require signing in again, and neither does switching back. The entry point is "Settings → Servers"; tap a row to switch to it. **The login page also has a "Switch server" link**, so after signing out (or being signed out) you don't have to log in first just to reach that list.

**Known limitations of the APK**:

- Without a scheme it uses a cleartext `http://` LAN address. The risk is "sniffable on the same LAN"; the gateway itself still requires administrator login. To remove it, give the gateway TLS (native HTTPS, a reverse proxy or a tunnel) and enter an `https://` address — the scheme is preserved as typed, and an invalid certificate makes the probe fail immediately.
- The UI follows the APK version, not the gateway. If a gateway upgrade adds new screens, you need a newer APK to see them; pure data changes are unaffected.

### Install the IPA (iOS)

`Agent2API-<version>.ipa` in the Release is **unsigned by default** — Apple does not let developers hand out installable apps freely, so an unsigned package has to be re-signed once with your own Apple ID. Three routes:

| Route | Requires | Validity |
| --- | --- | --- |
| **AltStore / SideStore / Sideloadly** | A computer (first time) + a free Apple ID | 7 days, re-sign afterwards |
| **Apple Developer Program** | $99/year, your own certificate and provisioning profile | 1 year |
| **App Store / TestFlight** | $99/year + review | Long term |

To sideload: drop the `.ipa` into AltStore (or SideStore), re-sign with your Apple ID, install. Free accounts are capped at 3 apps at a time and must be re-signed every 7 days.

**If you only want to check the gateway from an iPhone, just open `/m` in Safari and "Add to Home Screen"** — no IPA needed. It looks nearly identical to a native app and saves you the re-signing chore.

**Known limitations of the IPA**:

- **In-app updates link to download**: iOS does not allow an app to download and install executable code directly, so checking for updates in settings offers a "Download IPA" button (fetching the `.ipa` from the official CDN for re-signing with AltStore / SideStore or your own certificate) and a link to the official downloads page, instead of installing in-place like Android does. The PWA form updates through the Service Worker — just refresh.
- Cleartext `http://` gateways: `Info.plist` already relaxes ATS and declares the local-network usage. The first connection triggers an "allow local network" prompt — you must accept it, otherwise every request fails with no visible explanation.
- Everything else matches the APK: the UI follows the package version, and http is the default scheme.

### Add to home screen (browser / PWA)

Optional — gives you full screen with no address bar. The mobile UI offers the entry point under "Settings → Install as app":

- **Android / Chrome**: tap "Add to Home Screen" in settings (opens the system install dialog); or use the menu → "Add to Home screen" / "Install app"
- **iOS / Safari**: Safari has no install API, so the settings page spells out the steps — Share → "Add to Home Screen"

Opening it from the home screen icon lands directly on the mobile home page. When already running in a standalone window, the settings page shows "Installed".

When a new version is available, a "Restart & update" bar floats at the bottom: after a gateway upgrade the new UI is already downloaded, and one tap switches to it (ignoring it is fine too — it takes effect on the next open).

> **Why no store package**: the mobile UI always talks to a gateway running on **another machine** (the gateway needs to read that machine's client logins and write its config files — it cannot run on a phone). It is fundamentally "remote access to an HTTP service", and the browser is the right carrier: same-origin auth, no install, and it upgrades together with the gateway. The PWA form adds full screen and a home-screen icon, so it feels like a native app; the APK / IPA package that same UI to get a standalone icon and an offline shell.
>
> **Service Worker (offline shell) only works over `https` or `localhost`**: LAN access uses `http://<IP>`, where browsers do not provide SW, so the mobile UI will not open while offline. That is a browser security restriction, not a missing feature — in normal use the gateway is online, so it does not matter.

### What it can and cannot do

| Feature | Mobile support |
| --- | --- |
| Reports and records | Reports, account status, balances, request logs and runtime logs |
| Accounts and check-in | Add accounts with provider-supported browser login, SMS or credentials; enable/disable, rename, select proxies, refresh credentials, clear rate limits, delete, check in and view history; administrators can reveal saved credentials |
| Upstream models | Fetch and enable catalogs; manage custom-channel Key groups and models; explicitly select an account and gateway Key for online tests; separate upstream-model and testing/pricing views |
| Gateway Keys | Create, edit, copy, enable/disable and delete; configure channel/model allowlists while retaining hidden saved restrictions |
| Proxies and subscriptions | Manage and test HTTP / SOCKS5 proxies, nodes and groups; add, edit, refresh and import subscriptions; sync Clash Verge endpoints; download, import and start/stop the kernel on the gateway machine |
| Routing | Create, edit, share, import and preview routing groups; configure special requests and error handling |
| Assistant and chat | Full assistant conversations, images/files, tool calls, history and explicit Key selection; the upstream chat view is also available; selected-Key permissions still apply |
| Plugins and scheduled tasks | Full plugin management page; create, edit, enable/disable and run instances of installed task plugins; author script plugins on desktop or the full web panel |
| Privacy and settings | Full privacy masking, words/rules, fingerprint sanitization and previews; conditional prompts, client identification, branding and login settings; forwarding retry and timeout parameters |
| Cloud sync | Configure WebDAV / S3, test connections, inspect remote snapshots, upload, download and import the sync key |
| Desktop or full web panel still required | Local-client login imports, client takeover configuration, raw account credential/full rate-limit editing, individual reward claims, complete model capability editing, port and data-retention settings |

The desktop sidebar has an "Open on phone" entry at the bottom that leads to the same page.

### Plugin and scheduled-task runtimes

The plugin page installs compatible Magpie / OpenCode v1 packages directly and displays the Bun 1.4.2 download status. The runtime is downloaded and verified when needed; plugins share one Bun process. This provides full installation and execution. The old QEMU diagnostic flow for community archives no longer applies.

Scheduled tasks use embedded QuickJS; no separate Node.js or Bun installation is needed. Scripts can use full HTTP within the domains declared by the plugin. Every redirect is checked, and local or private-network destinations are blocked. Notifications require both a plugin declaration and user permission. Tasks use the instance's selected proxy; proxy failure never falls back to a direct connection. Review configuration and permissions before enabling or running a task.

### Recovering the account key from WebDAV or S3

Cloud sync installs the remote key only if no local account key exists. A matching `account.key` or valid `AGENT2API_ACCOUNT_KEY` stays unchanged. A different key is refused to protect local data excluded from the snapshot. Restore into a new data directory or use an encrypted full backup to migrate; do not delete the original key.

### Optional panel login methods: OAuth and Cloudflare Turnstile

The upstream interface is under Settings → Account → Third-party login on desktop and Settings → Third-party login (OAuth) on mobile. Register an administrator first, then configure Google/GitHub client credentials and the panel's public address. For a reverse proxy, use a fixed HTTPS address and register the shared callback shown: `/api/panel/oauth/callback`. Bind accounts or configure a verified Google email / GitHub username allowlist. Web login can redirect in the same tab; desktop shells and mobile apps can open an external browser, poll the result and exchange a short-lived, single-use ticket for an admin session. This flow is independent of the legacy configuration below.

Legacy settings remain under Settings → Account → Existing login settings on desktop, with corresponding editors retained in mobile settings. Legacy OAuth still requires a controlled fixed HTTPS origin, `/api/panel/oauth/{google|github}/callback`, and explicit binding from an admin browser cookie on that origin. Only Google `sub` / numeric GitHub `id` authorizes access; matching email does not. Changing the origin or client ID clears the binding. Legacy flows do not deliver login tickets to native shells, APKs or cookie-blocking proxies; use a password or configure the upstream entry separately. Settings and bindings are not migrated or overwritten between the two flows. OAuth, captcha settings and branding writes require an admin session; an ordinary gateway Key cannot configure login methods.

The upstream Settings → Account → Bot verification panel, also available on mobile, supports ALTCHA or same-origin Turnstile with separate desktop/web switches. Enter the actual widget hostnames in Turnstile's allowlist. Legacy captcha settings stay active until upstream captcha provider settings are saved; saving those selects the new provider configuration. Changing only the desktop/web switches does not select a provider. The separate-static-site procedure below applies only to legacy Turnstile under Existing login settings.

The default ALTCHA verifier needs no external service. Turnstile requires a **separate HTTPS static site you control**. Do not use the panel or gateway hostname, proxy its API, set panel cookies, or store credentials on that site.

1. Download the HTML from `/api/panel/turnstile-widget` on the panel. Serve it unchanged at `/turnstile-widget.html` on the static site as `text/html`, allowing the panel to embed it. The panel download URL is not the iframe URL.
2. Create a Turnstile widget in Cloudflare. Allow the **static site's hostname**, not the panel's. Clients must reach the static site and `challenges.cloudflare.com`; the gateway must reach the latter over HTTPS.
3. Keep an admin session open. Under Settings → Account → Existing login settings → Login verification method, select Turnstile and enter the site key, secret key and static site's `https://hostname` (no port or path). Enable the captcha switch for this deployment and test password login in a private window.

The server requires successful verification, the exact static hostname and `action=agent2api_panel`. Network or validation failures never bypass verification or fall back to ALTCHA. Use the existing admin session to switch back. Cloudflare's public test secrets omit the required action; they cannot validate production login.

## Xingchi session continuation and Turn Guard

In Plugins → Gateway extensions → Xingchi session continuation · Turn Guard, select existing accounts and save. Turn compaction supports Responses, Chat Completions and Anthropic. Above 85 turns, checkpoint mode keeps at least 30 recent turns and handoff mode at least 12. Token compaction supports Responses only, with a default budget of 260000 and a fold step of 50000.

The 3.6.10 server hotfix uses the original MIT-licensed [xingchi-turn-guard v1.2.0](https://github.com/q80480305/xingchi-turn-guard/tree/30bcbcadda9373ce6117608cc4834d90439ecaed) algorithm. Existing switches and account selections carry over, and new settings use defaults. Only the outgoing copy is changed. Summaries have a character limit and can omit historical details. Logs record the strategy, turn counts and checkpoint.
