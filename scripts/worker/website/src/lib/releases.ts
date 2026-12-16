// The repository changelog is ordered newest first. Keep Astro's rendered
// links, inline code and lists intact when splitting the heading hierarchy.
export function releasesFrom(html: string) {
  const blocks = html
    .replace(/href="(?=docs\/|crates\/)/g, 'href="https://github.com/guuzaa/oven/blob/master/')
    .split(/(?=<h2\b)/)
    .filter((block) => block.startsWith("<h2"));
  const versions = blocks.map((block) => {
    const heading = /^<h2\b[^>]*>(?:\[([^\]]+)\]\s*-\s*([^<]+)|Unreleased)<\/h2>/.exec(block);
    if (!heading) throw new Error("Unexpected changelog heading: " + block.split("</h2>")[0]);
    const [, version, date = "Unreleased"] = heading;
    const id = version ? "v" + version : "unreleased";
    const sections = block
      .slice(heading[0].length)
      .trim()
      .split(/(?=<h3\b)/)
      .map((part) => {
        const title = /^<h3\b[^>]*>([^<]+)<\/h3>/.exec(part);
        return {
          name: title?.[1] ?? "Release notes",
          content: part.slice(title?.[0].length ?? 0),
          count: part.match(/<li\b/g)?.length ?? 0,
        };
      });
    return {
      id,
      label: version ? id : "Upcoming",
      date,
      pending: date.toLowerCase() === "unreleased",
      sections,
    };
  });
  const latest = versions.find((v) => !v.pending);
  if (!versions.length) throw new Error("No versions in CHANGELOG.md");
  return { versions, latest, initial: latest ?? versions[0] };
}
