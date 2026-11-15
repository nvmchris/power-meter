import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadConfig } from '../src/config.js';
import { computePower, cpuLoad, raplWatts, wattHours } from '../src/meter.js';
import { openStore } from '../src/store.js';

const config = loadConfig({ BASE_WATTS: '40', PSU_EFFICIENCY: '0.8' });
const noSensors = { rapl: [], gpu: [], soc: [] };
const sample = (t, extra = {}) => ({
  t,
  raplUj: [],
  gpuW: 0,
  socW: null,
  cpuTimes: null,
  ...extra,
});

test('raplWatts converts microjoules to watts and handles counter wrap', () => {
  assert.equal(raplWatts(0, 100e6, 1e12, 2), 50);
  assert.equal(raplWatts(990e6, 10e6, 1000e6, 1), 20);
});

test('cpuLoad is the busy share of elapsed cpu time', () => {
  assert.equal(cpuLoad({ idle: 100, total: 200 }, { idle: 150, total: 400 }), 0.75);
  assert.equal(cpuLoad({ idle: 1, total: 1 }, { idle: 1, total: 1 }), 0);
});

test('computePower prefers rapl, then the soc sensor, then a load estimate', () => {
  const rapl = { ...noSensors, rapl: [{ maxUj: 1e12 }] };
  const viaRapl = computePower(
    sample(0, { raplUj: [0], socW: 99 }),
    sample(1000, { raplUj: [60e6], socW: 99 }),
    rapl,
    config,
  );
  assert.equal(viaRapl.cpuSource, 'rapl');
  assert.equal(viaRapl.cpuW, 60);

  const viaSoc = computePower(sample(0), sample(1000, { socW: 30 }), noSensors, config);
  assert.equal(viaSoc.cpuSource, 'soc-sensor');
  assert.equal(viaSoc.cpuW, 30);

  const idle = { cpuTimes: { idle: 0, total: 0 } };
  const busy = { cpuTimes: { idle: 0, total: 100 } };
  const estimated = computePower(sample(0, idle), sample(1000, busy), noSensors, config);
  assert.equal(estimated.cpuSource, 'estimate');
  assert.equal(estimated.cpuW, config.cpuMaxWatts);
});

test('computePower adds base load and power supply loss to the total', () => {
  const power = computePower(sample(0), sample(1000, { socW: 30, gpuW: 10 }), noSensors, config);
  assert.equal(power.totalW, 100); // (30 + 10 + 40) / 0.8
  assert.equal(power.otherW, 60);
});

test('wattHours integrates power over time', () => {
  assert.equal(wattHours(120, 1800), 60);
});

test('loadConfig rejects invalid values', () => {
  assert.throws(() => loadConfig({ PSU_EFFICIENCY: '2' }), /PSU_EFFICIENCY/);
  assert.throws(() => loadConfig({ PORT: 'abc' }), /PORT/);
});

test('store accumulates energy per minute and sums it', () => {
  const store = openStore(':memory:');
  const minute = 60_000;
  store.add(10 * minute, { cpuWh: 1, gpuWh: 2, otherWh: 3 });
  store.add(10 * minute + 5000, { cpuWh: 1, gpuWh: 0, otherWh: 0 });
  store.add(11 * minute, { cpuWh: 1, gpuWh: 1, otherWh: 1 });

  assert.equal(store.totalsSince(0).wh, 10);
  assert.equal(store.totalsSince(11 * minute).wh, 3);
  assert.deepEqual(
    store.seriesSince(0).map((row) => ({ ...row })),
    [
      { ts: 600, watts: 420 },
      { ts: 660, watts: 180 },
    ],
  );
  assert.equal(store.days(5)[0].minutes, 2);
  store.close();
});
