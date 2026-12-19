// @plugin usage
// @api 1
// @capabilities command

const ranges = ["week", "month", "year", "all"];
const labels = ["Last 7 days", "Last 30 days", "Last 365 days", "All time"];

function tokens(n) {
  return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

function line(name, input, output, { cached, missing_cache }) {
  const hits = cached === null ? "—" : (missing_cache ? "≥" : "") + tokens(cached);
  return `${name}  ${tokens(input + output)} tokens  (${tokens(input)} in, ${tokens(output)} out) · ${hits} cached`;
}

function addCache(total, part) {
  if (part.cached !== null) total.cached = (total.cached ?? 0) + part.cached;
  total.missing_cache ||= part.missing_cache;
}

function summarize(usage, range) {
  const total = { input: 0, output: 0, cached: null, missing_cache: false, rows: [] };
  for (const [model, buckets] of Object.entries(usage)) {
    const row = { model, sent: 0, received: 0, cached: null, missing_cache: false };
    for (let i = 0; i <= range; i++) {
      row.sent += buckets[i].input;
      row.received += buckets[i].output;
      addCache(row, buckets[i]);
    }
    if (!row.sent && !row.received) continue;
    total.input += row.sent;
    total.output += row.received;
    addCache(total, row);
    total.rows.push(row);
  }
  total.rows.sort((a, b) => (b.sent + b.received) - (a.sent + a.received));
  return total;
}

oven.registerCommand({
  name: "usage",
  description: "Show token usage by model. /usage [week|month|year|all]",
  subcommands: ranges.map((name, i) => ({ name, description: labels[i] })),
  run(ctx, args) {
    const range = ranges.indexOf(args.trim().toLowerCase() || "all");
    if (range < 0) throw Error("Usage: /usage [week|month|year|all]");
    if (ctx.structured) return ranges.map((_, i) => summarize(ctx.usage, i));
    const total = summarize(ctx.usage, range);
    const lines = [labels[range], line("Total", total.input, total.output, total)];
    for (const row of total.rows) lines.push(line(row.model, row.sent, row.received, row));
    if (!total.rows.length) lines.push("No recorded usage in this period.");
    return { type: "display", content: lines.join("\n") };
  },
});
