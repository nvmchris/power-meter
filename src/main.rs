mod config;
mod meter;
mod sensors;
mod store;

use axum::extract::State;
use axum::http::{header, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use config::Config;
use meter::{compute_power, watt_hours, Power};
use sensors::{discover_sources, now_ms, read_sample, Sample, Sources};
use serde::Serialize;
use std::io::ErrorKind;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use store::{Day, Energy, SeriesPoint, Store, Totals};
use tokio::net::TcpListener;
use tokio::time::{interval_at, sleep, Instant, MissedTickBehavior};

/// Resolved at build time, like the Node server resolved it relative to its own file.
const PUBLIC_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/public");
const STATIC_FILES: [(&str, &str, &str); 3] = [
    ("/", "index.html", "text/html; charset=utf-8"),
    ("/app.js", "app.js", "text/javascript; charset=utf-8"),
    ("/styles.css", "styles.css", "text/css; charset=utf-8"),
];
const MAX_GAP_SAMPLES: u64 = 5; // longer gaps mean the computer slept: don't count them
const HISTORY_HOURS: i64 = 24;
const HISTORY_DAYS: i64 = 30;
const MS_PER_HOUR: i64 = 3_600_000;
const PORT_RETRY: Duration = Duration::from_secs(5);
const WH_PER_KWH: f64 = 1000.0;

/// Everything the sampler and the request handler share.
struct Meter {
    config: Config,
    sources: Sources,
    state: Mutex<Inner>,
}

struct Inner {
    store: Store,
    previous: Sample,
    latest: Option<Power>,
}

type Shared = Arc<Meter>;

impl Meter {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn sample(&self) {
        let current = read_sample(&self.sources);
        let mut state = self.lock();
        let dt_sec = (current.t - state.previous.t) as f64 / 1000.0;
        let max_gap_sec = (MAX_GAP_SAMPLES * self.config.sample_ms) as f64 / 1000.0;
        if dt_sec > 0.0 && dt_sec <= max_gap_sec {
            let power = compute_power(&state.previous, &current, &self.sources, &self.config);
            let energy = Energy {
                cpu_wh: watt_hours(power.cpu_w, dt_sec),
                gpu_wh: watt_hours(power.gpu_w, dt_sec),
                other_wh: watt_hours(power.other_w, dt_sec),
            };
            if let Err(error) = state.store.add(current.t, energy) {
                eprintln!("could not store sample: {error}");
            }
            state.latest = Some(power);
        }
        state.previous = current;
    }

    fn status(&self) -> rusqlite::Result<Status<'_>> {
        let state = self.lock();
        let store = &state.store;
        let price = self.config.price_per_kwh;
        Ok(Status {
            now: state.latest.clone(),
            today: self.energy(store.totals_since(store.local_midnight_ms()?)?),
            total: self.energy(store.totals_since(0)?),
            price_per_kwh: price,
            currency: &self.config.currency,
            series: store.series_since(now_ms() - HISTORY_HOURS * MS_PER_HOUR)?,
            days: store
                .days(HISTORY_DAYS)?
                .into_iter()
                .map(|Day { day, wh, minutes }| DayStatus {
                    day,
                    wh,
                    minutes,
                    kwh: wh / WH_PER_KWH,
                    cost: wh / WH_PER_KWH * price,
                })
                .collect(),
        })
    }

    fn energy(&self, totals: Totals) -> EnergyStatus {
        let kwh = totals.wh / WH_PER_KWH;
        EnergyStatus {
            kwh,
            cost: kwh * self.config.price_per_kwh,
            since: totals.since,
        }
    }
}

#[derive(Serialize)]
struct EnergyStatus {
    kwh: f64,
    cost: f64,
    since: Option<i64>,
}

#[derive(Serialize)]
struct DayStatus {
    day: String,
    wh: f64,
    minutes: i64,
    kwh: f64,
    cost: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status<'a> {
    now: Option<Power>,
    today: EnergyStatus,
    total: EnergyStatus,
    price_per_kwh: f64,
    currency: &'a str,
    series: Vec<SeriesPoint>,
    days: Vec<DayStatus>,
}

/// Hardening headers: the page loads only its own files and cannot be framed.
const SECURITY_HEADERS: [(&str, &str); 4] = [
    (
        "content-security-policy",
        "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    ),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
];

async fn handle(state: State<Shared>, method: Method, uri: Uri) -> Response {
    let mut response = route(state, method, uri);
    for (name, value) in SECURITY_HEADERS {
        response.headers_mut().insert(
            header::HeaderName::from_static(name),
            header::HeaderValue::from_static(value),
        );
    }
    response
}

fn route(State(meter): State<Shared>, method: Method, uri: Uri) -> Response {
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = uri.path();
    if path == "/api/status" {
        return match meter.status().map(|status| serde_json::to_vec(&status)) {
            Ok(Ok(body)) => (
                [
                    (header::CONTENT_TYPE, "application/json"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                body,
            )
                .into_response(),
            _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    if let Some((_, file, content_type)) = STATIC_FILES.iter().find(|(p, _, _)| *p == path) {
        return match std::fs::read(format!("{PUBLIC_DIR}/{file}")) {
            Ok(body) => ([(header::CONTENT_TYPE, *content_type)], body).into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    (StatusCode::NOT_FOUND, "Not found").into_response()
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("{message}");
    std::process::exit(1)
}

/// Another instance (usually the background service) may already serve this port:
/// wait instead of crashing, so only one process ever counts energy.
async fn bind(config: &Config) -> TcpListener {
    let mut waiting = false;
    loop {
        match TcpListener::bind((config.host.as_str(), config.port)).await {
            Ok(listener) => return listener,
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                if !waiting {
                    println!("Port {} is in use, waiting for it to be free", config.port);
                }
                waiting = true;
                sleep(PORT_RETRY).await;
            }
            Err(error) => fail(error),
        }
    }
}

async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        return std::future::pending().await;
    };
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
}

// One thread is enough: this is a once-per-interval sampler plus a trivial dashboard.
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let config = Config::load(&|key| std::env::var(key).ok()).unwrap_or_else(|e| fail(e));
    let sources = discover_sources();
    if let Some(dir) = std::path::Path::new(&config.db_path).parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| fail(e));
    }
    let store = Store::open(&config.db_path).unwrap_or_else(|e| fail(e));
    let previous = read_sample(&sources);
    let meter: Shared = Arc::new(Meter {
        config,
        sources,
        state: Mutex::new(Inner {
            store,
            previous,
            latest: None,
        }),
    });

    let listener = bind(&meter.config).await;
    let cpu_source = if !meter.sources.rapl.is_empty() {
        "rapl"
    } else if !meter.sources.soc.is_empty() {
        "soc-sensor"
    } else {
        "estimate"
    };
    println!(
        "power-meter on http://{}:{}",
        meter.config.host, meter.config.port
    );
    println!(
        "CPU power: {cpu_source}, GPU sensors: {}",
        meter.sources.gpu.len()
    );

    meter.lock().previous = read_sample(&meter.sources);
    let period = Duration::from_millis(meter.config.sample_ms);
    let sampler = {
        let meter = Arc::clone(&meter);
        tokio::spawn(async move {
            let mut ticks = interval_at(Instant::now() + period, period);
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                meter.sample();
            }
        })
    };

    let app = Router::new()
        .fallback(handle)
        .with_state(Arc::clone(&meter));
    tokio::select! {
        result = axum::serve(listener, app) => {
            if let Err(error) = result { fail(error) }
        }
        () = shutdown_signal() => {}
    }
    sampler.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_headers_are_valid_header_values() {
        for (name, value) in SECURITY_HEADERS {
            header::HeaderName::from_static(name);
            header::HeaderValue::from_static(value);
        }
    }
}
