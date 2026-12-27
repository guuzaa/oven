#!/bin/sh
# The benchmark's only command. Never evaluate model-supplied shell text.
set -eu
if [ "$#" -ne 2 ] || [ "$1" != "-c" ] || [ "$2" != "python3 -m unittest -q" ]; then
  echo "Only python3 -m unittest -q is available" >&2
  exit 126
fi
ulimit -t 5
exec /usr/bin/env -i /opt/homebrew/bin/python3 -I -B -S -c '
import ctypes, os, sys, unittest, json
lib = ctypes.CDLL(None)
roots = [os.getcwd(), os.path.realpath(sys.base_prefix), "/System/Library", "/usr/lib"]
allowed = " ".join("(subpath "+json.dumps(p)+")" for p in roots)
profile = f"(version 1)(deny default)(allow sysctl-read)(allow file-read* {allowed})(allow file-map-executable {allowed})"
error = ctypes.c_char_p()
if lib.sandbox_init(profile.encode(), 0, ctypes.byref(error)):
    raise RuntimeError(error.value)
sys.path.insert(0, ".")
unittest.main(module=None, argv=["unittest", "discover", "-q"])
'
