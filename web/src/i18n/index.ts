import en from "./en.ts";
import zh from "./zh.ts";
import ja from "./ja.ts";
import ko from "./ko.ts";

type Messages = { [Group in keyof typeof en]: Record<keyof (typeof en)[Group], string> };

export const locales = [
  { prefix: "", lang: "en", name: "English", messages: en },
  { prefix: "zh", lang: "zh-Hans", name: "简体中文", messages: zh },
  { prefix: "ja", lang: "ja", name: "日本語", messages: ja },
  { prefix: "ko", lang: "ko", name: "한국어", messages: ko },
] satisfies { prefix: string; lang: string; name: string; messages: Messages }[];

export function localePaths() {
  return locales.map(({ prefix }) => ({ params: { lang: prefix || undefined } }));
}

export function locale(prefix = "") {
  return locales.find((entry) => entry.prefix === prefix) ?? locales[0];
}

export { localPath } from "./path.ts";
