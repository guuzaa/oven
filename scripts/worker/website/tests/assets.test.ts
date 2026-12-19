import test from "node:test";
import assert from "node:assert/strict";
import { describe, desktopPackages, files, platform } from "../src/lib/assets.ts";

test("Desktop packages and CLI archives stay separate", () => {
  assert.equal(describe("Oven-macOS.zip").label, "macOS · Apple Silicon");
  assert.equal(describe("Oven-macOS-arm64.zip").label, "macOS · Apple Silicon");
  assert.equal(describe("Oven-Windows-x64.exe").group, "Desktop");
  assert.equal(describe("Oven-Windows-arm64.exe").label, "Windows · ARM64");
  assert.equal(describe("oven-v0.3.1-x86_64-unknown-linux-gnu.tar.gz").label, "Linux · x64 · glibc");
  assert.equal(describe("oven-v0.1.7-x86_64-apple-darwin.tar.gz").label, "macOS · Intel");
  assert.equal(
    describe("oven-v0.1.7-aarch64-unknown-linux-musl.tar.gz").label,
    "Linux · ARM64 · musl · static",
  );
  assert.equal(describe("oven-v0.1.7-x86_64-pc-windows-msvc.zip").group, "CLI");
  assert.equal(describe("SHA256SUMS").group, "Other");
});
test("only publish paths served by the mirror", () => {
  const assets = ["Oven-macOS.zip", "..", "a/b"].map((name) => ({ name, size: 3 }));
  assert.deepEqual(
    files({ tag_name: "v0.2.0", assets }).map((a) => a.href),
    ["/dl/v0.2.0/Oven-macOS.zip"],
  );
  assert.throws(() => files({ tag_name: "../", assets }));
});
test("mobile devices and iPad desktop mode get all downloads", () => {
  assert.equal(platform("Macintosh", 5), "");
  assert.equal(platform("Linux Android", 3), "");
  assert.equal(platform("Macintosh Intel Mac OS X", 0), "macOS");
  assert.equal(platform("Windows NT", 0), "Windows");
});

test("desktop links are pinned to the release and only include published platforms", () => {
  const packages = ["Oven-macOS-arm64.zip", "Oven-Windows-x64.exe", "Oven-Windows-arm64.exe"];
  assert.deepEqual(
    desktopPackages.map((pkg) => pkg.name),
    packages,
  );
  for (const names of [[], packages.slice(0, 1), packages.slice(1), packages]) {
    const assets = [...names, "oven-v0.2.0-x86_64-pc-windows-msvc.zip"].map((name) => ({
      name,
      size: 1048576,
    }));
    const apps = files({ tag_name: "v0.2.0", assets }).filter((file) => file.group === "Desktop");
    assert.deepEqual(
      apps.map((file) => file.href),
      names.map((name) => "/dl/v0.2.0/" + name),
    );
  }
});
