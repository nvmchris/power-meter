#!/usr/bin/env sh
# Build power-meter and install it as a systemd user service so it counts all the time
# (starts at boot when lingering is enabled: loginctl enable-linger "$USER").
set -eu

PROJECT_DIR=$(cd "$(dirname "$0")/.." && pwd)
command -v cargo >/dev/null || { echo "cargo not found in PATH" >&2; exit 1; }
BIN="$PROJECT_DIR/target/release/power-meter"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"

(cd "$PROJECT_DIR" && cargo build --release)
mkdir -p "$UNIT_DIR"
cat > "$UNIT_DIR/power-meter.service" <<EOF
[Unit]
Description=Power Meter (counts the computer's electricity use)

[Service]
WorkingDirectory=$PROJECT_DIR
# Loopback only: the dashboard has no login. Reach it over the tailnet with
# `tailscale serve --bg --tcp 8104 tcp://127.0.0.1:8104`.
Environment=HOST=127.0.0.1
EnvironmentFile=-$PROJECT_DIR/.env
ExecStart=$BIN
Restart=on-failure

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload
systemctl --user enable power-meter.service
systemctl --user restart power-meter.service # also picks up a changed unit
systemctl --user is-active power-meter.service
