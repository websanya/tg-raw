# Self-hosted Bot API smoke test (#4)

## Specification

An opt-in Compose example with a pinned unofficial aiogram container of
the official tdlib server (verified binary reports Bot API 10.5), a small
non-root Rust test bot and isolated networks. Default is normal Bot API
polling. Separate local overlay adds --local, an explicit read-only auxiliary
files mount and optional webhook mode on a private HTTP route. Server state
is a separate volume. Neither service publishes a host port. Only the server
has an egress network; the bot uses the private HTTP endpoint. No user login
session, real credentials or deployments in CI.

The smoke bot accepts only a configured test chat. /ping checks native
receive/send, /raw checks tg-raw getMeFullInfo, a document captioned /file
checks getFile and streamed content up to 32 MiB (unknown sizes rejected before
requesting a download; the server may already have cached files) without storing or logging
payload. The ordinary and --local configurations must validate without real
secrets, the image binary version must match the reviewed compatibility
entry, and the locked sample must compile. CI downloads pinned images and Cargo dependencies but runs no live Telegram
tests; server checks use network-none containers and local synthetic fixtures. Authentic delivery, webhook registration and 2000 MB upload
need an isolated test token/server. No automatic deployment or migration.

Dependency updates are ordinary Dependabot PRs for pinned Compose and
Dockerfile images; the reviewed version/digest gate and test matrix must
pass before merge. Restore only from a stopped, version-compatible
backup; do not reuse modified state from an incompatible version.

## Before running

Use a dedicated BotFather test bot which is not served by another process, and
a test chat that you control. Obtain an application API ID/hash from
[my.telegram.org](https://my.telegram.org), not a user session token. No
phone/QR login or user session is required on the server.

Keep a mode-0600 env file outside the repository. Set the following values in
that file (no literal secrets in a shell command, test logs, or Git):

```dotenv
TELEGRAM_API_ID=<application API ID>
TELEGRAM_API_HASH=<application API hash>
BOT_TOKEN=<test bot token>
TEST_CHAT_ID=<your dedicated test chat ID>
```

Docker administrators can inspect container environment variables. Do not
share resolved Compose output, logs, file paths or state archives. Telegram
uses the bot token in directory names. Treat both state and files volumes
as secrets. This example trusts the one dedicated test bot and uses separate
volumes for state and auxiliary files; the local overlay shares only the
latter, including temporary files, read-only with the bot. Never share
a reusable production server volume with an unrelated bot or service.

From this directory, verify the configuration with fixture values first:

```sh
python3 check-example.py --runtime
```

Normal polling:

```sh
docker compose --env-file "$HOME/.config/tg-raw-smoke.env" -p tg-raw-smoke -f compose.yml up --build -d
```

For local file mode, first stop the existing test project (no volume deletion).
Run either normal mode OR local mode, not both:

```sh
docker compose --env-file "$HOME/.config/tg-raw-smoke.env" -p tg-raw-smoke -f compose.yml stop bot
docker compose --env-file "$HOME/.config/tg-raw-smoke.env" -p tg-raw-smoke -f compose.yml stop telegram-bot-api
docker compose --env-file "$HOME/.config/tg-raw-smoke.env" -p tg-raw-smoke -f compose.yml -f compose.local.yml up --build -d
```

To test private HTTP webhook mode in the local overlay, set BOT_MODE=webhook
in the external env file before starting. The listener binds internally at
port 8080, registers http://bot:8080/telegram and generates/verifies a random
Telegram secret token. The API server and bot share only the private network;
only the API service has egress. No host ports. Normal webhook mode needs a
server-accessible HTTPS endpoint; remote deployments require TLS and access
controls, not public exposure of port 8081. The example is not a production
reverse proxy.

Send /ping, /raw and a small document captioned /file in the configured test
chat. The bot replies with fixed acknowledgements and a byte count. In polling
mode it deletes the dedicated test bot's existing webhook without dropping
pending updates; do not use a production token. In webhook mode it registers
its own webhook. Only the test chat is handled. A 409 indicating another poller stops this
example without another acknowledgement; investigate before restarting. No exactly-once guarantee,
persistent business state, or automatic update/restart of production bots.

### Migrating a test token from the cloud

1. Stop the old poller or webhook consumer and verify no other process uses
   the token. If applicable delete the old webhook without dropping pending
   updates. Back up the application's own database separately.
2. Run [logOut](https://core.telegram.org/bots/api#logout) against the cloud
   Bot API for the test token. Wait for success before connecting locally.
   Avoid including the token in command arguments, screenshots or shell
   history. For example, with BOT_TOKEN already populated securely in the
   environment, pipe a curl config from stdin, use no verbose logging:

   ```bash
   (
   set -euo pipefail
   printf 'url = "https://api.telegram.org/bot%s/logOut"\nrequest = "POST"\n' "$BOT_TOKEN" |
     curl --silent --show-error --fail --config - | jq -e '.ok and .result'
   )
   ```

3. Switch one bot instance to the new endpoint and start the chosen profile.
   Check /ping, /raw, /file and a controlled shutdown/restart. Confirm queued
   updates and business actions independently. Telegram documents a 10-minute
   cloud login restriction after logOut; switching back is not instantaneous.
4. To return to cloud, stop the local consumer, remove any webhook without
   dropping pending updates, and log out from the local API before moving the
   token. Respect Telegram's cooldown and verify the cloud endpoint before
   resuming. For moving between local servers consult
   [close](https://core.telegram.org/bots/api#close): it requires removing the
   webhook and may return 429 during the first 10 minutes after launch.
   Do not use close for a routine same-server graceful image upgrade.

## Upgrade and rollback checklist

The compose and Dockerfile images are pinned. Dependabot opens review PRs,
not automatic upgrades. When bumping the root `tg-raw` crate version or
dependencies, also refresh the standalone lockfile with
`cargo update -p tg-raw --manifest-path examples/local-bot/Cargo.toml`. Before
approving a server image PR, inspect the
publisher recipe and immutable manifest, revise image-compatibility.json
only after verifying the claimed version, run check-example.py --runtime,
compile the locked bot image and test separate polling/webhook, getFile,
raw calls and a graceful exit with a disposable test token. Compare the
resulting server version with the target Bot API schema, and record
version/digest/architecture and what was tested. Do not approve solely because
the binary reports a familiar version.

Stop the bot, then gracefully stop the API service. Back up both named API
volumes from the same quiescent window with the exact current image digest,
version and checksums; use encrypted/private storage with restrictive
permissions. The volumes contain auth state and files whose names contain
credentials. Do not display archive listing in logs or attach backups to
issues. A private backup can be produced using the current pinned image,
network disabled, UID 101 and a read-only mount of each volume, e.g.:

```sh
(
set -euC
umask 077
# BACKUP_DIR must be a fresh directory; noclobber protects existing archives.
# BACKUP_DIR must be outside the repository; IMAGE is the exact current pinned image.
# Use the actual dedicated Compose project volume names, verified before use.
docker volume inspect tg-raw-smoke_api-state tg-raw-smoke_api-files > /dev/null
docker run --rm --network none --read-only --cap-drop ALL --user 101:101 \
  -v tg-raw-smoke_api-state:/var/lib/telegram-bot-api:ro \
  --entrypoint tar "$IMAGE" -C /var/lib/telegram-bot-api -czf - . > "$BACKUP_DIR/state.tgz"
docker run --rm --network none --read-only --cap-drop ALL --user 101:101 \
  -v tg-raw-smoke_api-files:/tmp/telegram-bot-api:ro \
  --entrypoint tar "$IMAGE" -C /tmp/telegram-bot-api -czf - . > "$BACKUP_DIR/files.tgz"
tar -tzf "$BACKUP_DIR/state.tgz" > /dev/null
tar -tzf "$BACKUP_DIR/files.tgz" > /dev/null
(cd "$BACKUP_DIR" && (command -v sha256sum > /dev/null && sha256sum state.tgz files.tgz || shasum -a 256 state.tgz files.tgz) > SHA256SUMS)
)
```

On failure, stop the upgraded bot/server, retain the failed volumes for private
inspection and restore copies of the pre-upgrade backups into two *new*
volumes initialized at the same container paths (same numeric owner 101).
Verify hashes and archive readability before restore. Use the previously
recorded compatible pinned digest and volume overrides, never downgrade an
already migrated state directory in place. Validate startup and the smoke
commands before resuming the sole consumer. Never delete original volumes
as part of rollback. Telegram-side updates/auth changes are not rolled back
by restoring disks. Actual data-format migration and rollback across versions
requires a separate test, not just the disposable volume restart check.

Large uploads up to 2000 MB in --local mode need a separate explicit opt-in
test with a trusted fixture and adequate disk/network resources. CI verifies
only image version, Compose invariants, offline listener startup with synthetic application values, disposable
volume archive/restore and the sample code/build. It does not authenticate to Telegram or run a real bot.

To restore a verified backup, choose fresh volume names that do not already
exist, create them, and stream the archives into their original paths in
the old pinned image (the image initializes ownership on new named volumes).
For example, after checking checksums and choosing NEW_STATE and NEW_FILES:

```sh
(
set -eu
[ "$NEW_STATE" != "$NEW_FILES" ] || { echo "Choose two different restore volumes" >&2; exit 1; }
(cd "$BACKUP_DIR" && (command -v sha256sum > /dev/null && sha256sum -c SHA256SUMS || shasum -a 256 -c SHA256SUMS))
if docker volume inspect "$NEW_STATE" > /dev/null 2>&1 || docker volume inspect "$NEW_FILES" > /dev/null 2>&1; then
  echo "Restore volume already exists; choose fresh names" >&2
  exit 1
fi
docker volume create "$NEW_STATE"
docker volume create "$NEW_FILES"
docker run --rm -i --network none --read-only --cap-drop ALL --user 101:101 \
  -v "$NEW_STATE:/var/lib/telegram-bot-api" --entrypoint tar "$IMAGE" \
  -C /var/lib/telegram-bot-api -xzf - < "$BACKUP_DIR/state.tgz"
docker run --rm -i --network none --read-only --cap-drop ALL --user 101:101 \
  -v "$NEW_FILES:/tmp/telegram-bot-api" --entrypoint tar "$IMAGE" \
  -C /tmp/telegram-bot-api -xzf - < "$BACKUP_DIR/files.tgz"
)
```

Use a private Compose override for the dedicated stopped project with
`volumes.api-state.external: true`, `volumes.api-state.name: NEW_STATE` and
the equivalent for `api-files`. Also override the API image to the exact
old reviewed digest. Validate the effective configuration before starting.
The automated offline restore test uses synthetic marker files only.
