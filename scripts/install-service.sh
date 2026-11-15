#!/usr/bin/env sh
# Install power-meter as a systemd user service so it counts all the time
# (starts at boot when lingering is enabled: loginctl enable-linger "$USER").
set -eu

PROJECT_DIR=$(cd "$(dirname "$0")/.." && pwd)
NODE=$(command -v node) || { echo "node not found in PATH" >&2; exit 1; }
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"

mkdir -p "$UNIT_DIR"
cat > "$UNIT_DIR/power-meter.service" <<EOF
[Unit]
Description=Power Meter (counts the computer's electricity use)

[Service]
WorkingDirectory=$PROJECT_DIR
EnvironmentFile=-$PROJECT_DIR/.env
ExecStart=$NODE $PROJECT_DIR/src/server.js
Restart=on-failure

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload
systemctl --user enable --now power-meter.service
systemctl --user is-active power-meter.service
