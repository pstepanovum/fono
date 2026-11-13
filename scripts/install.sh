#!/bin/bash
# Builds Fono, installs it to /Applications, and leaves no second copy behind:
# the build's own Fono.app is removed and forgotten by Launch Services and Spotlight.
set -euo pipefail
cd "$(dirname "$0")/.."

LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
BUILT=src-tauri/target/release/bundle/macos/Fono.app

npx tauri build --bundles app

osascript -e 'quit app "Fono"' >/dev/null 2>&1 || true
sleep 1

rm -rf /Applications/Fono.app
cp -R "$BUILT" /Applications/Fono.app

"$LSREGISTER" -u "$PWD/$BUILT" >/dev/null 2>&1 || true
rm -rf "$BUILT"
# Spotlight skips build output from now on.
touch src-tauri/target/.metadata_never_index

"$LSREGISTER" -f /Applications/Fono.app
open /Applications/Fono.app
echo "Installed /Applications/Fono.app"
