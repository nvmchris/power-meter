import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const HWMON_DIR = '/sys/class/hwmon';
const RAPL_DIR = '/sys/class/powercap';
const RAPL_PACKAGE = /^intel-rapl:\d+$/; // top-level CPU packages only (also used on AMD)
const MICRO = 1e6;

function readText(path) {
  try {
    return readFileSync(path, 'utf8').trim();
  } catch {
    return null; // missing or not permitted
  }
}

function readNumber(path) {
  const text = readText(path);
  const value = text === null ? NaN : Number(text);
  return Number.isFinite(value) ? value : null;
}

function listDir(dir) {
  try {
    return readdirSync(dir);
  } catch {
    return [];
  }
}

/**
 * Find the readable power sources once at startup.
 * - rapl: CPU package energy counters (usually root-only, see scripts/enable-rapl.sh)
 * - gpu:  discrete AMD GPUs report `power1_average`
 * - soc:  AMD integrated graphics report `power1_input`, which is the whole CPU package
 */
export function discoverSources() {
  const rapl = listDir(RAPL_DIR)
    .filter((name) => RAPL_PACKAGE.test(name))
    .map((name) => ({
      energy: join(RAPL_DIR, name, 'energy_uj'),
      maxUj: readNumber(join(RAPL_DIR, name, 'max_energy_range_uj')),
    }))
    .filter((domain) => domain.maxUj !== null && readNumber(domain.energy) !== null);

  const gpu = [];
  const soc = [];
  for (const name of listDir(HWMON_DIR)) {
    const dir = join(HWMON_DIR, name);
    if (readText(join(dir, 'name')) !== 'amdgpu') continue;
    if (readNumber(join(dir, 'power1_average')) !== null) gpu.push(join(dir, 'power1_average'));
    else if (readNumber(join(dir, 'power1_input')) !== null) soc.push(join(dir, 'power1_input'));
  }
  return { rapl, gpu, soc };
}

function sumWatts(paths) {
  return paths.reduce((sum, path) => sum + (readNumber(path) ?? 0), 0) / MICRO;
}

function readCpuTimes() {
  const line = (readText('/proc/stat') ?? '').split('\n')[0];
  const fields = line.split(/\s+/).slice(1).map(Number);
  if (fields.length < 5) return null;
  const idle = fields[3] + fields[4]; // idle + iowait
  const total = fields.slice(0, 8).reduce((a, b) => a + b, 0);
  return { idle, total };
}

/** Take one raw reading of every source. */
export function readSample(sources) {
  return {
    t: Date.now(),
    raplUj: sources.rapl.map((domain) => readNumber(domain.energy)),
    gpuW: sumWatts(sources.gpu),
    socW: sources.soc.length ? sumWatts(sources.soc) : null,
    cpuTimes: readCpuTimes(),
  };
}
