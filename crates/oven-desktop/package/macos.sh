#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
target="${CARGO_TARGET_DIR:-target}"
cargo build -p oven-desktop --release --locked --target-dir "$target"
app="$target/release/Oven.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/oven-desktop/package/Oven.icns "$app/Contents/Resources/Oven.icns"
install -m 755 "$target/release/oven-desktop" "$app/Contents/MacOS/Oven"
cp crates/oven-desktop/package/Info.plist "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
if [[ -n "${OVEN_SIGN_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp --sign "$OVEN_SIGN_IDENTITY" "$app"
else
    codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"
if [[ -n "${OVEN_NOTARY_PROFILE:-}" ]]; then
    : "${OVEN_SIGN_IDENTITY:?Developer ID required for notarization}"
    ditto -c -k --keepParent "$app" "$target/release/Oven-notary.zip"
    xcrun notarytool submit "$target/release/Oven-notary.zip" --keychain-profile "$OVEN_NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
fi
ditto -c -k --keepParent "$app" "$target/release/Oven-macOS.zip"
