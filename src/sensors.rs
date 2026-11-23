use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const HWMON_DIR: &str = "/sys/class/hwmon";
const RAPL_DIR: &str = "/sys/class/powercap";
const MICRO: f64 = 1e6;

#[derive(Debug, Clone)]
pub struct RaplDomain {
    pub energy: PathBuf,
    pub max_uj: f64,
}

/// The readable power sources, found once at startup.
#[derive(Debug, Clone)]
pub struct Sources {
    pub rapl: Vec<RaplDomain>,
    pub gpu: Vec<PathBuf>,
    pub soc: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy)]
pub struct CpuTimes {
    pub idle: f64,
    pub total: f64,
}

/// One raw reading of every source.
#[derive(Debug, Clone)]
pub struct Sample {
    pub t: i64, // unix milliseconds
    pub rapl_uj: Vec<Option<f64>>,
    pub gpu_w: f64,
    pub soc_w: Option<f64>,
    pub cpu_times: Option<CpuTimes>,
}

fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

fn read_number(path: &Path) -> Option<f64> {
    read_text(path)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn list_dir(dir: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Top-level CPU packages only (`intel-rapl:<n>`, also used on AMD).
fn is_rapl_package(name: &str) -> bool {
    name.strip_prefix("intel-rapl:")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Find the readable power sources once at startup.
/// - rapl: CPU package energy counters (usually root-only, see scripts/enable-rapl.sh)
/// - gpu:  discrete AMD GPUs report `power1_average`
/// - soc:  AMD integrated graphics report `power1_input`, which is the whole CPU package
pub fn discover_sources() -> Sources {
    let rapl = list_dir(RAPL_DIR)
        .into_iter()
        .filter(|name| is_rapl_package(name))
        .filter_map(|name| {
            let dir = Path::new(RAPL_DIR).join(name);
            let energy = dir.join("energy_uj");
            let max_uj = read_number(&dir.join("max_energy_range_uj"))?;
            read_number(&energy)?;
            Some(RaplDomain { energy, max_uj })
        })
        .collect();

    let (mut gpu, mut soc) = (Vec::new(), Vec::new());
    for name in list_dir(HWMON_DIR) {
        let dir = Path::new(HWMON_DIR).join(name);
        if read_text(&dir.join("name")).as_deref() != Some("amdgpu") {
            continue;
        }
        let average = dir.join("power1_average");
        let input = dir.join("power1_input");
        if read_number(&average).is_some() {
            gpu.push(average);
        } else if read_number(&input).is_some() {
            soc.push(input);
        }
    }
    Sources { rapl, gpu, soc }
}

fn sum_watts(paths: &[PathBuf]) -> f64 {
    paths
        .iter()
        .map(|p| read_number(p).unwrap_or(0.0))
        .sum::<f64>()
        / MICRO
}

fn read_cpu_times() -> Option<CpuTimes> {
    let stat = read_text(Path::new("/proc/stat"))?;
    let line = stat.lines().next()?;
    let fields: Vec<f64> = line
        .split_whitespace()
        .skip(1)
        .map(|f| f.parse().unwrap_or(f64::NAN))
        .collect();
    if fields.len() < 5 {
        return None;
    }
    let idle = fields[3] + fields[4]; // idle + iowait
    let total = fields.iter().take(8).sum();
    Some(CpuTimes { idle, total })
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn read_sample(sources: &Sources) -> Sample {
    Sample {
        t: now_ms(),
        rapl_uj: sources
            .rapl
            .iter()
            .map(|d| read_number(&d.energy))
            .collect(),
        gpu_w: sum_watts(&sources.gpu),
        soc_w: (!sources.soc.is_empty()).then(|| sum_watts(&sources.soc)),
        cpu_times: read_cpu_times(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_top_level_rapl_packages_match() {
        assert!(is_rapl_package("intel-rapl:0"));
        assert!(!is_rapl_package("intel-rapl:0:0"));
        assert!(!is_rapl_package("intel-rapl:"));
        assert!(!is_rapl_package("intel-rapl-mmio:0"));
    }
}
