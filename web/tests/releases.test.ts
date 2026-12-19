import { test } from "node:test";
import assert from "node:assert/strict";
import { releasesFrom } from "../src/lib/releases.ts";

const preview = '<h2 id="preview">[0.2.0] - Unreleased</h2><h3>Preview</h3><ul><li>Desktop</li></ul>';
test("show the most recent published release and retain its formatted notes", () => {
  const { versions, initial } = releasesFrom(
    "<h1>Changelog</h1>" +
      preview +
      "<h2>[0.1.7] - 2026-12-13</h2><h3>Added</h3><ul><li><code>trace</code></li></ul><h3>Fixed</h3><p>Change</p><h2>[0.1.6] - 2026-11-15</h2>Earlier",
  );
  assert.equal(versions.length, 3);
  assert.equal(initial.id, "v0.1.7");
  assert.equal(initial.sections.length, 2);
  assert.equal(initial.sections[0].count, 1);
  assert.match(initial.sections[0].content, /<code>trace<\/code>/);
});
test("preview alone has no Latest badge", () => {
  const { initial, latest } = releasesFrom(preview);
  assert.equal(initial.pending, true);
  assert.equal(latest, undefined);
});

test("keep unversioned Unreleased notes without marking them as latest", () => {
  const { versions, latest, initial } = releasesFrom(
    '<h2 id="unreleased">Unreleased</h2><h3>Desktop</h3><ul><li>Settings</li></ul>' +
      "<h2>[0.1.8] - 2026-12-13</h2>Published",
  );
  assert.equal(versions[0].id, "unreleased");
  assert.equal(versions[0].pending, true);
  assert.equal(versions[0].sections[0].name, "Desktop");
  assert.match(versions[0].sections[0].content, /Settings/);
  assert.equal(latest?.id, "v0.1.8");
  assert.equal(initial, latest);
});

test("reject unknown changelog headings", () => {
  assert.throws(() => releasesFrom("<h2>Unexpected</h2>"), /Unexpected changelog heading/);
});
