# 🐳 Stackharbor

**Docker-Verwaltung in der macOS-Menüleiste.** Container, Images, Netzwerke und Compose-Projekte im Blick, ohne Browser-Tab und ohne offenen Docker-Port – auch für Server, die den Daemon nur über einen Unix-Socket anbieten.

[![Release](https://img.shields.io/github/v/release/Locutus1988/stackharbor?label=release&color=2b6fff)](https://github.com/Locutus1988/stackharbor/releases/latest)
[![macOS](https://img.shields.io/badge/macOS-11%2B-black?logo=apple)](https://github.com/Locutus1988/stackharbor)
[![Homebrew](https://img.shields.io/badge/homebrew-cask-fbb040?logo=homebrew)](https://github.com/Locutus1988/homebrew-stackharbor)
[![Rust](https://img.shields.io/badge/Rust-Tauri%202-b7410e?logo=rust)](https://tauri.app)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

![Container-Ansicht](docs/screenshots/containers.png)

## Was Stackharbor kann

**Menüleiste**
- Symbol mit Zähler laufender und gesamter Container
- Aufklappmenü mit farbiger Übersicht aller Container, Start/Stop und Log-Sprung pro Eintrag

**Container**
- Liste mit Status, Health, Ports und Compose-Projekt, Suche über alle Felder
- Start, Stop, Restart, Entfernen
- Log-Viewer mit Auto-Refresh, Live-Statistiken (CPU, RAM, Netzwerk, Prozesse) und Inspect-Ansicht

**Images**
- Farbiger Status pro Image: aktuell, Update verfügbar, nicht prüfbar
- Pull, Sammel-Update aller veralteten Images, Aufräumen ungenutzter Images

**Netzwerke**
- Anlegen mit Treiber, Subnetz und Intern-Flag
- Container verbinden und trennen
- Löschen mit Schutz der Systemnetze

**Compose**
- Alle Projekte inklusive Portainer-Stacks, Container-Status pro Projekt
- Dateien direkt bearbeiten, mit automatischer Sicherungskopie
- Neue Projekte per Dialog anlegen

**Verbindung**
- Lokaler Unix-Socket, TCP oder TLS mit Client-Zertifikaten
- SSH-Tunnel zum entfernten Socket, inklusive automatischer Suche nach dem richtigen Socket-Pfad
- Docker-Engine-Update per apt direkt aus der App

**Diagnose**
- Protokoll aller Verbindungen und Fehler, einsehbar im Tab Protokoll oder unter ~/Library/Logs/Stackharbor/app.log

## Screenshots

| Images | Netzwerke |
| --- | --- |
| ![Images](docs/screenshots/images.png) | ![Netzwerke](docs/screenshots/networks.png) |

| System und Docker-Update |
| --- |
| ![System](docs/screenshots/system.png) |

## Installation

**Homebrew**

    brew tap locutus1988/stackharbor
    brew trust locutus1988/stackharbor
    brew install --cask stackharbor

**DMG**

Das aktuelle DMG liegt unter [Releases](https://github.com/Locutus1988/stackharbor/releases/latest). Öffnen, Stackharbor nach Programme ziehen, starten.

Voraussetzungen: macOS 11 oder neuer, Apple Silicon (arm64).

## Erste Schritte

1. App starten, oben rechts **Einstellungen** öffnen
2. Verbindungsart wählen:
   - **Lokaler Socket** für Docker auf diesem Mac
   - **SSH-Tunnel** für einen Server, der Docker nur über den Unix-Socket anbietet
   - **TCP / TLS** für einen veröffentlichten Daemon-Port
3. Bei SSH das Ziel als benutzer@server eintragen, optional Port und Schlüssel
4. Neben dem Socket-Feld auf **Suchen** klicken – die App ermittelt den Pfad über den Docker-Kontext und gängige Ablageorte
5. **Verbindung testen**, dann speichern

Für den SSH-Tunnel genügt eine Anmeldung per Schlüssel. Ein Schlüssel mit Passphrase muss im ssh-agent liegen:

    ssh-add --apple-use-keychain ~/.ssh/id_ed25519

## Docker aktualisieren

Der System-Tab vergleicht die installierte Docker-Version mit dem apt-Kandidaten auf dem Server. Liegt eine neuere Version vor, lässt sie sich mit einem Klick installieren. Ist sudo passwortgeschützt, fragt die App das Passwort ab, nutzt es nur für diesen Aufruf und speichert es nicht.

## Wenn macOS die App als beschädigt meldet

Weil Stackharbor nicht bei Apple notarisiert ist, kann Gatekeeper ein per Browser geladenes DMG
blockieren und die App als beschädigt bezeichnen. Die Datei ist dann in Ordnung, nur die
Quarantäne-Markierung stört. Nach dem Kopieren nach Programme genügt ein Befehl:

    xattr -dr com.apple.quarantine /Applications/Stackharbor.app
    open /Applications/Stackharbor.app

Alternativ installiert das Skript aus dem Repo die App und entfernt die Markierung gleich mit:

    curl -fsSL https://raw.githubusercontent.com/Locutus1988/stackharbor/master/scripts/install.sh | bash

Bei der Installation über Homebrew tritt das Problem nicht auf, weil Homebrew ohne Quarantäne lädt.

## Hinweise

- Die App ist ad-hoc signiert, aber nicht bei Apple notarisiert. Beim ersten Start auf einem fremden Mac kann Gatekeeper warnen: dann im Finder mit Rechtsklick öffnen oder unter Systemeinstellungen, Datenschutz und Sicherheit, "Dennoch öffnen" wählen.
- macOS verlangt für Zugriffe ins lokale Netzwerk eine Freigabe. Ohne sie schlagen SSH-Verbindungen mit "No route to host" fehl. Freigabe unter Systemeinstellungen, Datenschutz und Sicherheit, Lokales Netzwerk.
- Compose-Änderungen werden nicht automatisch angewendet. Dafür auf dem Server docker compose up -d ausführen.

## Entwicklung

Backend: Rust mit Tauri 2 und bollard. Frontend: React und Vite.

    cd frontend && npm install
    cd ../src-tauri && cargo tauri dev

Release bauen:

    cd src-tauri
    tauri build

Das DMG landet danach unter src-tauri/target/release/bundle/dmg/.

## Projektstruktur

    src-tauri/        Rust-Backend, Docker-API, SSH-Tunnel, Tray
    frontend/         React-Oberfläche
    docs/screenshots/ Bilder für diese README

## Lizenz

MIT, siehe [LICENSE](LICENSE).
