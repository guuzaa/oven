#!/bin/bash
set -euo pipefail
package_dir=$(cd "$(dirname "$0")" && pwd)
cd "$package_dir/../../../.."
target="${CARGO_TARGET_DIR:-target}"
case "${1:-}" in
    --smoke-test)
        # The Rust package test stages its own binary in a disposable directory.
        target="${2:?expected temporary target directory}"
        : "${3:?expected test executable}"
        mkdir -p "$target/release"
        install -m 755 "$3" "$target/release/oven-desktop"
        install -m 755 "$(dirname "$3")/oven" "$target/release/oven"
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
    cargo build -p oven-cli --release --locked --target-dir "$target"
    cargo build -p oven-desktop --release --locked --target-dir "$target"
fi
lipo -verify_arch arm64 "$target/release/oven"
lipo -verify_arch arm64 "$target/release/oven-desktop"
# Stage from scratch so local files cannot leak into a signed bundle.
stage=$(mktemp -d "$target/release/oven-bundle.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Oven.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$app/Contents/Helpers"
cli="$app/Contents/Helpers/oven"
install -m 755 "$target/release/oven" "$cli"
cp "$package_dir/Oven.icns" "$app/Contents/Resources/Oven.icns"
install -m 755 "$target/release/oven-desktop" "$app/Contents/MacOS/Oven"
cp "$package_dir/Info.plist" "$app/Contents/Info.plist"
package=$(cargo pkgid --locked -p oven-desktop)
version="${package##*[@#]}"
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
if [[ -n "${OVEN_SIGN_IDENTITY:-}" ]]; then
    sign=(--options runtime --timestamp --sign "$OVEN_SIGN_IDENTITY")
else
    sign=(--sign -)
fi
codesign --force "${sign[@]}" "$cli"
codesign --force "${sign[@]}" "$app"
codesign --verify --strict --deep "$app"
if [[ -n "${OVEN_NOTARY_PROFILE:-}" ]]; then
    : "${OVEN_SIGN_IDENTITY:?Developer ID required for notarization}"
    ditto -c -k --keepParent "$app" "$stage/Oven-notary.zip"
    xcrun notarytool submit "$stage/Oven-notary.zip" --keychain-profile "$OVEN_NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    spctl --assess --type execute "$app"
fi
ditto -c -k --keepParent "$app" "$stage/Oven-macOS-arm64.zip"
if [[ -e "$target/release/Oven.app" ]]; then
    mv "$target/release/Oven.app" "$stage/previous.app"
fi
mv "$app" "$target/release/Oven.app"
mv "$stage/Oven-macOS-arm64.zip" "$target/release/Oven-macOS-arm64.zip"
