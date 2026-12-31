#!/bin/sh
# Aktualisiert Stackharbor über Homebrew und startet die App neu, wenn eine neue Version vorliegt.
export PATH=/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin

LOG="$HOME/Library/Logs/Stackharbor/update.log"
BIN="/Applications/Stackharbor.app/Contents/MacOS/stackharbor"
mkdir -p "$(dirname "$LOG")"

printf '
=== %s ===
' "$(date)" >> "$LOG"
{
  /opt/homebrew/bin/brew update
  /opt/homebrew/bin/brew upgrade --cask locutus1988/stackharbor/stackharbor
} >> "$LOG" 2>&1

PID=$(pgrep -f "$BIN" | head -1)
if [ -z "$PID" ]; then
  open -a "/Applications/Stackharbor.app"
  echo "App war nicht aktiv, gestartet" >> "$LOG"
  exit 0
fi

PROC_START=$(date -j -f "%a %b %d %T %Y" "$(ps -p "$PID" -o lstart= | sed 's/^ *//')" +%s 2>/dev/null)
BIN_MTIME=$(stat -f %m "$BIN" 2>/dev/null)

if [ -n "$PROC_START" ] && [ -n "$BIN_MTIME" ] && [ "$BIN_MTIME" -gt "$PROC_START" ]; then
  echo "Neue Version gefunden, starte neu" >> "$LOG"
  kill "$PID" 2>/dev/null
  sleep 2
  open -a "/Applications/Stackharbor.app"
fi
