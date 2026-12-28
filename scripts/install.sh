#!/usr/bin/env bash
# Installiert Stackharbor aus dem neuesten Release und entfernt die Quarantaene-Markierung.
set -euo pipefail

API="https://api.github.com/repos/Locutus1988/stackharbor/releases/latest"
TAG=$(curl -fsSL "$API" | grep -m1 '"tag_name"' | cut -d'"' -f4)
VERSION=$(printf '%s' "$TAG" | sed 's/^v//')

if [ -z "$VERSION" ]; then
  echo "Konnte die aktuelle Version nicht ermitteln." >&2
  exit 1
fi

FILE="Stackharbor_$VERSION"_aarch64.dmg
DMG="/tmp/$FILE"
URL="https://github.com/Locutus1988/stackharbor/releases/download/$TAG/$FILE"

echo "Lade Stackharbor $VERSION ..."
curl -fL "$URL" -o "$DMG"

MOUNT=$(mktemp -d /tmp/stackharbor-mount.XXXXXX)
hdiutil attach "$DMG" -nobrowse -quiet -mountpoint "$MOUNT"

rm -rf "/Applications/Stackharbor.app"
cp -R "$MOUNT/Stackharbor.app" "/Applications/"
hdiutil detach "$MOUNT" -quiet

xattr -dr com.apple.quarantine "/Applications/Stackharbor.app" 2>/dev/null || true

echo "Stackharbor $VERSION ist in /Applications installiert."
open "/Applications/Stackharbor.app"
