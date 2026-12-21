import assert from "node:assert/strict";
import { test } from "node:test";
import report from "../src/data/desktop.json" with { type: "json" };
import { apps, memory, rounds, startup } from "../src/lib/benchmark.ts";

test("desktop runs are paired and the first app alternates", () => {
  assert.ok(rounds > 0 && rounds % 2 === 0);
  for (let i = 0; i < rounds; i++) {
    const pair = report.samples.slice(i * 2, i * 2 + 2);
    assert.deepEqual(
      pair.map((run) => run.app),
      i % 2 ? apps : apps.toReversed(),
    );
    for (const run of pair) assert.ok(run.processes >= 1);
  }
});

function medians(key: "windowMs" | "rssKiB") {
  return apps.map((app) => {
    const sorted = report.samples
      .filter((run) => run.app === app)
      .map((run) => run[key])
      .sort((a, b) => a - b);
    return (sorted[rounds / 2 - 1] + sorted[rounds / 2]) / 2;
  });
}

test("startup compares the time saved relative to DeepSeek Harness", () => {
  const times = medians("windowMs");
  assert.equal(startup.delta, Math.round(100 * (times[0] / times[1] - 1)));
  for (const [i, row] of startup.rows.entries()) {
    assert.equal(row.app, apps[i]);
    assert.equal(row.value, Math.round(times[i]));
    assert.equal(row.fraction, times[i] / Math.max(...times));
  }
});

test("each memory block represents one Oven median, including a partial final block", () => {
  const rss = medians("rssKiB");
  assert.equal(memory.ratio, rss[1] / rss[0]);
  assert.deepEqual(memory.rows[0].blocks, [1]);
  for (const [i, row] of memory.rows.entries()) {
    assert.equal(row.app, apps[i]);
    assert.equal(row.value, Math.round(rss[i] / 1024));
    assert.ok(row.blocks.slice(0, -1).every((fill) => fill === 1));
    assert.ok(row.blocks.every((fill) => fill > 0 && fill <= 1));
    assert.equal(
      row.blocks.reduce((sum, fill) => sum + fill, 0),
      rss[i] / rss[0],
    );
  }
});
