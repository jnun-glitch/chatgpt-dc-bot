# Community-Bot (Rust)

Hier entsteht die neue Rust-Version neben dem bestehenden Python-Bot. Der Python-Code bleibt vorerst als Referenz im Repository. Die Rust-Version ist noch kein vollständiger Ersatz; Funktionen werden schrittweise übernommen.

Scratch-AI-Befehle und Aufrufe des nicht mehr verfügbaren Scratch-AI-Dienstes sind absichtlich nicht enthalten.

## Bereits verfügbar

- `/ping` und `/help`
- `/youtube` für öffentliche Kanalstatistiken
- `/notify youtube_add`, `/notify youtube_list`, `/notify youtube_remove` und `/notify youtube_test`
- YouTube-Upload-Alerts über RSS/Atom-Feeds mit dauerhafter Speicherung in SQLite
- Serverseitige Berechtigungsprüfung: Alert-Verwaltung benötigt „Server verwalten“

Für Upload-Alerts genügt eine YouTube-Kanal-ID mit `UC...`. Handles und Kanal-Links sowie `/youtube` benötigen `YOUTUBE_API_KEY`. Beim Hinzufügen wird der aktuelle Feed-Stand gespeichert, damit vorhandene Videos nicht als neue Uploads gemeldet werden.

Feeds werden standardmäßig alle 120 Sekunden abgefragt. Erlaubt sind 30 bis 3600 Sekunden. Die Antwortgröße wird vor dem Parsen begrenzt. Alert-Nachrichten erwähnen keine Rollen und nicht `@everyone`. Bitte nur einen Bot-Prozess pro Datenbank betreiben, damit nicht mehrere Poller doppelte Nachrichten senden.

Discord-Nachricht und SQLite-Cursor lassen sich nicht gemeinsam in einer Transaktion speichern. Sollte der Prozess direkt nach dem Senden und vor dem Speichern des neuen Cursors abstürzen, kann ein Alert beim nächsten Start doppelt erscheinen.

## Einrichtung

1. Installiere die aktuelle stabile Rust-Version über [rustup.rs](https://rustup.rs/).
2. Erstelle für den neuen Bot eine **eigene Discord-Anwendung und einen eigenen Bot-Token**. Zwei gleichzeitig laufende Prozesse können nicht denselben Bot-Token verwenden; außerdem ersetzt die Rust-Version beim Start die Slash-Commands dieser Anwendung.
3. Lade den Bot mit den Scopes `bot` und `applications.commands` ein. In Alert-Kanälen braucht er `View Channel`, `Send Messages` und `Embed Links`. Alert-Befehle stehen nur Personen mit „Server verwalten“ zur Verfügung.
4. Kopiere `.env.example` nach `.env` und trage `DISCORD_TOKEN` ein. Ergänze bei Bedarf den YouTube-API-Key. `.env` darf nicht committet werden.
5. Starte den Bot aus diesem Verzeichnis mit `cargo run --release`.

Für schnelle Command-Updates während der Entwicklung kannst du `DEV_GUILD_ID` setzen. Ohne diesen Wert werden Slash-Commands global registriert; Discord kann etwas Zeit brauchen, bis sie überall sichtbar sind. Der Bot verwendet keine privilegierten Gateway-Intents und liest keine Nachrichteninhalte.

| Variable | Pflicht | Standard | Zweck |
|---|---:|---|---|
| `DISCORD_TOKEN` | Ja | — | Discord-Bot-Token |
| `YOUTUBE_API_KEY` | Für Handles und Statistiken | — | YouTube Data API v3 |
| `DATABASE_PATH` | Nein | `data/bot.sqlite3` | SQLite-Datei |
| `YOUTUBE_POLL_INTERVAL_SECONDS` | Nein | `120` | Feed-Intervall, 30–3600 Sekunden |
| `DEV_GUILD_ID` | Nein | — | Testserver für schnelle Command-Registrierung |

## Portierungsstatus

Der Rust-Bot ersetzt den Python-Bot noch nicht. Noch zu prüfen und zu portieren sind Moderation und AutoMod, Audit-Logs, Server-/Rollen-Setup, Tickets und Verifizierung, Community- und Level-Funktionen, Twitch-/X-Alerts, Musik und Voice-Transkription, Backups, Dashboard, Minecraft-Status sowie Schematics und Resourcepacks. KI-Funktionen sind im ersten Rust-Umfang nicht enthalten; falls sie später gewünscht sind, braucht es eine gesonderte Entscheidung zu einem verfügbaren Anbieter.

## Prüfungen

Der Rust-GitHub-Workflow prüft Formatierung, Kompilierung und Unit-Tests. Die Tests decken YouTube-Eingaben, Atom-Feed-Verarbeitung, Alert-Cursor und SQLite-Alert-Verwaltung ab. Eine echte Discord-Verbindung und Live-Abfragen bei YouTube benötigen Zugangsdaten und einen Testserver.
