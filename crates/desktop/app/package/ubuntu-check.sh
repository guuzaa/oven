#!/bin/bash
# Run inside a disposable Ubuntu container with the release mounted at /tmp/oven.deb.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y --no-install-recommends /tmp/oven.deb
for exe in /usr/bin/oven /usr/bin/oven-desktop; do
    deps=$(ldd -r "$exe" 2>&1)
    echo "$deps"
    if grep -Eq 'not found|undefined symbol' <<< "$deps"; then exit 1; fi
done
oven --version
oven usage week | grep 'Last 7 days'
oven -Q /permissions | grep 'Workspace'
if oven desktop 2> /tmp/headless.log; then exit 1; fi
grep -F 'graphical session' /tmp/headless.log

# Focal's Mesa 21.2 software adapter cannot create a GPUI surface under Xvfb.
source /etc/os-release
if [[ "$VERSION_ID" != 20.04 ]]; then
    apt-get install -y --no-install-recommends sqlite3 xvfb xauth dbus-x11 mesa-vulkan-drivers libgl1-mesa-dri libegl1 fonts-dejavu-core
    XDG_RUNTIME_DIR=$(mktemp -d)
    export XDG_RUNTIME_DIR
    project=$(mktemp -d "/tmp/启动 项目.XXXXXX")
    timeout 60 dbus-run-session -- xvfb-run -a oven-desktop --window-check "$project"
    sqlite3 "$HOME/.oven/state.db" "SELECT root FROM desktop_projects ORDER BY position LIMIT 1" | grep -Fx "$project"
fi
dpkg --remove oven-desktop
test ! -e /usr/bin/oven
test ! -e /usr/bin/oven-desktop
