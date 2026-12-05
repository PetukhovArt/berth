#!/bin/sh
set -eu

: "${BERTH_HUB_URL:?the hub sets BERTH_HUB_URL}"
: "${BERTH_HUB_TOKEN:?the hub sets BERTH_HUB_TOKEN}"
mkdir -p "$BERTH_DATA_DIR" "$BERTH_RUNTIME_DIR"
chmod 0700 "$BERTH_DATA_DIR" "$BERTH_RUNTIME_DIR"
rm -f "$BERTH_RUNTIME_DIR/daemon.sock" "$BERTH_RUNTIME_DIR/daemon.pid"

umask 077
node -e '
const fs = require("fs");
const path = process.argv[1];
let config = {};
try { config = JSON.parse(fs.readFileSync(path, "utf8")); } catch {}
config.hub_url = process.env.BERTH_HUB_URL;
config.hub_token = process.env.BERTH_HUB_TOKEN;
fs.writeFileSync(path, JSON.stringify(config, null, 2));
' "$BERTH_DATA_DIR/config.json"
unset BERTH_HUB_TOKEN BERTH_HUB_URL

if [ -n "${GH_TOKEN:-}" ]; then
  gh auth setup-git
fi

now=$(date +%s)
deadline=$(( ${BERTH_SANDBOX_DEADLINE:-0} / 1000 ))
left=$(( deadline - now ))
if [ "$left" -le 0 ]; then
  left=3600
fi

exec timeout --kill-after=30 "$left" berth daemon --foreground
