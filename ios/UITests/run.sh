#!/bin/bash
# Runs the UI driver against the webroot's steps.json and extracts results.
# Needs serve.py running and the test bundle built once:
#   python3 ios/UITests/serve.py &
#   xcodebuild build-for-testing -project ios/Hushroom.xcodeproj \
#     -scheme HushroomUITests -destination "platform=iOS Simulator,id=$UDID" \
#     -derivedDataPath ios/build
# Usage: ./run.sh [label]
# Env:   UDID (simulator device id), WEBROOT (step/result directory)
set -u
LABEL="${1:-run}"
UDID="${UDID:-5A4F4BDF-54D4-4B93-BB61-575309C819A0}"
WEBROOT="${WEBROOT:-/tmp/uitest-www}"
cd "$(dirname "$0")/.."
rm -f "$WEBROOT/result.json"
xcodebuild test-without-building -project Hushroom.xcodeproj -scheme HushroomUITests \
  -destination "platform=iOS Simulator,id=$UDID" -derivedDataPath build \
  > "$WEBROOT/xcodebuild-last.log" 2>&1
echo "xcodebuild exit: $?"
if [ -f "$WEBROOT/result.json" ]; then
  WEBROOT="$WEBROOT" LABEL="$LABEL" python3 - <<'PYEOF'
import json, base64, os
root = os.environ["WEBROOT"]
with open(os.path.join(root, "result.json")) as f:
    result = json.load(f)
os.makedirs(os.path.join(root, "shots"), exist_ok=True)
for line in result.get("log", []):
    print(line)
for name, b64 in result.get("shots", {}).items():
    path = os.path.join(root, "shots", f'{os.environ["LABEL"]}-{name}.png')
    with open(path, "wb") as f:
        f.write(base64.b64decode(b64))
    print(f"shot: {path}")
PYEOF
else
  echo "NO RESULT FILE — driver did not complete"
  grep -iE "test.*(passed|failed|skipped)|error" "$WEBROOT/xcodebuild-last.log" | head -5
fi
