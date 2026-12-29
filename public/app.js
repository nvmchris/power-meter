const REFRESH_MS = 2000;
const CHART = { width: 600, height: 180, left: 36, bottom: 18, top: 8 };
const CHART_HOURS = 24;
const GRID_LINES = 4;
const MS_PER_HOUR = 3_600_000;
const SVG_NS = 'http://www.w3.org/2000/svg';
const CPU_SOURCE_HINTS = {
  rapl: 'CPU über RAPL-Zähler gemessen',
  'soc-sensor': 'CPU über SoC-Sensor gemessen',
  estimate: 'CPU aus Auslastung geschätzt',
};

const $ = (id) => document.getElementById(id);
const number = (value, digits) =>
  value.toLocaleString('de', { minimumFractionDigits: digits, maximumFractionDigits: digits });
const watts = (value) => `${number(value, 0)} W`;
const kwh = (value) => `${number(value, value < 10 ? 3 : 1)} kWh`;

function svg(tag, attrs, text) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
  if (text !== undefined) node.textContent = text;
  return node;
}

function drawChart(series) {
  const chart = $('chart');
  const plotW = CHART.width - CHART.left;
  const plotH = CHART.height - CHART.bottom - CHART.top;
  const end = Date.now();
  const start = end - CHART_HOURS * MS_PER_HOUR;
  const peak = Math.max(100, ...series.map((point) => point.watts));
  const max = Math.ceil(peak / 100) * 100;
  const x = (ts) => CHART.left + ((ts * 1000 - start) / (end - start)) * plotW;
  const y = (w) => CHART.top + plotH - (w / max) * plotH;
  const nodes = [];

  for (let i = 0; i <= GRID_LINES; i++) {
    const value = (max / GRID_LINES) * i;
    nodes.push(
      svg('line', { class: 'grid', x1: CHART.left, x2: CHART.width, y1: y(value), y2: y(value) }),
    );
    nodes.push(svg('text', { x: CHART.left - 6, y: y(value) + 4, 'text-anchor': 'end' }, value));
  }
  for (let hoursAgo = CHART_HOURS; hoursAgo >= 0; hoursAgo -= 6) {
    const time = new Date(end - hoursAgo * MS_PER_HOUR);
    const label = time.toLocaleTimeString('de', { hour: '2-digit', minute: '2-digit' });
    const anchor = hoursAgo === 0 ? 'end' : hoursAgo === CHART_HOURS ? 'start' : 'middle';
    nodes.push(
      svg('text', { x: x(time / 1000), y: CHART.height - 4, 'text-anchor': anchor }, label),
    );
  }

  // Break the curve where minutes are missing (computer off or asleep).
  let segment = [];
  const flush = () => {
    if (!segment.length) return;
    const line = segment.map((p) => `${x(p.ts).toFixed(1)},${y(p.watts).toFixed(1)}`);
    const base = y(0);
    const first = x(segment[0].ts).toFixed(1);
    const last = x(segment.at(-1).ts).toFixed(1);
    nodes.push(
      svg('polygon', {
        class: 'area',
        points: `${first},${base} ${line.join(' ')} ${last},${base}`,
      }),
    );
    nodes.push(svg('polyline', { class: 'curve', points: line.join(' ') }));
    segment = [];
  };
  for (const point of series) {
    if (segment.length && point.ts - segment.at(-1).ts > 120) flush();
    segment.push(point);
  }
  flush();
  chart.replaceChildren(...nodes);
}

function drawDays(days, money) {
  const rows = days.map((day) => {
    const row = document.createElement('tr');
    const hours = `${number(day.minutes / 60, 1)} h`;
    const date = new Date(`${day.day}T00:00`).toLocaleDateString('de', {
      weekday: 'short',
      day: '2-digit',
      month: '2-digit',
    });
    for (const text of [date, hours, kwh(day.kwh), money(day.cost)]) {
      row.append(Object.assign(document.createElement('td'), { textContent: text }));
    }
    return row;
  });
  $('days').replaceChildren(...rows);
}

function monthRow(label, cells) {
  const row = document.createElement('tr');
  row.append(Object.assign(document.createElement('th'), { scope: 'row', textContent: label }));
  for (const text of cells) {
    row.append(Object.assign(document.createElement('td'), { textContent: text }));
  }
  return row;
}

function drawMonths(months, projection, money) {
  const rows = months.flatMap((month) => {
    const name = new Date(`${month.month}-01T00:00`).toLocaleDateString('de', {
      month: 'long',
      year: 'numeric',
    });
    const hours = `${number(month.minutes / 60, 1)} h`;
    const row = monthRow(name, [hours, kwh(month.kwh), money(month.cost)]);
    if (month.month !== projection?.month) return [row];
    const estimate = [kwh(projection.kwh), money(projection.cost)].map((text) => `ca. ${text}`);
    return [row, monthRow(`${name}: Hochrechnung (Schätzung)`, ['–', ...estimate])];
  });
  $('months').replaceChildren(...rows);
}

async function refresh() {
  try {
    const data = await (await fetch('api/status')).json();
    const money = (value) => `${number(value, 2)} ${data.currency}`;
    if (data.now) {
      $('total-w').textContent = number(data.now.totalW, 0);
      $('cpu-w').textContent = watts(data.now.cpuW);
      $('gpu-w').textContent = watts(data.now.gpuW);
      $('other-w').textContent = watts(data.now.otherW);
      $('hint').textContent =
        `${CPU_SOURCE_HINTS[data.now.cpuSource]} · ${money(data.pricePerKwh)} pro kWh`;
    }
    $('today-kwh').textContent = kwh(data.today.kwh);
    $('today-cost').textContent = money(data.today.cost);
    $('total-kwh').textContent = kwh(data.total.kwh);
    $('total-cost').textContent = money(data.total.cost);
    drawChart(data.series);
    drawDays(data.days, money);
    drawMonths(data.months, data.projection, money);
  } catch {
    $('hint').textContent = 'Keine Verbindung zum Server';
  }
}

refresh();
setInterval(refresh, REFRESH_MS);
