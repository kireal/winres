#!/bin/bash
# The GUI targets Apple silicon. The SSH sampler can also run on Intel Macs.
set -euo pipefail
out="${1:?missing output directory}"
bin="$out/MacResSampler"
xcrun clang -arch arm64 -arch x86_64 -mmacosx-version-min=13.0 \
    -std=c11 -Os -Wall -Wextra -Werror -fvisibility=hidden -Wl,-dead_strip \
    native/swarm.c -framework CoreFoundation -framework IOKit -o "$bin"
codesign --force --sign - --options runtime --identifier com.kireal.MacRes.Sampler "$bin"
codesign --verify --strict "$bin"
lipo "$bin" -verify_arch arm64 x86_64
/usr/bin/shasum -a 256 "$bin" | awk '{printf "%s", $1}' > "$out/swarm.sha256"
/usr/bin/gzip -nc "$bin" | /usr/bin/base64 | tr -d '\n' > "$out/swarm.b64"
