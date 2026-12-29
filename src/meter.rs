use crate::config::Config;
use crate::sensors::{CpuTimes, Sample, Sources};
use serde::Serialize;

const MICRO: f64 = 1e6;
const SECONDS_PER_HOUR: f64 = 3600.0;
/// A shorter measurement misses the daily rhythm, so nothing is projected from it.
const MIN_PROJECTION_SECONDS: i64 = 24 * 3600;

/// Power draw between two samples, in watts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Power {
    pub cpu_w: f64,
    pub gpu_w: f64,
    pub other_w: f64,
    pub total_w: f64,
    pub cpu_source: &'static str,
}

/// Average watts between two readings of a RAPL energy counter that wraps at `max_uj`.
pub fn rapl_watts(prev_uj: f64, cur_uj: f64, max_uj: f64, dt_sec: f64) -> f64 {
    let delta_uj = if cur_uj >= prev_uj {
        cur_uj - prev_uj
    } else {
        cur_uj + max_uj - prev_uj
    };
    delta_uj / MICRO / dt_sec
}

/// CPU load (0-1) between two /proc/stat readings.
pub fn cpu_load(prev: CpuTimes, cur: CpuTimes) -> f64 {
    let total = cur.total - prev.total;
    if total <= 0.0 {
        return 0.0;
    }
    (1.0 - (cur.idle - prev.idle) / total).clamp(0.0, 1.0)
}

/// Estimated energy of a whole month: the average rate of the measured time so far
/// (from the month's start or the first sample) applied to the rest of the month.
pub fn projected_wh(wh: f64, start: i64, end: i64, since: i64, now: i64) -> Option<f64> {
    let measured = now - start.max(since);
    (measured >= MIN_PROJECTION_SECONDS)
        .then(|| wh + wh / measured as f64 * (end - now).max(0) as f64)
}

fn cpu_power(
    prev: &Sample,
    cur: &Sample,
    dt_sec: f64,
    sources: &Sources,
    config: &Config,
) -> (f64, &'static str) {
    let readings: Option<Vec<(f64, f64)>> = prev
        .rapl_uj
        .iter()
        .zip(&cur.rapl_uj)
        .map(|(p, c)| Some(((*p)?, (*c)?)))
        .collect();
    if let Some(readings) = readings.filter(|_| !sources.rapl.is_empty()) {
        let watts = sources
            .rapl
            .iter()
            .zip(readings)
            .map(|(domain, (p, c))| rapl_watts(p, c, domain.max_uj, dt_sec))
            .sum();
        return (watts, "rapl");
    }
    if let Some(soc_w) = cur.soc_w {
        return (soc_w, "soc-sensor");
    }
    let load = match (prev.cpu_times, cur.cpu_times) {
        (Some(p), Some(c)) => cpu_load(p, c),
        _ => 0.0,
    };
    let watts = config.cpu_idle_watts + load * (config.cpu_max_watts - config.cpu_idle_watts);
    (watts, "estimate")
}

/// Power draw between two samples. `other_w` is everything without a sensor:
/// the configured base load plus what the power supply loses as heat.
pub fn compute_power(prev: &Sample, cur: &Sample, sources: &Sources, config: &Config) -> Power {
    let dt_sec = (cur.t - prev.t) as f64 / 1000.0;
    let (cpu_w, cpu_source) = cpu_power(prev, cur, dt_sec, sources, config);
    let gpu_w = cur.gpu_w;
    let total_w = (cpu_w + gpu_w + config.base_watts) / config.psu_efficiency;
    Power {
        cpu_w,
        gpu_w,
        other_w: total_w - cpu_w - gpu_w,
        total_w,
        cpu_source,
    }
}

pub fn watt_hours(watts: f64, dt_sec: f64) -> f64 {
    watts * dt_sec / SECONDS_PER_HOUR
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_the_month_from_the_measured_time() {
        const DAY: i64 = 24 * 3600;
        let (start, end) = (100 * DAY, 130 * DAY);
        let at = |since, now| projected_wh(10.0, start, end, since, now);
        assert_eq!(at(0, start + 10 * DAY), Some(30.0));
        // Measuring began mid-month: nothing is invented for the time before.
        assert_eq!(at(start + 10 * DAY, start + 20 * DAY), Some(20.0));
        assert_eq!(at(0, start + DAY - 1), None);
        assert_eq!(at(start + 10 * DAY, start + 10 * DAY + 60), None);
    }
    use crate::config::from_pairs;
    use crate::sensors::RaplDomain;
    use std::path::PathBuf;

    fn config() -> Config {
        from_pairs(&[("BASE_WATTS", "40"), ("PSU_EFFICIENCY", "0.8")]).unwrap()
    }

    fn no_sensors() -> Sources {
        Sources {
            rapl: vec![],
            gpu: vec![],
            soc: vec![],
        }
    }

    fn one_rapl() -> Sources {
        Sources {
            rapl: vec![RaplDomain {
                energy: PathBuf::new(),
                max_uj: 1e12,
            }],
            ..no_sensors()
        }
    }

    fn sample(t: i64) -> Sample {
        Sample {
            t,
            rapl_uj: vec![],
            gpu_w: 0.0,
            soc_w: None,
            cpu_times: None,
        }
    }

    #[test]
    fn rapl_watts_converts_microjoules_and_handles_counter_wrap() {
        assert_eq!(rapl_watts(0.0, 100e6, 1e12, 2.0), 50.0);
        assert_eq!(rapl_watts(990e6, 10e6, 1000e6, 1.0), 20.0);
    }

    #[test]
    fn cpu_load_is_the_busy_share_of_elapsed_cpu_time() {
        let t = |idle, total| CpuTimes { idle, total };
        assert_eq!(cpu_load(t(100.0, 200.0), t(150.0, 400.0)), 0.75);
        assert_eq!(cpu_load(t(1.0, 1.0), t(1.0, 1.0)), 0.0);
    }

    #[test]
    fn compute_power_prefers_rapl_then_the_soc_sensor_then_a_load_estimate() {
        let mut prev = sample(0);
        prev.rapl_uj = vec![Some(0.0)];
        prev.soc_w = Some(99.0);
        let mut cur = sample(1000);
        cur.rapl_uj = vec![Some(60e6)];
        cur.soc_w = Some(99.0);
        let via_rapl = compute_power(&prev, &cur, &one_rapl(), &config());
        assert_eq!(via_rapl.cpu_source, "rapl");
        assert_eq!(via_rapl.cpu_w, 60.0);

        let mut cur = sample(1000);
        cur.soc_w = Some(30.0);
        let via_soc = compute_power(&sample(0), &cur, &no_sensors(), &config());
        assert_eq!(via_soc.cpu_source, "soc-sensor");
        assert_eq!(via_soc.cpu_w, 30.0);

        let mut prev = sample(0);
        prev.cpu_times = Some(CpuTimes {
            idle: 0.0,
            total: 0.0,
        });
        let mut cur = sample(1000);
        cur.cpu_times = Some(CpuTimes {
            idle: 0.0,
            total: 100.0,
        });
        let estimated = compute_power(&prev, &cur, &no_sensors(), &config());
        assert_eq!(estimated.cpu_source, "estimate");
        assert_eq!(estimated.cpu_w, config().cpu_max_watts);
    }

    #[test]
    fn unreadable_rapl_falls_back_to_the_next_source() {
        let mut prev = sample(0);
        prev.rapl_uj = vec![None];
        let mut cur = sample(1000);
        cur.rapl_uj = vec![Some(1.0)];
        cur.soc_w = Some(30.0);
        let power = compute_power(&prev, &cur, &one_rapl(), &config());
        assert_eq!(power.cpu_source, "soc-sensor");
    }

    #[test]
    fn compute_power_adds_base_load_and_power_supply_loss_to_the_total() {
        let mut cur = sample(1000);
        cur.soc_w = Some(30.0);
        cur.gpu_w = 10.0;
        let power = compute_power(&sample(0), &cur, &no_sensors(), &config());
        assert_eq!(power.total_w, 100.0); // (30 + 10 + 40) / 0.8
        assert_eq!(power.other_w, 60.0);
    }

    #[test]
    fn watt_hours_integrates_power_over_time() {
        assert_eq!(watt_hours(120.0, 1800.0), 60.0);
    }
}
