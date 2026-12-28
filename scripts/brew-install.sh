#!/usr/bin/env bash
# Installiert Stackharbor über Homebrew aus diesem Repository.
set -euo pipefail

TAP="locutus1988/stackharbor"
REPO="https://github.com/Locutus1988/stackharbor"

if brew tap | grep -qx "$TAP"; then
  brew untap "$TAP"
fi

brew tap "$TAP" "$REPO"
brew trust "$TAP" 2>/dev/null || true
brew install --cask stackharbor

echo "Stackharbor ist über Homebrew installiert."
