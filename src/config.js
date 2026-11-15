const DEFAULTS = {
  PORT: 8104,
  PRICE_PER_KWH: 0.3,
  BASE_WATTS: 45,
  PSU_EFFICIENCY: 0.9,
  CPU_IDLE_WATTS: 25,
  CPU_MAX_WATTS: 90,
  SAMPLE_MS: 2000,
};

function number(env, key, { min, max = Infinity }) {
  const raw = env[key];
  const value = raw === undefined || raw === '' ? DEFAULTS[key] : Number(raw);
  if (!Number.isFinite(value) || value < min || value > max) {
    throw new Error(`${key} must be a number between ${min} and ${max}, got "${raw}"`);
  }
  return value;
}

/** Build the runtime config from environment variables, failing fast on bad values. */
export function loadConfig(env = process.env) {
  return {
    port: number(env, 'PORT', { min: 1, max: 65535 }),
    host: env.HOST || '127.0.0.1',
    pricePerKwh: number(env, 'PRICE_PER_KWH', { min: 0 }),
    currency: env.CURRENCY || '€',
    baseWatts: number(env, 'BASE_WATTS', { min: 0 }),
    psuEfficiency: number(env, 'PSU_EFFICIENCY', { min: 0.1, max: 1 }),
    cpuIdleWatts: number(env, 'CPU_IDLE_WATTS', { min: 0 }),
    cpuMaxWatts: number(env, 'CPU_MAX_WATTS', { min: 0 }),
    sampleMs: number(env, 'SAMPLE_MS', { min: 250 }),
    dbPath: env.DB_PATH || 'data/power.db',
  };
}
