# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Security

- The installed service binds 127.0.0.1 instead of 0.0.0.0, so the
  unauthenticated dashboard is no longer open to the LAN (#12).

### Added

- Sampling of CPU and GPU power sensors with energy accumulated per minute in SQLite.
- Dashboard with live watts, kWh and cost for today and in total, a 24-hour chart and daily totals.
- Optional script to make the RAPL energy counters readable without root.
- `scripts/install-service.sh` to run the meter continuously as a systemd user service.
- A second instance waits for the port instead of crashing, so energy is never counted twice.

### Changed

- Ported the server from Node.js to Rust (axum, rusqlite) for a lower idle footprint; routes, JSON, settings and the `data/power.db` format are unchanged.
- The background service listens on all interfaces so the phone can open it via project-hub.
