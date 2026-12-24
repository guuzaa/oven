#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../../.."
target="${CARGO_TARGET_DIR:-target}"
bin="$target/x86_64-unknown-linux-gnu/release"
out="$target/release"
mkdir -p "$out"
stage=$(mktemp -d "$out/oven-deb.XXXXXX")
trap 'rm -rf "$stage"' EXIT
chmod 755 "$stage"

install -Dm755 "$bin/oven" "$stage/usr/bin/oven"
install -Dm755 "$bin/oven-desktop" "$stage/usr/bin/oven-desktop"
install -Dm644 docs/logo/01-prompt.svg "$stage/usr/share/icons/hicolor/scalable/apps/io.github.guuzaa.oven.svg"
mkdir -p "$stage/usr/share/applications" "$stage/DEBIAN"
cat > "$stage/usr/share/applications/io.github.guuzaa.oven.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Oven
Comment=Task console for coding agents
Exec=oven-desktop %f
Icon=io.github.guuzaa.oven
Terminal=false
Categories=Development;
DESKTOP

version=$("$bin/oven" --version | awk '{print $2}')
cat > "$stage/DEBIAN/control" <<CONTROL
Package: oven-desktop
Version: $version
Architecture: amd64
Section: devel
Priority: optional
Maintainer: Oven contributors <guuzaa@users.noreply.github.com>
Homepage: https://github.com/guuzaa/oven
Depends: libc6 (>= 2.28), libgcc-s1, libfontconfig1, libfreetype6, libxcb1, libxkbcommon-x11-0, libxkbcommon0, libwayland-client0, libvulkan1
Recommends: xdg-desktop-portal, xdg-utils, x-terminal-emulator
Description: Oven task console for the desktop and terminal
CONTROL
# Ubuntu 20.04's dpkg predates zstd support.
dpkg-deb -Zxz --root-owner-group --build "$stage" "$out/Oven-Ubuntu-x64.deb"
