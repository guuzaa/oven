import report from "../data/desktop.json" with { type: "json" };

export const apps = ["Oven", "DeepSeek Harness"] as const;
export const { date, chip, ramGiB, macOS, versions, idleSeconds } = report;
export const rounds = report.samples.length / apps.length;

function median(values: number[]) {
  const sorted = values.toSorted((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

function medians(key: "windowMs" | "rssKiB", divisor: number) {
  return apps.map((app) => {
    const runs = report.samples.filter((run) => run.app === app);
    const readings = runs.map((run) => run[key] / divisor);
    if (runs.length !== rounds || !rounds || readings.some((n) => !Number.isFinite(n) || n <= 0))
      throw new Error(`Invalid ${key} samples for ${app}`);
    return median(readings);
  });
}

const time = medians("windowMs", 1);
const rss = medians("rssKiB", 1024);
export const startup = {
  delta: Math.round((time[0] / time[1] - 1) * 100),
  rows: apps.map((app, i) => ({
    app,
    value: Math.round(time[i]),
    fraction: time[i] / Math.max(...time),
  })),
};

const ratio = rss[1] / rss[0];
export const memory = {
  ratio,
  rows: apps.map((app, i) => {
    const units = rss[i] / rss[0];
    return {
      app,
      value: Math.round(rss[i]),
      blocks: Array.from({ length: Math.ceil(units) }, (_, j) => Math.min(1, units - j)),
    };
  }),
};
