import { DatabaseSync } from 'node:sqlite';

const SECONDS_PER_MINUTE = 60;
const MINUTES_PER_HOUR = 60;

/** Energy log: one row per minute, in watt-hours. */
export function openStore(path) {
  const db = new DatabaseSync(path);
  db.exec(`
    PRAGMA journal_mode = WAL;
    CREATE TABLE IF NOT EXISTS minutes (
      ts INTEGER PRIMARY KEY, -- unix seconds, start of the minute
      cpu_wh REAL NOT NULL,
      gpu_wh REAL NOT NULL,
      other_wh REAL NOT NULL
    );
  `);

  const upsert = db.prepare(`
    INSERT INTO minutes (ts, cpu_wh, gpu_wh, other_wh) VALUES (?, ?, ?, ?)
    ON CONFLICT (ts) DO UPDATE SET
      cpu_wh = cpu_wh + excluded.cpu_wh,
      gpu_wh = gpu_wh + excluded.gpu_wh,
      other_wh = other_wh + excluded.other_wh
  `);
  const totals = db.prepare(`
    SELECT COALESCE(SUM(cpu_wh), 0) AS cpuWh, COALESCE(SUM(gpu_wh), 0) AS gpuWh,
           COALESCE(SUM(other_wh), 0) AS otherWh, MIN(ts) AS since
    FROM minutes WHERE ts >= ?
  `);
  const series = db.prepare(`
    SELECT ts, (cpu_wh + gpu_wh + other_wh) * ${MINUTES_PER_HOUR} AS watts
    FROM minutes WHERE ts >= ? ORDER BY ts
  `);
  const days = db.prepare(`
    SELECT date(ts, 'unixepoch', 'localtime') AS day,
           SUM(cpu_wh + gpu_wh + other_wh) AS wh, COUNT(*) AS minutes
    FROM minutes GROUP BY day ORDER BY day DESC LIMIT ?
  `);

  return {
    add(timeMs, { cpuWh, gpuWh, otherWh }) {
      const seconds = Math.floor(timeMs / 1000);
      upsert.run(seconds - (seconds % SECONDS_PER_MINUTE), cpuWh, gpuWh, otherWh);
    },
    totalsSince(timeMs) {
      const row = totals.get(Math.floor(timeMs / 1000));
      return { ...row, wh: row.cpuWh + row.gpuWh + row.otherWh };
    },
    seriesSince: (timeMs) => series.all(Math.floor(timeMs / 1000)),
    days: (limit) => days.all(limit),
    close: () => db.close(),
  };
}
