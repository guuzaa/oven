#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
target="${CARGO_TARGET_DIR:-target}"
case "${1:-}" in
    --smoke-test)
        # The Rust package test stages its own binary in a disposable directory.
        target="${2:?expected temporary target directory}"
        : "${3:?expected test executable}"
        mkdir -p "$target/release"
        install -m 755 "$3" "$target/release/oven-desktop"
        unset OVEN_SIGN_IDENTITY OVEN_NOTARY_PROFILE
        ;;
    --distribution)
        : "${OVEN_SIGN_IDENTITY:?Set a Developer ID Application identity}"
        : "${OVEN_NOTARY_PROFILE:?Set a notarytool keychain profile}"
        if [[ "$OVEN_SIGN_IDENTITY" == "-" ]]; then
            echo "An ad hoc signature cannot be distributed" >&2
            exit 1
        fi
        ;;
    "") ;;
    *) echo "Usage: $0 [--distribution]" >&2; exit 2 ;;
esac
if [[ "${1:-}" != "--smoke-test" ]]; then
    cargo build -p oven-desktop --release --locked --target-dir "$target"
fi
# Stage from scratch so local files cannot leak into a signed bundle.
stage=$(mktemp -d "$target/release/oven-bundle.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Oven.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/oven-desktop/package/Oven.icns "$app/Contents/Resources/Oven.icns"
install -m 755 "$target/release/oven-desktop" "$app/Contents/MacOS/Oven"
cp crates/oven-desktop/package/Info.plist "$app/Contents/Info.plist"
package=$(cargo pkgid --locked -p oven-desktop)
version="${package##*[@#]}"
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
if [[ -n "${OVEN_SIGN_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp --sign "$OVEN_SIGN_IDENTITY" "$app"
else
    codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"
if [[ -n "${OVEN_NOTARY_PROFILE:-}" ]]; then
    : "${OVEN_SIGN_IDENTITY:?Developer ID required for notarization}"
    ditto -c -k --keepParent "$app" "$stage/Oven-notary.zip"
    xcrun notarytool submit "$stage/Oven-notary.zip" --keychain-profile "$OVEN_NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    spctl --assess --type execute "$app"
fi
ditto -c -k --keepParent "$app" "$stage/Oven-macOS.zip"
if [[ -e "$target/release/Oven.app" ]]; then
    mv "$target/release/Oven.app" "$stage/previous.app"
fi
mv "$app" "$target/release/Oven.app"
mv "$stage/Oven-macOS.zip" "$target/release/Oven-macOS.zip"
