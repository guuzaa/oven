import assert from "node:assert/strict";
import { test } from "node:test";
import { typesafeI18nObject } from "typesafe-i18n";
import { locale, localePaths, locales, localPath } from "../src/i18n/index.ts";

test("English retains the existing paths and each translation gets one prefix", () => {
  assert.equal(locale().lang, "en");
  assert.equal(locale("missing").lang, "en");
  assert.equal(new Set(locales.map(({ prefix }) => prefix)).size, locales.length);
  assert.equal(new Set(locales.map(({ lang }) => lang)).size, locales.length);
  assert.deepEqual(
    localePaths().map(({ params }) => params.lang),
    locales.map(({ prefix }) => prefix || undefined),
  );
  for (const { prefix } of locales) {
    const root = prefix && "/" + prefix;
    assert.equal(localPath(prefix, "/"), root || "/");
    assert.equal(localPath(prefix, "/#features"), (root || "/") + "#features");
    assert.equal(localPath(prefix, "/docs#plugins"), root + "/docs#plugins");
    assert.equal(localPath(prefix, "#install"), "#install");
    assert.equal(localPath(prefix, "https://github.com/guuzaa/oven"), "https://github.com/guuzaa/oven");
  }
  assert.equal(localPath("es", "/releases#v0.2.0"), "/es/releases#v0.2.0");
});

test("every translation preserves the message keys, parameters and rich links", () => {
  const base = locale().messages;
  const tokens = (text: string) => (text.match(/\{\w+:\w+\}|\]\([^)]+\)/g) ?? []).sort();
  for (const { messages, lang } of locales) {
    assert.deepEqual(Object.keys(messages).sort(), Object.keys(base).sort());
    for (const group of Object.keys(base) as (keyof typeof base)[]) {
      const original: Record<string, string> = base[group];
      const translated: Record<string, string> = messages[group];
      assert.deepEqual(Object.keys(translated).sort(), Object.keys(original).sort());
      for (const [key, text] of Object.entries(translated)) {
        const id = [lang, group, key].join(".");
        assert.ok(text.trim(), id);
        assert.deepEqual(tokens(text), tokens(original[key]), id);
      }
    }
  }
});

test("dynamic text uses the selected language and formats counts", () => {
  for (const { lang, messages } of locales) {
    const preview = typesafeI18nObject(lang, messages.preview);
    assert.match(preview.files({ n: 2 }), /2/);
    assert.match(typesafeI18nObject(lang, messages.download).forOS({ os: "macOS" }), /macOS/);
    assert.match(typesafeI18nObject(lang, messages.live).badge({ tag: "v1.0" }), /v1\.0/);
    if (lang === "en") {
      assert.match(preview.files({ n: 1 }), /1 file$/);
      assert.match(preview.files({ n: 2 }), /2 files$/);
    }
  }
});

test("the Chinese Hero uses the brand wording and all Hero lines omit punctuation", () => {
  assert.equal(locale("zh").messages.home.light, "轻量设计");
  assert.equal(locale("zh").messages.home.fast, "天生就快");
  for (const {
    messages: { home },
  } of locales) {
    assert.doesNotMatch(home.light + home.fast, /[。.,，]/);
  }
});
