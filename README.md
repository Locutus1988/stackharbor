# 🐳 Stackharbor

**Docker-Verwaltung in der macOS-Menüleiste.** Container, Images, Netzwerke und Compose-Projekte im Blick, ohne Browser-Tab und ohne offenen Docker-Port – auch für Server, die den Daemon nur über einen Unix-Socket anbieten.

[![Release](https://img.shields.io/github/v/release/Locutus1988/stackharbor?label=release&color=2b6fff)](https://github.com/Locutus1988/stackharbor/releases/latest)
[![macOS](https://img.shields.io/badge/macOS-11%2B-black?logo=apple)](https://github.com/Locutus1988/stackharbor)
[![Homebrew](https://img.shields.io/badge/homebrew-cask-fbb040?logo=homebrew)](https://github.com/Locutus1988/stackharbor#installation)
[![Rust](https://img.shields.io/badge/Rust-Tauri%202-b7410e?logo=rust)](https://tauri.app)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

![Container-Ansicht](docs/screenshots/containers.png)

## ⚠️ Hinweis: Die App ist nicht von Apple geprüft

Stackharbor ist ein freies Open-Source-Projekt ohne Apple-Developer-Account. Die App ist deshalb
nur ad-hoc signiert und **nicht bei Apple notarisiert**. macOS prüft beim ersten Start, ob eine
App von einem bei Apple registrierten Entwickler stammt, und blockiert alles andere.

**So kann die Meldung aussehen**

- „Stackharbor kann nicht geöffnet werden, da der Entwickler nicht verifiziert werden kann.“
- „Stackharbor ist beschädigt und sollte in den Papierkorb gelegt werden.“

**Was das bedeutet**

- Die Meldung ist eine Sicherheitsabfrage von macOS. Sie heißt nicht, dass der Download defekt oder manipuliert ist.
- Die Prüfsumme der Datei steht bei jedem Release, der komplette Quellcode liegt hier im Repository und lässt sich selbst bauen.
- Wer die App nicht freigeben möchte, kann sie aus dem Quellcode erstellen, siehe Abschnitt Entwicklung.

**So erteilst du die Ausnahme, einmalig**

1. Im Finder mit der rechten Maustaste auf Stackharbor klicken, **Öffnen** wählen und im folgenden Dialog erneut **Öffnen**.
2. Oder Systemeinstellungen öffnen, zu **Datenschutz & Sicherheit** gehen und im Abschnitt Sicherheit **Dennoch öffnen** anklicken.
3. Oder im Terminal, wenn die App in Programme liegt:

        xattr -dr com.apple.quarantine /Applications/Stackharbor.app
        open /Applications/Stackharbor.app

**Keine Ausnahme nötig** ist die Installation über Homebrew, weil Homebrew ohne Quarantäne lädt:

        brew tap locutus1988/stackharbor https://github.com/Locutus1988/stackharbor
        brew install --cask stackharbor

**Warum kein Apple-Siegel?** Eine Notarisierung setzt ein kostenpflichtiges Apple-Developer-Programm
voraus. Solange das nicht vorliegt, bleibt es bei der einmaligen Freigabe pro Rechner.

## Was Stackharbor kann

**Menüleiste**
- Symbol mit Zähler laufender und gesamter Container
- Aufklappmenü mit farbiger Übersicht aller Container, Start/Stop und Log-Sprung pro Eintrag
- Dock-Symbol wahlweise nur solange das Fenster offen ist (Standard, wie bei Cloud-Clients), nie, oder immer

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
- .env-Dateien des Projekts erscheinen in derselben Dateiauswahl, Werte sind standardmäßig maskiert und lassen sich zeilenweise oder komplett einblenden
- Der Wechsel in den Klartext-Editor muss bestätigt werden, nach fünf Minuten maskiert die App automatisch wieder
- Neue Projekte per Dialog anlegen

**Verbindung**
- Lokaler Unix-Socket, TCP oder TLS mit Client-Zertifikaten
- SSH-Tunnel zum entfernten Socket, inklusive automatischer Suche nach dem richtigen Socket-Pfad
- Docker-Engine-Update per apt direkt aus der App
- Prüfung auf eine neue Stackharbor-Version mit Update-Knopf: bei Homebrew-Installation inklusive Neustart, beim DMG wird das neue Image nach Downloads geladen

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

    brew tap locutus1988/stackharbor https://github.com/Locutus1988/stackharbor
    brew trust locutus1988/stackharbor
    brew install --cask stackharbor

Die Cask liegt in diesem Repository unter Casks/stackharbor.rb, ein eigenes Homebrew-Repository
gibt es nicht mehr. Deshalb wird der Tap mit vollständiger URL angegeben.

Oder alles in einem Schritt:

    curl -fsSL https://raw.githubusercontent.com/Locutus1988/stackharbor/master/scripts/brew-install.sh | bash

**DMG**

Wichtig: Das DMG ist nicht von Apple geprüft, beim ersten Start ist eine Freigabe nötig. Die Schritte stehen oben unter „Die App ist nicht von Apple geprüft“.

Das aktuelle DMG liegt unter [Releases](https://github.com/Locutus1988/stackharbor/releases/latest). Öffnen, Stackharbor nach Programme ziehen, starten.

Voraussetzungen: macOS 11 oder neuer, Apple Silicon (arm64).

Der Tap liegt im selben Repository wie die App, ein zweites Repo gibt es nicht mehr. Wer früher den eigenen Tap installiert hatte, entfernt ihn einmal und folgt den Befehlen oben:

    brew untap locutus1988/stackharbor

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

## Automatische Updates

Homebrew aktualisiert sich nicht von selbst. Wer Stackharbor automatisch aktuell halten will,
kann einen täglichen Job einrichten. Er prüft auf eine neue Version und startet die App neu,
wenn tatsächlich eine neue Version installiert wurde:

    curl -fsSL https://raw.githubusercontent.com/Locutus1988/stackharbor/master/scripts/install-autoupdate.sh | bash

Der Job läuft täglich um 13:15 Uhr, das Protokoll steht unter ~/Library/Logs/Stackharbor/update.log.
Läuft bereits brew autoupdate, wird die Cask dort ebenfalls mit aktualisiert; der Job startet die
App danach neu, sobald das installierte Programm neuer ist als der laufende Prozess.

## Hinweise

- Die App ist nicht von Apple notarisiert. Die nötige einmalige Freigabe ist oben im Abschnitt „Hinweis: Die App ist nicht von Apple geprüft“ beschrieben.
- macOS verlangt für Zugriffe ins lokale Netzwerk eine Freigabe. Ohne sie schlagen SSH-Verbindungen mit "No route to host" fehl. Freigabe unter Systemeinstellungen, Datenschutz und Sicherheit, Lokales Netzwerk.
- Compose-Änderungen lassen sich im Compose-Editor mit dem Knopf Anwenden direkt ausrollen, das entspricht docker compose up -d im Projektordner.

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
