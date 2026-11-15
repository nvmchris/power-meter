const MICRO = 1e6;
const SECONDS_PER_HOUR = 3600;

/** Average watts between two readings of a RAPL energy counter that wraps at `maxUj`. */
export function raplWatts(prevUj, curUj, maxUj, dtSec) {
  const deltaUj = curUj >= prevUj ? curUj - prevUj : curUj + maxUj - prevUj;
  return deltaUj / MICRO / dtSec;
}

/** CPU load (0-1) between two /proc/stat readings. */
export function cpuLoad(prev, cur) {
  const total = cur.total - prev.total;
  if (total <= 0) return 0;
  return Math.min(1, Math.max(0, 1 - (cur.idle - prev.idle) / total));
}

function cpuPower(prev, cur, dtSec, sources, config) {
  const raplReadable =
    sources.rapl.length > 0 && [...prev.raplUj, ...cur.raplUj].every(Number.isFinite);
  if (raplReadable) {
    const watts = sources.rapl.reduce(
      (sum, domain, i) => sum + raplWatts(prev.raplUj[i], cur.raplUj[i], domain.maxUj, dtSec),
      0,
    );
    return { watts, source: 'rapl' };
  }
  if (cur.socW !== null) return { watts: cur.socW, source: 'soc-sensor' };
  const load = prev.cpuTimes && cur.cpuTimes ? cpuLoad(prev.cpuTimes, cur.cpuTimes) : 0;
  const watts = config.cpuIdleWatts + load * (config.cpuMaxWatts - config.cpuIdleWatts);
  return { watts, source: 'estimate' };
}

/**
 * Power draw between two samples. `otherW` is everything without a sensor:
 * the configured base load plus what the power supply loses as heat.
 */
export function computePower(prev, cur, sources, config) {
  const dtSec = (cur.t - prev.t) / 1000;
  const cpu = cpuPower(prev, cur, dtSec, sources, config);
  const gpuW = cur.gpuW;
  const totalW = (cpu.watts + gpuW + config.baseWatts) / config.psuEfficiency;
  return {
    cpuW: cpu.watts,
    gpuW,
    otherW: totalW - cpu.watts - gpuW,
    totalW,
    cpuSource: cpu.source,
  };
}

export function wattHours(watts, dtSec) {
  return (watts * dtSec) / SECONDS_PER_HOUR;
}
