use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::BTreeMap;

const SECONDS_PER_MINUTE: i64 = 60;
const MINUTES_PER_HOUR: f64 = 60.0;

#[derive(Debug, Clone, Copy)]
pub struct Energy {
    pub cpu_wh: f64,
    pub gpu_wh: f64,
    pub other_wh: f64,
}

#[derive(Debug)]
pub struct Totals {
    pub wh: f64,
    pub since: Option<i64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct SeriesPoint {
    pub ts: i64,
    pub watts: f64,
}

#[derive(Debug, PartialEq)]
pub struct Day {
    pub day: String,
    pub wh: f64,
    pub minutes: i64,
}

#[derive(Debug, PartialEq)]
pub struct Month {
    /// `YYYY-MM` in local time.
    pub month: String,
    pub wh: f64,
    pub minutes: i64,
}

/// Everything ever measured; days and months newest first.
#[derive(Debug)]
pub struct History {
    pub wh: f64,
    pub since: Option<i64>,
    pub days: Vec<Day>,
    pub months: Vec<Month>,
}

/// The running local month and its borders in unix seconds.
#[derive(Debug)]
pub struct MonthSpan {
    pub month: String,
    pub start: i64,
    pub end: i64,
}

/// Watt-hours and minutes per local day (`YYYY-MM-DD`).
type DaySums = BTreeMap<String, (f64, i64)>;

/// Sums of all rows before `until`, so polling never reads them again.
#[derive(Default)]
struct Closed {
    until: Option<i64>,
    days: DaySums,
}

// Every query a poll runs is bounded by `ts`, so it searches the primary key.
const TOTALS_SQL: &str = "SELECT COALESCE(SUM(cpu_wh), 0), COALESCE(SUM(gpu_wh), 0),
        COALESCE(SUM(other_wh), 0), MIN(ts)
 FROM minutes WHERE ts >= ?";
const SERIES_SQL: &str = "SELECT ts, (cpu_wh + gpu_wh + other_wh) * ? AS watts
 FROM minutes WHERE ts >= ? ORDER BY ts";
const DAYS_SQL: &str = "SELECT date(ts, 'unixepoch', 'localtime') AS day,
        SUM(cpu_wh + gpu_wh + other_wh), COUNT(*)
 FROM minutes WHERE ts >= ? AND ts < ? GROUP BY day";
const SINCE_SQL: &str = "SELECT MIN(ts) FROM minutes WHERE ts >= ?";

/// Creates the database's directory (0700) and file (0600) and tightens existing
/// ones, WAL side files included. On non-unix this only creates the directory.
/// An existing directory is only tightened when we own it, so a `DB_PATH` like
/// `/tmp/power.db` never changes `/tmp`.
pub fn prepare_storage(path: &str) -> std::io::Result<()> {
    let path = std::path::Path::new(path);
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
        let private = |p: &std::path::Path, mode| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
        };
        if let Some(dir) = dir {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let ours = file.metadata()?.uid();
        if let Some(dir) = dir {
            if std::fs::metadata(dir)?.uid() == ours {
                private(dir, 0o700)?;
            }
        }
        private(path, 0o600)?;
        for suffix in ["-wal", "-shm"] {
            let mut side = path.as_os_str().to_owned();
            side.push(suffix);
            match private(std::path::Path::new(&side), 0o600) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        match dir {
            Some(dir) => std::fs::create_dir_all(dir),
            None => Ok(()),
        }
    }
}

/// Energy log: one row per minute, in watt-hours.
pub struct Store {
    conn: Connection,
    closed: Closed,
}

impl Store {
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS minutes (
               ts INTEGER PRIMARY KEY, -- unix seconds, start of the minute
               cpu_wh REAL NOT NULL,
               gpu_wh REAL NOT NULL,
               other_wh REAL NOT NULL
             );",
        )?;
        Ok(Self {
            conn,
            closed: Closed::default(),
        })
    }

    pub fn add(&mut self, time_ms: i64, energy: Energy) -> rusqlite::Result<()> {
        let seconds = time_ms.div_euclid(1000);
        // The clock jumped back into summed-up days: sum them again.
        if self.closed.until.is_some_and(|until| seconds < until) {
            self.closed = Closed::default();
        }
        self.conn
            .prepare_cached(
                "INSERT INTO minutes (ts, cpu_wh, gpu_wh, other_wh) VALUES (?, ?, ?, ?)
                 ON CONFLICT (ts) DO UPDATE SET
                   cpu_wh = cpu_wh + excluded.cpu_wh,
                   gpu_wh = gpu_wh + excluded.gpu_wh,
                   other_wh = other_wh + excluded.other_wh",
            )?
            .execute(params![
                seconds - seconds.rem_euclid(SECONDS_PER_MINUTE),
                energy.cpu_wh,
                energy.gpu_wh,
                energy.other_wh
            ])?;
        Ok(())
    }

    pub fn totals_since(&self, time_ms: i64) -> rusqlite::Result<Totals> {
        self.conn
            .prepare_cached(TOTALS_SQL)?
            .query_row([time_ms.div_euclid(1000)], |row| {
                let (cpu, gpu, other): (f64, f64, f64) = (row.get(0)?, row.get(1)?, row.get(2)?);
                Ok(Totals {
                    wh: cpu + gpu + other,
                    since: row.get(3)?,
                })
            })
    }

    pub fn series_since(&self, time_ms: i64) -> rusqlite::Result<Vec<SeriesPoint>> {
        let mut stmt = self.conn.prepare_cached(SERIES_SQL)?;
        let rows = stmt.query_map(params![MINUTES_PER_HOUR, time_ms.div_euclid(1000)], |row| {
            Ok(SeriesPoint {
                ts: row.get(0)?,
                watts: row.get(1)?,
            })
        })?;
        rows.collect()
    }

    /// Adds the rows with `from <= ts < to` to `days`.
    fn add_days(&self, days: &mut DaySums, from: i64, to: i64) -> rusqlite::Result<()> {
        let mut stmt = self.conn.prepare_cached(DAYS_SQL)?;
        let mut rows = stmt.query([from, to])?;
        while let Some(row) = rows.next()? {
            let sums = days.entry(row.get(0)?).or_default();
            sums.0 += row.get::<_, f64>(1)?;
            sums.1 += row.get::<_, i64>(2)?;
        }
        Ok(())
    }

    /// Totals per day and month, with `day_limit` days listed. Only the rows since the
    /// last local midnight before `now_ms` are read, except on the first call.
    // shortcut: rows edited by another program or a changed timezone show after a restart.
    pub fn history(&mut self, now_ms: i64, day_limit: usize) -> rusqlite::Result<History> {
        let midnight = self.day_start(now_ms)?;
        let from = self.closed.until.unwrap_or(i64::MIN);
        if midnight > from {
            let mut days = self.closed.days.clone();
            self.add_days(&mut days, from, midnight)?;
            self.closed = Closed {
                until: Some(midnight),
                days,
            };
        }
        let mut days = self.closed.days.clone();
        self.add_days(&mut days, self.closed.until.unwrap_or(i64::MIN), i64::MAX)?;

        let mut months: Vec<Month> = Vec::new();
        for (day, &(wh, minutes)) in days.iter().rev() {
            let month = &day[..day.len() - "-DD".len()];
            match months.last_mut() {
                Some(last) if last.month == month => {
                    last.wh += wh;
                    last.minutes += minutes;
                }
                _ => months.push(Month {
                    month: month.to_string(),
                    wh,
                    minutes,
                }),
            }
        }
        Ok(History {
            wh: days.values().map(|(wh, _)| wh).sum(),
            since: self
                .conn
                .prepare_cached(SINCE_SQL)?
                .query_row([0], |row| row.get(0))?,
            days: days
                .into_iter()
                .rev()
                .take(day_limit)
                .map(|(day, (wh, minutes))| Day { day, wh, minutes })
                .collect(),
            months,
        })
    }

    /// Start of the local calendar day of `now_ms`, in unix seconds.
    fn day_start(&self, now_ms: i64) -> rusqlite::Result<i64> {
        self.conn
            .prepare_cached(
                "SELECT CAST(strftime('%s', ?, 'unixepoch', 'localtime', 'start of day', 'utc')
                 AS INTEGER)",
            )?
            .query_row([now_ms.div_euclid(1000)], |row| row.get(0))
    }

    pub fn month_span(&self, now_ms: i64) -> rusqlite::Result<MonthSpan> {
        self.conn
            .prepare_cached(
                "SELECT strftime('%Y-%m', ?1, 'unixepoch', 'localtime'),
                 CAST(strftime('%s', ?1, 'unixepoch', 'localtime', 'start of month', 'utc')
                   AS INTEGER),
                 CAST(strftime('%s', ?1, 'unixepoch', 'localtime', 'start of month', '+1 month',
                   'utc') AS INTEGER)",
            )?
            .query_row([now_ms.div_euclid(1000)], |row| {
                Ok(MonthSpan {
                    month: row.get(0)?,
                    start: row.get(1)?,
                    end: row.get(2)?,
                })
            })
    }

    /// Start of today, in unix milliseconds (SQLite knows the local timezone).
    pub fn local_midnight_ms(&self) -> rusqlite::Result<i64> {
        Ok(self.day_start(crate::sensors::now_ms())? * 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::now_ms;

    const MINUTE: i64 = 60_000;

    fn energy(cpu_wh: f64, gpu_wh: f64, other_wh: f64) -> Energy {
        Energy {
            cpu_wh,
            gpu_wh,
            other_wh,
        }
    }

    #[test]
    fn accumulates_energy_per_minute_and_sums_it() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(10 * MINUTE, energy(1.0, 2.0, 3.0)).unwrap();
        store
            .add(10 * MINUTE + 5000, energy(1.0, 0.0, 0.0))
            .unwrap();
        store.add(11 * MINUTE, energy(1.0, 1.0, 1.0)).unwrap();

        assert_eq!(store.totals_since(0).unwrap().wh, 10.0);
        assert_eq!(store.totals_since(11 * MINUTE).unwrap().wh, 3.0);
        assert_eq!(store.totals_since(11 * MINUTE).unwrap().since, Some(660));
        assert_eq!(
            store.series_since(0).unwrap(),
            vec![
                SeriesPoint {
                    ts: 600,
                    watts: 420.0
                },
                SeriesPoint {
                    ts: 660,
                    watts: 180.0
                }
            ]
        );
        assert_eq!(store.history(now_ms(), 5).unwrap().days[0].minutes, 2);
    }

    #[test]
    fn empty_store_has_zero_totals_and_no_since() {
        let store = Store::open(":memory:").unwrap();
        let totals = store.totals_since(0).unwrap();
        assert_eq!((totals.wh, totals.since), (0.0, None));
    }

    #[test]
    fn minutes_a_day_apart_roll_over_into_separate_days() {
        let mut store = Store::open(":memory:").unwrap();
        let day = 24 * 60 * MINUTE;
        for d in 0..3 {
            store
                .add(10 * day + d * day, energy(1.0, 0.0, 0.0))
                .unwrap();
        }
        let days = store.history(now_ms(), 2).unwrap().days; // newest first, limited
        assert_eq!(days.len(), 2);
        assert!(days[0].day > days[1].day);
        assert!(days.iter().all(|d| d.minutes == 1 && d.wh == 1.0));
    }

    #[test]
    fn local_midnight_is_at_most_a_day_before_now() {
        let store = Store::open(":memory:").unwrap();
        let midnight = store.local_midnight_ms().unwrap();
        let elapsed = now_ms() - midnight;
        assert!((0..=25 * 60 * MINUTE).contains(&elapsed), "{elapsed}");
    }

    #[test]
    fn reopens_an_existing_database_unchanged() {
        let path = std::env::temp_dir().join(format!("power-meter-test-{}.db", std::process::id()));
        let path_str = path.to_str().unwrap();
        Store::open(path_str)
            .unwrap()
            .add(MINUTE, energy(1.0, 1.0, 1.0))
            .unwrap();
        let reopened = Store::open(path_str).unwrap();
        assert_eq!(reopened.totals_since(0).unwrap().wh, 3.0);
        drop(reopened);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{path_str}{suffix}"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn storage_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let tmp = std::env::temp_dir().join(format!("power-meter-perm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("data");
        let db = dir.join("power.db");
        let db_str = db.to_str().unwrap();

        prepare_storage(db_str).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&db), 0o600);

        // Existing loose permissions (and WAL side files) are tightened.
        let wal = dir.join("power.db-wal");
        std::fs::write(&wal, "").unwrap();
        for p in [&dir, &db, &wal] {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        prepare_storage(db_str).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&db), 0o600);
        assert_eq!(mode(&wal), 0o600);
        Store::open(db_str).unwrap();
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// Unix milliseconds of a local date and time.
    fn local_ms(store: &Store, local: &str) -> i64 {
        let sql = "SELECT CAST(strftime('%s', ?, 'utc') AS INTEGER)";
        let seconds: i64 = store
            .conn
            .query_row(sql, [local], |row| row.get(0))
            .unwrap();
        seconds * 1000
    }

    /// The pre-cache queries: full scans, the reference for `history`.
    fn scanned(store: &Store) -> (f64, Vec<Day>) {
        let sql = "SELECT date(ts, 'unixepoch', 'localtime') AS day,
                   SUM(cpu_wh + gpu_wh + other_wh), COUNT(*)
                   FROM minutes GROUP BY day ORDER BY day DESC";
        let mut stmt = store.conn.prepare(sql).unwrap();
        let days = stmt.query_map([], |row| {
            Ok(Day {
                day: row.get(0)?,
                wh: row.get(1)?,
                minutes: row.get(2)?,
            })
        });
        let days = days.unwrap().map(Result::unwrap).collect();
        (store.totals_since(0).unwrap().wh, days)
    }

    #[test]
    fn cached_history_matches_a_full_scan_across_dst_and_month_borders() {
        let mut store = Store::open(":memory:").unwrap();
        // Hourly rows over both European DST switches, polled while they arrive.
        for first in ["2026-03-27 00:00", "2026-10-23 00:00"] {
            let start = local_ms(&store, first);
            for hour in 0..24 * 12 {
                let time = start + hour * 60 * MINUTE;
                store.add(time, energy(0.5, 0.25, 0.125)).unwrap();
                if hour % 5 == 0 {
                    let history = store.history(time, usize::MAX).unwrap();
                    let (wh, days) = scanned(&store);
                    assert_eq!((history.wh, history.days), (wh, days));
                    assert_eq!(history.months.iter().map(|m| m.wh).sum::<f64>(), wh);
                }
            }
        }
        let history = store.history(now_ms(), 30).unwrap();
        let months: Vec<&str> = history.months.iter().map(|m| m.month.as_str()).collect();
        assert_eq!(months, ["2026-11", "2026-10", "2026-04", "2026-03"]);
        assert_eq!(history.since, store.totals_since(0).unwrap().since);
    }

    #[test]
    fn past_days_are_read_once_until_the_clock_jumps_back() {
        let mut store = Store::open(":memory:").unwrap();
        let old = local_ms(&store, "2026-05-01 12:00");
        let now = local_ms(&store, "2026-05-03 12:00");
        store.add(old, energy(1.0, 0.0, 0.0)).unwrap();
        assert_eq!(store.history(now, 30).unwrap().wh, 1.0);

        // Changed behind the store's back: not noticed, so not read again.
        store
            .conn
            .execute("UPDATE minutes SET cpu_wh = 100", [])
            .unwrap();
        assert_eq!(store.history(now, 30).unwrap().wh, 1.0);

        // A write into a summed-up day sums everything again.
        store.add(old + MINUTE, energy(1.0, 0.0, 0.0)).unwrap();
        assert_eq!(store.history(now, 30).unwrap().wh, 101.0);
    }

    #[test]
    fn poll_queries_search_by_time_instead_of_scanning() {
        let store = Store::open(":memory:").unwrap();
        for sql in [TOTALS_SQL, SERIES_SQL, DAYS_SQL, SINCE_SQL] {
            let mut stmt = store
                .conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let params = vec![0; stmt.parameter_count()];
            let plan: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(params), |row| row.get(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let plan = plan.join("; ");
            assert!(
                plan.contains("SEARCH minutes USING INTEGER PRIMARY KEY"),
                "{plan}"
            );
            assert!(!plan.contains("SCAN"), "{plan}");
        }
    }

    #[test]
    fn month_span_follows_local_borders_including_dst() {
        let store = Store::open(":memory:").unwrap();
        let span = store
            .month_span(local_ms(&store, "2026-03-31 23:59"))
            .unwrap();
        assert_eq!(span.month, "2026-03");
        assert_eq!(span.start * 1000, local_ms(&store, "2026-03-01 00:00"));
        assert_eq!(span.end * 1000, local_ms(&store, "2026-04-01 00:00"));
    }
}
