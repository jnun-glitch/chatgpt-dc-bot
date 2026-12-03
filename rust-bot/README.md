# Community-Bot (Rust)

Hier entsteht die neue Rust-Version neben dem bestehenden Python-Bot. Der Python-Code bleibt vorerst als Referenz im Repository. Die Rust-Version ist noch kein vollständiger Ersatz; Funktionen werden schrittweise übernommen.

Scratch-AI-Befehle und Aufrufe des nicht mehr verfügbaren Scratch-AI-Dienstes sind absichtlich nicht enthalten.

## Bereits verfügbar

- `/ping` und `/help`
- `/kick`, `/ban` und `/unban` mit serverseitiger und zur Laufzeit geprüfter Discord-Berechtigung
- `/youtube` für öffentliche Kanalstatistiken
- `/twitch` für den aktuellen Live-Status eines Kanals
- `/notify youtube_add`, `/notify youtube_list`, `/notify youtube_remove` und `/notify youtube_test`
- `/notify twitch_add`, `/notify twitch_list`, `/notify twitch_remove` und `/notify twitch_test`
- YouTube-Upload-Alerts über RSS/Atom-Feeds mit dauerhafter Speicherung in SQLite
- Twitch-Live-Alerts über die offizielle Helix-API mit App-Zugangsdaten
- Serverseitige Berechtigungsprüfung: Alert-Verwaltung benötigt „Server verwalten“

Für Upload-Alerts genügt eine YouTube-Kanal-ID mit `UC...`. Handles und Kanal-Links sowie `/youtube` benötigen `YOUTUBE_API_KEY`. Beim Hinzufügen wird der aktuelle Feed-Stand gespeichert, damit vorhandene Videos nicht als neue Uploads gemeldet werden.

Twitch benötigt `TWITCH_CLIENT_ID` und `TWITCH_CLIENT_SECRET` aus einer Twitch-Entwickleranwendung. Beide Werte müssen gemeinsam gesetzt werden. Twitch-Alerts fragen denselben Stream pro Bot-Poll nur einmal ab. Ist ein Kanal beim Einrichten bereits live, wird dieser laufende Stream als Ausgangspunkt gespeichert und nicht sofort erneut gemeldet.

YouTube-Feeds und Twitch-Live-Status werden standardmäßig alle 120 Sekunden abgefragt. Erlaubt sind 30 bis 3600 Sekunden. Die Antwortgröße wird vor dem Parsen begrenzt. Alert-Nachrichten erwähnen keine Rollen und nicht `@everyone`. Bitte nur einen Bot-Prozess pro Datenbank betreiben, damit nicht mehrere Poller doppelte Nachrichten senden.

Discord-Nachricht und SQLite-Cursor lassen sich nicht gemeinsam in einer Transaktion speichern. Sollte der Prozess direkt nach dem Senden und vor dem Speichern des neuen Cursors abstürzen, kann ein Alert beim nächsten Start doppelt erscheinen.

## Einrichtung

1. Installiere die aktuelle stabile Rust-Version über [rustup.rs](https://rustup.rs/).
2. Erstelle für den neuen Bot eine **eigene Discord-Anwendung und einen eigenen Bot-Token**. Zwei gleichzeitig laufende Prozesse können nicht denselben Bot-Token verwenden; außerdem ersetzt die Rust-Version beim Start die Slash-Commands dieser Anwendung.
3. Lade den Bot mit den Scopes `bot` und `applications.commands` ein. In Alert-Kanälen braucht er `View Channel`, `Send Messages` und `Embed Links`. Alert-Befehle stehen nur Personen mit „Server verwalten“ zur Verfügung.
4. Kopiere `.env.example` nach `.env` und trage `DISCORD_TOKEN` ein. Ergänze je nach Nutzung YouTube- und Twitch-Zugangsdaten. `.env` darf nicht committet werden.
5. Starte den Bot aus diesem Verzeichnis mit `cargo run --release`.

Für schnelle Command-Updates während der Entwicklung kannst du `DEV_GUILD_ID` setzen. Ohne diesen Wert werden Slash-Commands global registriert; Discord kann etwas Zeit brauchen, bis sie überall sichtbar sind. Der Bot verwendet keine privilegierten Gateway-Intents und liest keine Nachrichteninhalte.

| Variable | Pflicht | Standard | Zweck |
|---|---:|---|---|
| `DISCORD_TOKEN` | Ja | — | Discord-Bot-Token |
| `YOUTUBE_API_KEY` | Für Handles und Statistiken | — | YouTube Data API v3 |
| `TWITCH_CLIENT_ID` | Optional, gemeinsam mit Secret | — | Twitch-Anwendung |
| `TWITCH_CLIENT_SECRET` | Optional, gemeinsam mit Client-ID | — | Twitch-App-Secret |
| `DATABASE_PATH` | Nein | `data/bot.sqlite3` | SQLite-Datei |
| `SOCIAL_POLL_INTERVAL_SECONDS` | Nein | `120` | YouTube-/Twitch-Poll-Intervall, 30–3600 Sekunden |
| `DEV_GUILD_ID` | Nein | — | Testserver für schnelle Command-Registrierung |

X-Alerts und sämtliche KI-Befehle sind im Rust-Bot nicht enthalten. Die Scratch-Datei-Analyse `/analyze` wird ebenfalls nicht übernommen.

## Portierungsstatus

Der Rust-Bot ersetzt den Python-Bot noch nicht. Weitere Moderationsfunktionen und AutoMod, Audit-Logs, Server-/Rollen-Setup, Tickets und Verifizierung, Community- und Level-Funktionen, YouTube-Abo-Tracking, Twitch EventSub und Abo-Tracking, Musik und Voice-Transkription, Backups, Dashboard, Minecraft-Status sowie Schematics und Resourcepacks fehlen noch. X und alle KI-Befehle sind ausdrücklich ausgeschlossen.

## Prüfungen

Der Rust-GitHub-Workflow prüft Formatierung, Kompilierung und Unit-Tests. Die Tests decken YouTube- und Twitch-Eingaben, Atom-Feed-Verarbeitung, Live-Stream-Deduplizierung und guild-scoped SQLite-Alert-Verwaltung ab. Eine echte Discord-Verbindung und Live-Abfragen bei YouTube oder Twitch benötigen Zugangsdaten und einen Testserver.
