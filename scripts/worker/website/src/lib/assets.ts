export const desktopPackages = [
  {
    name: "Oven-macOS.zip",
    os: "macOS",
    arch: "Apple Silicon",
    format: "ZIP",
    instructions: "Unzip the archive and move Oven.app to Applications.",
    signing: "Ad hoc signed",
  },
  {
    name: "Oven-Windows-x64.exe",
    os: "Windows",
    arch: "x64",
    format: "EXE",
    instructions: "Open the installer and follow the setup steps.",
    signing: "Unsigned installer",
  },
] as const;
const systems = { darwin: "macOS", windows: "Windows", linux: "Linux" };
const aliases = new Map([
  ["gnu", "glibc"],
  ["musl", "musl · static"],
  ["x86_64", "x64"],
  ["aarch64", "ARM64"],
]);

export function describe(name: string) {
  const desktop = desktopPackages.find((pkg) => pkg.name === name);
  if (desktop) return { group: "Desktop", label: desktop.os + " · " + desktop.arch };
  const match = /^oven-v[\w.-]+-([\w]+)-[a-z]+-(darwin|windows|linux)(?:-([a-z]+))?\.(?:tar\.gz|zip)$/.exec(
    name,
  );
  if (!match) return { group: "Other", label: name };
  const [, arch, os, abi] = match;
  const cpu =
    os === "darwin"
      ? ({ aarch64: "Apple Silicon", x86_64: "Intel" } as Record<string, string>)[arch]
      : aliases.get(arch);
  return {
    group: "CLI",
    label: [systems[os as keyof typeof systems], cpu ?? arch, aliases.get(abi) ?? abi]
      .filter(Boolean)
      .join(" · "),
  };
}

export function files(release: { tag_name: string; assets: { name: string; size: number }[] }) {
  if (!/^v[\w.-]+$/.test(release.tag_name)) throw Error("Unexpected release tag");
  return release.assets
    .filter((a) => /^[\w.-]+$/.test(a.name) && !/^\.+$/.test(a.name))
    .map((a) => ({
      ...a,
      ...describe(a.name),
      href: "/dl/" + release.tag_name + "/" + a.name,
    }));
}

export function platform(ua: string, touch: number) {
  if (/Android|iPhone|iPad|Mobile/i.test(ua) || (/Macintosh/.test(ua) && touch > 1)) return "";
  if (/Windows/.test(ua)) return "Windows";
  if (/Macintosh/.test(ua)) return "macOS";
  return /Linux/.test(ua) ? "Linux" : "";
}
