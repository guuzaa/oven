set -eu
pid=$1
app=$2
stage=$3
while kill -0 "$pid" 2>/dev/null; do /bin/sleep 0.2; done
if ! /bin/mv "$app" "$stage/previous.app"; then
    /usr/bin/open "$app"
    exit 1
fi
if /bin/mv "$stage/Oven.app" "$app"; then
    if /usr/bin/open "$app"; then
        /bin/rm -rf "$stage/previous.app"
        /bin/rmdir "$stage"
        exit 0
    fi
    /bin/mv "$app" "$stage/Oven.app"
fi
/bin/mv "$stage/previous.app" "$app"
/usr/bin/open "$app"
