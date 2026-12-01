use rusqlite::{params, Connection};
use serde::Serialize;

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

#[derive(Debug)]
pub struct Day {
    pub day: String,
    pub wh: f64,
    pub minutes: i64,
}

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
        Ok(Self { conn })
    }

    pub fn add(&self, time_ms: i64, energy: Energy) -> rusqlite::Result<()> {
        let seconds = time_ms.div_euclid(1000);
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
        self.conn.query_row(
            "SELECT COALESCE(SUM(cpu_wh), 0), COALESCE(SUM(gpu_wh), 0),
                    COALESCE(SUM(other_wh), 0), MIN(ts)
             FROM minutes WHERE ts >= ?",
            [time_ms.div_euclid(1000)],
            |row| {
                let (cpu, gpu, other): (f64, f64, f64) = (row.get(0)?, row.get(1)?, row.get(2)?);
                Ok(Totals {
                    wh: cpu + gpu + other,
                    since: row.get(3)?,
                })
            },
        )
    }

    pub fn series_since(&self, time_ms: i64) -> rusqlite::Result<Vec<SeriesPoint>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT ts, (cpu_wh + gpu_wh + other_wh) * ? AS watts
             FROM minutes WHERE ts >= ? ORDER BY ts",
        )?;
        let rows = stmt.query_map(params![MINUTES_PER_HOUR, time_ms.div_euclid(1000)], |row| {
            Ok(SeriesPoint {
                ts: row.get(0)?,
                watts: row.get(1)?,
            })
        })?;
        rows.collect()
    }

    pub fn days(&self, limit: i64) -> rusqlite::Result<Vec<Day>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT date(ts, 'unixepoch', 'localtime') AS day,
                    SUM(cpu_wh + gpu_wh + other_wh) AS wh, COUNT(*) AS minutes
             FROM minutes GROUP BY day ORDER BY day DESC LIMIT ?",
        )?;
        let rows = stmt.query_map([limit], |row| {
            Ok(Day {
                day: row.get(0)?,
                wh: row.get(1)?,
                minutes: row.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// Start of the local calendar day, in unix milliseconds (SQLite knows the local timezone).
    pub fn local_midnight_ms(&self) -> rusqlite::Result<i64> {
        let seconds: i64 = self.conn.query_row(
            "SELECT CAST(strftime('%s', 'now', 'localtime', 'start of day', 'utc') AS INTEGER)",
            [],
            |row| row.get(0),
        )?;
        Ok(seconds * 1000)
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
        let store = Store::open(":memory:").unwrap();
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
        assert_eq!(store.days(5).unwrap()[0].minutes, 2);
    }

    #[test]
    fn empty_store_has_zero_totals_and_no_since() {
        let store = Store::open(":memory:").unwrap();
        let totals = store.totals_since(0).unwrap();
        assert_eq!((totals.wh, totals.since), (0.0, None));
    }

    #[test]
    fn minutes_a_day_apart_roll_over_into_separate_days() {
        let store = Store::open(":memory:").unwrap();
        let day = 24 * 60 * MINUTE;
        for d in 0..3 {
            store
                .add(10 * day + d * day, energy(1.0, 0.0, 0.0))
                .unwrap();
        }
        let days = store.days(2).unwrap(); // newest first, limited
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
}
