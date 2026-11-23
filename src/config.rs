use std::fmt;

const DEFAULT_PORT: f64 = 8104.0;
const DEFAULT_PRICE_PER_KWH: f64 = 0.3;
const DEFAULT_BASE_WATTS: f64 = 45.0;
const DEFAULT_PSU_EFFICIENCY: f64 = 0.9;
const DEFAULT_CPU_IDLE_WATTS: f64 = 25.0;
const DEFAULT_CPU_MAX_WATTS: f64 = 90.0;
const DEFAULT_SAMPLE_MS: f64 = 2000.0;

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub host: String,
    pub price_per_kwh: f64,
    pub currency: String,
    pub base_watts: f64,
    pub psu_efficiency: f64,
    pub cpu_idle_watts: f64,
    pub cpu_max_watts: f64,
    pub sample_ms: u64,
    pub db_path: String,
}

#[derive(Debug)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

fn number(env: Env, key: &str, default: f64, min: f64, max: f64) -> Result<f64, ConfigError> {
    let raw = env(key).filter(|raw| !raw.is_empty());
    let value = match &raw {
        None => default,
        Some(text) => text.trim().parse::<f64>().unwrap_or(f64::NAN),
    };
    if !value.is_finite() || value < min || value > max {
        return Err(ConfigError(format!(
            "{key} must be a number between {min} and {max}, got \"{}\"",
            raw.unwrap_or_default()
        )));
    }
    Ok(value)
}

impl Config {
    /// Build the runtime config from environment variables, failing fast on bad values.
    pub fn load(env: Env) -> Result<Self, ConfigError> {
        let text = |key: &str, default: &str| {
            env(key)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default.to_string())
        };
        let inf = f64::INFINITY;
        Ok(Self {
            port: number(env, "PORT", DEFAULT_PORT, 1.0, 65535.0)? as u16,
            host: text("HOST", "127.0.0.1"),
            price_per_kwh: number(env, "PRICE_PER_KWH", DEFAULT_PRICE_PER_KWH, 0.0, inf)?,
            currency: text("CURRENCY", "€"),
            base_watts: number(env, "BASE_WATTS", DEFAULT_BASE_WATTS, 0.0, inf)?,
            psu_efficiency: number(env, "PSU_EFFICIENCY", DEFAULT_PSU_EFFICIENCY, 0.1, 1.0)?,
            cpu_idle_watts: number(env, "CPU_IDLE_WATTS", DEFAULT_CPU_IDLE_WATTS, 0.0, inf)?,
            cpu_max_watts: number(env, "CPU_MAX_WATTS", DEFAULT_CPU_MAX_WATTS, 0.0, inf)?,
            sample_ms: number(env, "SAMPLE_MS", DEFAULT_SAMPLE_MS, 250.0, inf)? as u64,
            db_path: text("DB_PATH", "data/power.db"),
        })
    }
}

#[cfg(test)]
pub fn from_pairs(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
    Config::load(&|key| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_node_server() {
        let config = from_pairs(&[]).unwrap();
        assert_eq!(config.port, 8104);
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.sample_ms, 2000);
        assert_eq!(config.db_path, "data/power.db");
        assert_eq!(config.currency, "€");
    }

    #[test]
    fn rejects_invalid_values() {
        let psu = from_pairs(&[("PSU_EFFICIENCY", "2")]).unwrap_err();
        assert!(psu.to_string().contains("PSU_EFFICIENCY"));
        let port = from_pairs(&[("PORT", "abc")]).unwrap_err();
        assert!(port.to_string().contains("PORT"));
        assert!(from_pairs(&[("SAMPLE_MS", "100")]).is_err());
    }
}
