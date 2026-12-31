#!/usr/bin/env bash
# Richtet einen täglichen Homebrew-Job ein, der Stackharbor aktualisiert und neu startet.
set -euo pipefail

TARGET="$HOME/Library/Application Support/Stackharbor/update.sh"
PLIST="$HOME/Library/LaunchAgents/com.locutus.stackharbor.autoupdate.plist"
REPO="https://raw.githubusercontent.com/Locutus1988/stackharbor/master/scripts/autoupdate.sh"

mkdir -p "$(dirname "$TARGET")" "$(dirname "$PLIST")"
curl -fsSL "$REPO" -o "$TARGET"
chmod +x "$TARGET"

cat > "$PLIST" <<PLISTEOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.locutus.stackharbor.autoupdate</string>
    <key>ProgramArguments</key>
    <array>
        <string>/bin/sh</string>
        <string>$TARGET</string>
    </array>
    <key>StartCalendarInterval</key>
    <dict>
        <key>Hour</key>
        <integer>13</integer>
        <key>Minute</key>
        <integer>15</integer>
    </dict>
    <key>RunAtLoad</key>
    <false/>
</dict>
</plist>
PLISTEOF

launchctl unload "$PLIST" 2>/dev/null || true
launchctl load "$PLIST"
echo "Autoupdate eingerichtet: täglich 13:15, Log unter ~/Library/Logs/Stackharbor/update.log"
