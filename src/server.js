import { createServer } from 'node:http';
import { mkdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { loadConfig } from './config.js';
import { computePower, wattHours } from './meter.js';
import { discoverSources, readSample } from './sensors.js';
import { openStore } from './store.js';

const PUBLIC_DIR = join(import.meta.dirname, '..', 'public');
const STATIC_FILES = {
  '/': ['index.html', 'text/html; charset=utf-8'],
  '/app.js': ['app.js', 'text/javascript; charset=utf-8'],
  '/styles.css': ['styles.css', 'text/css; charset=utf-8'],
};
const MAX_GAP_SAMPLES = 5; // longer gaps mean the computer slept: don't count them
const HISTORY_HOURS = 24;
const HISTORY_DAYS = 30;
const MS_PER_HOUR = 3_600_000;
const PORT_RETRY_MS = 5000;
const WH_PER_KWH = 1000;

const config = loadConfig();
const sources = discoverSources();
mkdirSync(dirname(config.dbPath), { recursive: true });
const store = openStore(config.dbPath);

let previous = readSample(sources);
let latest = null;

function sample() {
  const current = readSample(sources);
  const dtSec = (current.t - previous.t) / 1000;
  if (dtSec > 0 && dtSec <= (MAX_GAP_SAMPLES * config.sampleMs) / 1000) {
    latest = computePower(previous, current, sources, config);
    store.add(current.t, {
      cpuWh: wattHours(latest.cpuW, dtSec),
      gpuWh: wattHours(latest.gpuW, dtSec),
      otherWh: wattHours(latest.otherW, dtSec),
    });
  }
  previous = current;
}

function energy(totals) {
  const kwh = totals.wh / WH_PER_KWH;
  return { kwh, cost: kwh * config.pricePerKwh, since: totals.since };
}

function status() {
  const midnight = new Date().setHours(0, 0, 0, 0);
  return {
    now: latest,
    today: energy(store.totalsSince(midnight)),
    total: energy(store.totalsSince(0)),
    pricePerKwh: config.pricePerKwh,
    currency: config.currency,
    series: store.seriesSince(Date.now() - HISTORY_HOURS * MS_PER_HOUR),
    days: store.days(HISTORY_DAYS).map((day) => ({
      ...day,
      kwh: day.wh / WH_PER_KWH,
      cost: (day.wh / WH_PER_KWH) * config.pricePerKwh,
    })),
  };
}

const server = createServer((req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (req.method !== 'GET') {
    res.writeHead(405).end();
  } else if (pathname === '/api/status') {
    res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
    res.end(JSON.stringify(status()));
  } else if (STATIC_FILES[pathname]) {
    const [file, type] = STATIC_FILES[pathname];
    res.writeHead(200, { 'content-type': type });
    res.end(readFileSync(join(PUBLIC_DIR, file)));
  } else {
    res.writeHead(404).end('Not found');
  }
});

let timer = null;
let waitingForPort = false;

function shutdown() {
  clearInterval(timer);
  server.close();
  store.close();
  process.exit(0);
}
process.on('SIGINT', shutdown);
process.on('SIGTERM', shutdown);

const listen = () => server.listen(config.port, config.host);

// Another instance (usually the background service) already serves this port:
// wait instead of crashing, so only one process ever counts energy.
server.on('error', (error) => {
  if (error.code !== 'EADDRINUSE') throw error;
  if (!waitingForPort) console.log(`Port ${config.port} is in use, waiting for it to be free`);
  waitingForPort = true;
  setTimeout(listen, PORT_RETRY_MS);
});

server.on('listening', () => {
  const cpuSource = sources.rapl.length ? 'rapl' : sources.soc.length ? 'soc-sensor' : 'estimate';
  console.log(`power-meter on http://${config.host}:${config.port}`);
  console.log(`CPU power: ${cpuSource}, GPU sensors: ${sources.gpu.length}`);
  waitingForPort = false;
  previous = readSample(sources);
  timer = setInterval(sample, config.sampleMs);
});

listen();
