#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
d8="${D8:-$sdk/build-tools/37.0.0/d8}"
if [[ ! -x "$d8" ]]; then d8=$(command -v d8 || true); fi
[[ -x "$d8" ]] || { echo "Set D8 or install Android Build Tools 37.0.0" >&2; exit 1; }
out="${1:-target/fixtures}"
mkdir -p "$out"/{classes,part1,part2}
javac -Xlint:-options --release 8 -g:none -d "$out/classes" tests/fixture/*.java
"$d8" --min-api 26 --classpath "$out/classes" --output "$out/part1" "$out/classes/sample/"{Entry,Other}.class
"$d8" --min-api 26 --classpath "$out/classes" --output "$out/part2" "$out/classes/sample/"{Sink,Screen,Page}.class
python3 - "$out" <<'PY'
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED
import sys
out = Path(sys.argv[1])
with ZipFile(out / 'sample.apk', 'w') as z:
    z.write(out / 'part1/classes.dex', 'classes.dex', ZIP_DEFLATED)
    z.write(out / 'part2/classes.dex', 'classes3.dex', ZIP_STORED)
    z.writestr('assets/classes.dex', b'ignored')
with ZipFile(out / 'resources.apk', 'w') as z:
    z.writestr('assets/readme', b'resource only')
PY
