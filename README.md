# Stackharbor

Native macOS-Menüleisten-App zur Docker-Verwaltung (Rust + Tauri 2).

## Funktionen

- Symbol in der Menüleiste mit Anzahl laufender und gesamter Container
- Menü mit Übersicht aller Container (farbiger Statuspunkt per Emoji, Name, Zustand), Untermenü je Container für Starten, Stoppen, Neustart und Logs
- Container-Liste mit Status, Health, Ports und Compose-Projekt sowie Start, Stop, Restart und Entfernen
- Eigenes Compose-Menü mit allen Projekten, Container-Status und Editor; alternativ pro Container im Detail-Tab. Liest und schreibt über SSH, mit automatischer Sicherungskopie
- Neue Projekte anlegen: Knopf "Neues Projekt" erzeugt Ordner und docker-compose.yml unter ~/docker auf dem Server; Stacks ohne Container erscheinen ebenfalls in der Liste
- Portainer-Stacks werden aufgelöst: Der im Label stehende Pfad innerhalb des Portainer-Containers wird über die Volume-Mounts in den Host-Pfad übersetzt
- Log-Viewer mit automatischer Aktualisierung, Statistiken (CPU, RAM, Netzwerk, Prozesse) und Inspect-Ansicht
- Images: Liste mit farbigem Status (aktuell, Update verfügbar, nicht prüfbar, ungeprüft), Pull/Update, Löschen, Aufräumen
- Die Update-Prüfung vergleicht nur den Registry-Digest, ohne etwas herunterzuladen, und läuft beim ersten Öffnen der Images-Ansicht automatisch. Als aktuell gilt ein Image, sobald einer der lokal gespeicherten Repo-Digests zum Registry-Digest passt, denn Docker legt nach einem Pull mehrere Digests ab.
- Knopf "Alle updaten" zieht alle veralteten Images nacheinander, mit Fortschritt und Zusammenfassung
- Netzwerke mit Treiber, Scope und Container-Anzahl
- Verbindungseinstellungen direkt in der App: lokaler Socket, SSH-Tunnel oder TCP mit TLS
- Automatische Socket-Erkennung, lokal und auf dem SSH-Server (nutzt den aktiven Docker-Kontext und gängige Pfade)
- Fenster schließen blendet die App aus, das Menüleisten-Symbol bleibt aktiv
- Protokoll aller Verbindungsversuche und Fehler, einsehbar im Tab Protokoll oder unter ~/Library/Logs/Stackharbor/app.log

## Remote-Server nur mit Unix-Socket

Viele Docker-Installationen sind von außen nur über den Unix-Socket erreichbar, ohne veröffentlichten TCP-Port. Die App verbindet sich dann per SSH und leitet den entfernten Socket auf einen lokalen Socket um:

    ssh -N -L /tmp/docker.sock:/var/run/docker.sock benutzer@server

In der App: Einstellungen öffnen, Verbindungsart SSH-Tunnel wählen, SSH-Ziel (benutzer@server), Port und den Socket-Pfad auf dem Server eintragen. Die App startet und beendet den Tunnel selbst.

Der Knopf "Suchen" neben dem Socket-Feld ermittelt den Pfad automatisch auf dem Server. Er fragt dort den aktiven Docker-Kontext ab und prüft zusätzlich /var/run/docker.sock, /run/docker.sock, den Rootless-Socket unter /run/user/<uid>/docker.sock sowie Podman- und Colima-Pfade. Im lokalen Modus durchsucht derselbe Knopf den eigenen Rechner.

Der private Schlüssel lässt sich direkt im Feld "Privater Schlüssel" angeben, zum Beispiel ~/.ssh/id_ed25519. Die App ruft ssh dann mit -i und IdentitiesOnly=yes auf, damit genau dieser Schlüssel verwendet wird. Bleibt das Feld leer, greifen ~/.ssh/config und der ssh-agent.

Ein Schlüssel mit Passphrase muss im ssh-agent liegen (ssh-add --apple-use-keychain ~/.ssh/id_ed25519), weil die App ohne Terminal startet und keine Passphrase abfragen kann.

Der gleiche Weg funktioniert auch manuell im Terminal. Danach als Docker-Host unix:///tmp/docker.sock eintragen.

## Einstellungen

Gespeichert unter ~/Library/Application Support/Stackharbor/settings.json

- use_ssh: true verbindet über SSH-Tunnel, sonst gilt host
- host: unix:///var/run/docker.sock, tcp://192.168.1.20:2375 oder tcp://host:2376 (TLS)
- ssh_host, ssh_port, ssh_socket: Ziel für den Tunnel, Socket-Pfad standardmäßig /var/run/docker.sock
- ssh_key: Pfad zum privaten Schlüssel, leer lassen für ssh-agent oder ~/.ssh/config

## Protokoll

Die App schreibt Start, Einstellungsänderungen, Tunnelaufbau, Container-Aktionen, Image-Pulls und alle Fehler mit Zeitstempel nach:

    ~/Library/Logs/Stackharbor/app.log

Ab 2 MB wird die Datei nach app.log.1 rotiert. Im Tab Protokoll stehen Aktualisieren, Im Finder zeigen und Leeren bereit. Bei SSH-Fehlern enthält die Meldung zusätzlich die letzte ssh-Ausgabe, damit ein falscher Socket-Pfad sofort erkennbar ist.

## Lokales Netzwerk

macOS verlangt für Zugriffe ins lokale Netzwerk eine Freigabe. Die App bringt dafür NSLocalNetworkUsageDescription in Info.plist mit. Nach einem Neubau kann macOS erneut fragen oder den Zugriff blockieren, sichtbar als "No route to host". Freigabe unter Systemeinstellungen, Datenschutz und Sicherheit, Lokales Netzwerk.
- tls plus ca_cert, client_cert, client_key: Pfade zu den PEM-Dateien
- refresh_secs: Aktualisierungsintervall des Menüleisten-Menüs
- tray_title, show_stopped: Anzeigeoptionen

## Entwickeln

    cd frontend && npm install
    cd ../src-tauri && cargo tauri dev

## Bauen und installieren

    cd src-tauri
    tauri build
    ditto "target/release/bundle/macos/Stackharbor.app" "/Applications/Stackharbor.app"
    open -a "/Applications/Stackharbor.app"

## Installation über Homebrew

    brew tap locutus1988/stackharbor
    brew trust locutus1988/stackharbor
    brew install --cask stackharbor

Die Cask liegt im Tap-Repository homebrew-stackharbor und verweist auf das DMG im Release.

Die App ist ad-hoc signiert, aber nicht bei Apple notarisiert. Beim ersten Start auf einem anderen Rechner kann macOS deshalb "nicht verifizierter Entwickler" melden. Dann im Finder mit Rechtsklick öffnen oder unter Systemeinstellungen, Datenschutz und Sicherheit, "Dennoch öffnen" wählen.
