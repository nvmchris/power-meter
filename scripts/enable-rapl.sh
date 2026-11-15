#!/usr/bin/env sh
# Optional: let normal users read the CPU energy counters (RAPL), now and after
# every boot. Without this the meter uses the AMD SoC power sensor or an estimate.
# Note: readable RAPL counters are a (minor) side channel, which is why the
# kernel restricts them to root by default.
set -eu

RULE=/etc/udev/rules.d/70-power-meter-rapl.rules

[ "$(id -u)" -eq 0 ] || { echo "Run with sudo: sudo $0" >&2; exit 1; }

cat > "$RULE" <<'EOF'
ACTION=="add", SUBSYSTEM=="powercap", KERNEL=="intel-rapl:*", RUN+="/usr/bin/chmod 0444 /sys%p/energy_uj"
EOF

udevadm control --reload
udevadm trigger --subsystem-match=powercap --action=add
echo "Installed $RULE. Restart power-meter to use RAPL."
