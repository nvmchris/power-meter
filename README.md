# power-meter

Counts how much electricity this computer uses and shows it on a local dashboard:
live watts, kWh and cost for today and in total, a 24-hour chart, and tables per month and per day.

The running month also gets an estimate (from 24 hours of measurement on): the average rate
since the month's start, or since the first sample, carried on to the month's end. Past days
are summed once per start and cached, so restart the service after editing the database or
changing the timezone.

Owner: nvmchris

## How it measures

| Part            | Source                                                                   |
| --------------- | ------------------------------------------------------------------------ |
| CPU             | RAPL energy counter, else the AMD SoC power sensor, else a load estimate |
| Graphics card   | `amdgpu` hwmon sensor (`power1_average`)                                 |
| Everything else | fixed `BASE_WATTS` (mainboard, RAM, drives, fans), no sensor exists      |
| Power supply    | total divided by `PSU_EFFICIENCY`                                        |

The result is a good estimate of the power drawn from the wall, not an exact reading
(monitors and other devices are not included). For exact numbers, measure once with a
plug-in meter and adjust `BASE_WATTS` so the dashboard matches.

Energy is only counted while the server is running (see "Always on" below). Gaps (off, suspended) are skipped.

RAPL is root-only by default. Optional, to enable it for normal users:

```bash
sudo scripts/enable-rapl.sh
```

## Install

Needs Linux and a stable Rust toolchain (SQLite is bundled, a C compiler is required).

```bash
cargo build --release
```

## Run

```bash
cargo run --release
```

Then open <http://127.0.0.1:8104>. Settings are environment variables, see
[.env.example](.env.example). Data is stored in `data/power.db`.

### Always on

To count all the time, install it as a systemd user service (starts automatically,
restarts on failure; settings can go into a `.env` file in the project root):

```bash
scripts/install-service.sh
```

The script builds the release binary and installs a unit that runs it.

The service listens on 127.0.0.1 only, because the dashboard has no login. To open
it from your phone over Tailscale, run once:
`tailscale serve --bg --tcp 8104 tcp://127.0.0.1:8104`.

Remove it again with `systemctl --user disable --now power-meter`.

It is listed in project-hub as view-only (`"viewOnly": true`): the hub only opens it and
cannot start or stop it. If you run `cargo run --release` while the service is up, the second
instance just waits for the port, so energy is never counted twice.

## Test

```bash
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```
