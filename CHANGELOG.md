# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Energy and cost per month, with an estimate for the whole running month (#28).

### Fixed

- Polling no longer reads every stored minute: past days are summed once and cached (#28).

### Security

- The data directory is created 0700 and `power.db` (and its WAL files) 0600 on unix; existing ones are tightened at startup (an existing directory only if you own it).
- CI workflow runs with read-only `contents` permission.
- Update rusqlite to 0.43 (libsqlite3-sys 0.40, fixes RUSTSEC-2026-0459, bundled SQLite CVE).
- Send CSP, `X-Content-Type-Options`, `X-Frame-Options` and `Referrer-Policy` headers from the dashboard.

### Changed

- Dark purple and turquoise theme shared with the other homelab tools (#16).

## [1.0.0] - 2026-11-24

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

[Unreleased]: https://github.com/nvmchris/power-meter/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/nvmchris/power-meter/releases/tag/v1.0.0
