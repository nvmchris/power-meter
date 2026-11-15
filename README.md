# power-meter

Counts how much electricity this computer uses and shows it on a local dashboard:
live watts, kWh and cost for today and in total, a 24-hour chart and a per-day table.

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

Energy is only counted while the server is running. Gaps (off, suspended) are skipped.

RAPL is root-only by default. Optional, to enable it for normal users:

```bash
sudo scripts/enable-rapl.sh
```

## Install

Needs Linux and Node.js 24 or newer (uses the built-in `node:sqlite`).

```bash
npm install
```

## Run

```bash
npm start
```

Then open <http://127.0.0.1:8104>. Settings are environment variables, see
[.env.example](.env.example). Data is stored in `data/power.db`.

It also launches from project-hub.

## Test

```bash
npm test
npm run lint
```
