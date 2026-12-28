#!/usr/bin/env bash
# Installiert oder aktualisiert Stackharbor über Homebrew aus diesem Repository.
set -euo pipefail

TAP="locutus1988/stackharbor"
REPO="https://github.com/Locutus1988/stackharbor"

TAPDIR=$(brew --repo "$TAP" 2>/dev/null || true)
if [ -n "$TAPDIR" ] && [ -d "$TAPDIR" ]; then
  REMOTE=$(git -C "$TAPDIR" remote get-url origin 2>/dev/null || true)
  if [ "$REMOTE" != "$REPO" ]; then
    brew untap "$TAP" >/dev/null 2>&1 || true
  fi
fi

brew tap "$TAP" "$REPO" >/dev/null 2>&1 || true
brew trust "$TAP" >/dev/null 2>&1 || true

if brew list --cask stackharbor >/dev/null 2>&1; then
  brew upgrade --cask stackharbor || true
else
  brew install --cask stackharbor
fi

echo "Stackharbor ist über Homebrew installiert."
