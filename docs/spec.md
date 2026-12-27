# Auftrag: Systemmonitor in Rust mit Ratatui (btop-Alternative)

Baue einen schnellen, klar strukturierten Systemmonitor für das Terminal. Vorbild ist btop, das Ergebnis ist aber ein eigenständiges Projekt und kein Port. Projektname ist der Name des aktuellen Ordners.

## Arbeitsweise

- Arbeite die Phasen 0 bis 6 der Reihe nach ab. Am Ende jeder Phase (in Phase 5 nach 5a und 5b): kurz zusammenfassen, was fertig ist und was offen ist, dann **anhalten und auf mein OK warten**.
- Vor meinem OK zu Phase 2 schreibst du keinen Anwendungscode.
- Antworte im Chat auf Deutsch. Code, Kommentare, README, Programmausgaben, Skill-Dateien, `docs/` und Commit-Messages sind komplett auf Englisch.
- Kleine, thematische Commits (Conventional Commits). Nicht pushen. Meine Commits werden mit einem Nitrokey signiert: Schlägt das Signieren fehl, sag Bescheid und umgehe es nicht.
- `sudo`, `setcap` und Paketinstallationen führst du nicht selbst aus, sondern nennst mir den Befehl.
- Rate keine APIs. Wenn etwas nicht im Skill steht, lies im Quelltext der verwendeten Version nach.

## Zielsysteme

| System | Besonderheit |
|---|---|
| ThinkPad L570, CachyOS, 32 GB RAM (Hauptsystem) | Intel HD Graphics 620 (Kaby Lake, Treiber `i915`), Akku, Monitor 3440x1440, also auch sehr breite Terminals |
| VPS, Debian 13 | per SSH, meist keine Sensoren, keine GPU, kein Akku |
| Mini-PC, Proxmox VE, i3-7100, 8 GB RAM | Host mit VMs und LXC-Containern |

Nur Linux. Fehlt eine Datenquelle, verschwindet der Bereich oder zeigt `n/a`. Das Programm stürzt deswegen nie ab und zeigt nie eine erfundene 0.

## Phase 0: Ratatui-Doku lesen und als Skill speichern

1. Ermittle die aktuelle stabile Version (Stand Dezember 2026: 0.30.2, MSRV 1.88) und prüfe `rustc --version`.
2. Lies die Doku vollständig, Einstieg: https://docs.rs/ratatui/latest/ratatui/
   Die Startseite allein reicht nicht. Klone dafür das Repo mit dem passenden Tag (`ratatui-v0.30.2`) nach `~/.cache/<projekt>-research/` und lies die Doc-Kommentare im Quelltext, denn daraus wird docs.rs erzeugt. Dazu gehören:
   - alle Module von `ratatui`, `ratatui-core`, `ratatui-widgets`, `ratatui-crossterm`, `ratatui-macros`
   - alle Beispiele, `BREAKING-CHANGES.md` und `CHANGELOG.md` ab 0.28
   - Konzepte und Rezepte von https://ratatui.rs (Repo `ratatui/ratatui-website`)
3. Führe `docs/ratatui-coverage.md` als Checkliste aller Module und Widgets und hake nur ab, was du wirklich gelesen hast.
4. Lege den Skill an:

   ```text
   .claude/skills/ratatui/
   ├── SKILL.md            # < 300 lines: when to use, core rules, index of references
   └── references/
       ├── app-lifecycle.md    # run/init/restore, panic hook, event loop
       ├── layout.md
       ├── styling-text.md
       ├── widgets.md          # every built-in widget with a minimal example
       ├── custom-widgets.md   # Widget, StatefulWidget, writing to Buffer
       ├── canvas-charts.md
       ├── testing.md          # TestBackend, snapshots
       └── breaking-changes.md # outdated patterns to avoid
   ```

   - `SKILL.md` braucht Frontmatter mit `name` und einer `description`, die klar sagt, wann der Skill greift.
   - Notiere die dokumentierte Version. Fasse in eigenen Worten zusammen, statt die Doku zu kopieren.
   - Kompiliere alle Beispiele aus dem Skill einmal in einem Wegwerf-Crate außerhalb des Projekts.

**Fertig, wenn** die Checkliste vollständig ist und alle Beispiele kompilieren.

## Phase 1: btop analysieren

Klone https://github.com/aristocratos/btop in denselben Cache-Ordner und notiere den Commit. Lies vor allem:

- `src/btop.cpp` (Hauptschleife, Runner-Thread), `src/btop_shared.hpp` (Datenmodelle)
- `src/linux/btop_collect.cpp` (alle Datenquellen)
- `src/linux/intel_gpu_top/` (Intel-GPU über die i915-PMU)
- `src/btop_draw.cpp`, `src/btop_theme.cpp`, `src/btop_input.cpp`, `src/btop_menu.cpp`, `src/btop_config.cpp`
- `themes/*.theme`, `CHANGELOG.md` und die offenen Issues mit den meisten Reaktionen

Schreibe `docs/btop-analysis.md` mit:

- Tabelle: Messwert → Datei oder API → Berechnung → nötige Rechte
- Architektur, Threads und Zeichenstrategie
- vollständige Feature- und Tastenliste
- Schwachstellen und häufige Wünsche aus den Issues, die wir besser lösen können

btop steht unter Apache-2.0. Übernimm Konzepte, aber übersetze keinen Code Zeile für Zeile. Werden Teile übernommen (z. B. Theme-Dateien), gehören Lizenz und Quelle dazu.

## Phase 2: Crates auswählen und Architektur festlegen

### Crates

Prüfe jeden Kandidaten auf aktuelle Version, letzte Veröffentlichung, Lizenz, MSRV, Abhängigkeiten und Kosten pro Messung. Begründe die Wahl in `docs/crates.md`, auch die Ablehnungen.

| Bereich | Kandidaten | Hinweis |
|---|---|---|
| TUI | `ratatui`, `crossterm` | crossterm über Ratatui beziehen, damit nur eine Version im Baum liegt |
| CPU, RAM, Prozesse, Netz, Disk, PSI | `procfs` gegen `sysinfo` | Tendenz `procfs` (Linux-only, mehr Details); beide messen, nicht beide einbauen |
| Sensoren | hwmon direkt aus `/sys/class/hwmon` | `lm-sensors` nur bei echtem Mehrwert |
| GPU NVIDIA | `nvml-wrapper` | lädt die Bibliothek zur Laufzeit, Cargo-Feature |
| GPU AMD | `amdgpu-sysfs`, `libamdgpu_top` oder sysfs direkt | Lizenzen beachten: `amdgpu-sysfs` ist LGPL-3.0 |
| GPU Intel | sysfs, DRM-`fdinfo`, i915-PMU über `perf_event_open` | siehe unten |
| Akku | sysfs direkt oder `starship-battery` | |
| Syscalls, Signale | `rustix` oder `nix` | nur eines davon |
| CLI, Config, Fehler, Logs | `clap`, `serde` + `toml`, `color-eyre`, `tracing` | Logs in eine Datei, nie ins TUI |
| Tests, Benchmarks | `insta`, `criterion` | |

### Intel-GPU (auf meinem Laptop der wichtigste Fall)

- Ohne Rechte: Takt aus sysfs, Auslastung meiner eigenen Prozesse über `/proc/<pid>/fdinfo` (`drm-engine-*`).
- Mit `cap_perfmon`: Gesamtauslastung pro Engine (Render, Video, Blitter) über die i915-PMU.
- Eine iGPU hat kein eigenes VRAM und meist keinen eigenen Temperatursensor. Zeige das ehrlich an, statt Werte zu erfinden.
- Die Oberfläche zeigt, welche Quelle aktiv ist, und nennt einen Hinweis, wenn mit `setcap` mehr möglich wäre.

### Architektur

Datenerfassung, Zustand und Darstellung sind strikt getrennt:

```text
src/
├── main.rs        # CLI, terminal setup, wiring only
├── app/           # state, actions, update logic (no I/O, no rendering)
├── collect/       # one module per source: cpu, mem, disk, net, sensors, battery, process
│   └── gpu/       # trait GpuBackend + intel, amd, nvidia
├── model/         # plain snapshot types, ring-buffer history
├── ui/            # layout, one module per panel, custom widgets (graph, meter)
├── theme/         # gradients, thresholds, btop theme parser
├── config/
└── input/         # key and mouse mapping -> actions
```

- Collector laufen außerhalb des UI-Threads und schicken Snapshots über einen begrenzten Kanal. Eine hängende Quelle (z. B. ein totes NFS-Mount) darf die Oberfläche nicht blockieren.
- Jeder Collector bekommt seinen Wurzelpfad (`/proc`, `/sys`) übergeben, damit Tests mit Fixtures laufen.
- Raten werden aus der tatsächlich vergangenen Zeit berechnet, nicht aus dem eingestellten Intervall. Zählerüberläufe, Suspend und verschwundene Geräte abfangen.
- Prozesse über PID **und** Startzeit identifizieren, damit nie ein wiederverwendeter PID ein Signal bekommt.
- Kein `unwrap()` oder `expect()` außerhalb von Tests. `unsafe` nur gekapselt und mit `// SAFETY:`-Kommentar.
- Der Verlauf für das Zurückspulen (10 Minuten, Phase 5) wird schon jetzt eingeplant: Panels zeichnen immer aus einem übergebenen Snapshot und nie aus Live-Daten. Schätze den Speicherbedarf in Phase 2 ab.
- Kein async, solange kein klarer Grund dafür dokumentiert ist.

Lege mir am Ende dieser Phase vor: Crate-Tabelle, Modulplan und ein ASCII-Layout für 80x24, 120x40 und ein Ultrawide-Terminal mit etwa 400 Spalten.

## Phase 3: MVP

- Panels: CPU (gesamt und pro Kern, Takt, Load, Temperatur), RAM und Swap, Disks (Belegung, Lesen/Schreiben, Auslastung), Netzwerk (Down/Up pro Interface), GPU, Prozesse
- Verlaufsgraphen mit Braille-Zeichen, Rückfall auf Blockzeichen
- Prozessliste: sortieren, filtern, scrollen, Baumansicht, Signal senden (immer mit Bestätigung und Anzeige von Name und PID)
- Vim-Tasten, Pfeiltasten, Maus, Hilfe mit `?`
- Terminal wird bei Ende, Fehler, Panic, SIGTERM und Ctrl-Z/`fg` sauber wiederhergestellt

### Farben nach Auslastung

CPU, RAM, Swap, GPU, Temperatur, Disk-I/O und Netzwerk ändern ihre Farbe stufenlos. Alle nutzen **eine** gemeinsame Funktion: Prozentwert → Farbe.

| Prozent | Farbe |
|---|---|
| 0 | Grün |
| 50 | Gelb |
| 75 | Orange |
| 90 und mehr | Rot |

Nicht jeder Wert ist von sich aus ein Prozentwert. So wird umgerechnet:

- **RAM**: `(MemTotal - MemAvailable) / MemTotal`, damit Cache nicht als belegt zählt.
- **Temperatur**: zwischen 30 °C und dem kritischen Wert des Sensors (`temp*_crit`, sonst `temp*_max`, sonst 95 °C, konfigurierbar).
- **Disk-I/O**: Anteil der Zeit, in der das Gerät beschäftigt war (`io_ticks`), nicht MB/s. Bei NVMe steht in der Hilfe, dass 100 % nicht voll ausgelastet bedeutet.
- **Netzwerk**: Anteil an der Link-Geschwindigkeit aus `/sys/class/net/*/speed`. Fehlt sie (WLAN, VPN), gilt ein Wert aus der Config, sonst der gleitende Spitzenwert.

Schwellen und Farben sind pro Messwert konfigurierbar. Truecolor, 256 Farben, 16 Farben und `NO_COLOR` werden unterstützt. Farbe ist nie die einzige Information: Der Zahlenwert steht immer daneben.

## Phase 4: Funktionen auf dem Niveau von btop

- Config unter `$XDG_CONFIG_HOME/<projekt>/config.toml`, kommentierte Vorlage per `--default-config`, verständliche Fehlermeldung mit Zeilennummer
- btop-Themes (`.theme`) direkt laden, dazu ein eigenes Standard-Theme
- Layout-Presets und ein- und ausblendbare Panels, Optionsmenü im Programm
- CPU-Leistung in Watt (RAPL), Akku, Lüfter, Uptime
- Prozessdetails, einem Prozess folgen, Anzeige pausieren
- Einstellbares Intervall

## Phase 5: Mehr als btop

Alle Punkte sind fest eingeplant. Setze sie in dieser Reihenfolge um, jeden als eigenen Commit mit Tests. Halte nach 5a und nach 5b an und warte auf mein OK.

### 5a: Analyse

1. **PSI** (`/proc/pressure`): zeigt, ob CPU, RAM oder I/O gerade wirklich bremst
2. **Pro Prozess**: Disk-I/O und GPU-Nutzung als sortierbare Spalten
3. **Gruppierung** nach cgroup: systemd-Unit, LXC, Docker, Proxmox-VM, mit Summen pro Gruppe. Die Zuordnung kommt aus `/proc/<pid>/cgroup` und funktioniert auch ohne Zugriff auf den Docker-Socket.
4. **Zurückspulen über 10 Minuten**:
   - Alle Panels zeigen den Stand des gewählten Zeitpunkts, auch die Prozessliste.
   - Tasten für 1 s, 10 s und 1 min vor und zurück sowie zurück zu Live. Dazu eine Zeitleiste, die CPU-Spitzen und Alarme markiert.
   - Während des Zurückspulens läuft die Erfassung weiter. Ein deutlicher Hinweis zeigt, dass die Ansicht nicht live ist und wie alt sie ist.
   - Gespeichert wird höchstens ein Stand pro Sekunde, auch bei kürzerem Intervall. Die 10 Minuten gelten also immer. Dauer konfigurierbar, Standard `history_minutes = 10`.
   - Pro Stand: alle Gesamtwerte plus die Vereinigung der Top 20 Prozesse nach CPU, RAM, Disk-I/O und GPU. Die Oberfläche sagt, dass die Prozessliste in der Vergangenheit gekürzt ist.
   - Nur im RAM, nichts auf der Platte. Namen und Befehlszeilen nur einmal speichern und referenzieren.
   - Signale und Prioritätsänderungen sind in der Vergangenheit gesperrt.

### 5b: Steuerung und Export

5. **Alarme**: Schwellwert länger als X Sekunden überschritten → Markierung im UI und auf der Zeitleiste, optional Desktop-Benachrichtigung. Mit Hysterese, damit nichts flackert.
6. **Prozesssteuerung**: einfrieren und fortsetzen, `nice` und `ionice` ändern, mit Bestätigung
7. **CPU-Drosselung**: Throttling-Ereignisse und Governor anzeigen
8. **Headless-Modus**: `--once --json` für Skripte, mit Versionsnummer im Schema
9. **Prometheus-Endpunkt** für Grafana: standardmäßig aus, nur auf `127.0.0.1`, Adresse konfigurierbar. Befehlszeilen werden nie exportiert, weil darin Passwörter stehen können.

Nicht Teil des Projekts: Windows, macOS, Plugin-System, Fernzugriff auf andere Hosts.

## Phase 6: Qualität und Auslieferung

- `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings` und `cargo test` laufen ohne Fehler, ebenso `cargo deny check`
- Unit-Tests mit Fixtures aus `/proc` und `/sys`, auch für fehlende, leere und kaputte Dateien. Fixtures enthalten keine Hostnamen, IPs, Seriennummern oder Benutzernamen.
- Snapshot-Tests mit `TestBackend` für alle drei Layoutgrößen
- Ziele auf dem ThinkPad bei 1 s Intervall: unter 1 % CPU-Gesamtlast, unter 30 MB RSS (mit vollem 10-Minuten-Verlauf unter 50 MB), Start unter 200 ms. Miss gegen btop unter gleichen Bedingungen und berichte die echten Zahlen, auch wenn ein Ziel verfehlt wird.
- Statischer musl-Build ohne NVIDIA für Debian und Proxmox, damit die glibc-Version keine Rolle spielt
- README mit Installation, Tasten, Config und dem `setcap`-Befehl samt Erklärung, was die Rechte erlauben
- Shell-Completions, Manpage, CI für GitHub und ein PKGBUILD

## Start

Lege zuerst eine `CLAUDE.md` mit den dauerhaften Regeln aus diesem Auftrag an (unter 80 Zeilen, mit Verweis auf den Skill und `docs/`) und speichere diesen Auftrag als `docs/spec.md`. Beginne danach mit Phase 0.
