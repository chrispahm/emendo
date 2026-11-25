# GlitchTip auf dem GitLab-Host

GlitchTip 6 (selbst gehostete Sentry-Fork) nimmt Emendos Telemetrie —
Fehlerberichte und erweitertes Vorschlags-Feedback — unter
`https://git-bw.thuenen.de/glitchtip/` entgegen. Es läuft per docker compose
auf dem GitLab-Host, ist nur über den nginx von GitLab erreichbar, und es wird
kein Port ins Netz offengelegt (der GlitchTip-Port ist nur an
`127.0.0.1:8000` gebunden). Die Daten (Postgres, Redis) liegen unter
`/srv/glitchtip`, alle Variablen in `.env` in diesem Verzeichnis
(`.env.example` kopieren und ausfüllen; `.env` wird nicht committet).

Achtung: Es darf keine GitLab-Nutzerin, kein GitLab-Benutzer und keine Gruppe
mit dem Namen `glitchtip` geben — die nginx-Location würde sie verdecken.

## Einrichtung

Auf dem GitLab-Host (der User ist in der Gruppe `docker`; nur das Anlegen
des Verzeichnisses braucht sudo):

```bash
sudo mkdir -p /srv/glitchtip/postgres /srv/glitchtip/redis
sudo chown "$USER": /srv/glitchtip
```

Das Repo liegt nicht auf dem Server: `compose.yml` und `.env.example` vom
Laptop kopieren und `.env` daraus machen.

```bash
scp scripts/telemetry/server/compose.yml scripts/telemetry/server/.env.example gitlab:/srv/glitchtip/
ssh gitlab
cd /srv/glitchtip && cp .env.example .env && chmod 600 .env
```

`.env` ausfüllen:

```bash
openssl rand -hex 32    # → SECRET_KEY
openssl rand -hex 32    # → POSTGRES_PASSWORD
```

Stack starten und das Entwickler-Konto anlegen:

```bash
docker compose up -d
docker compose exec web ./manage.py createsuperuser
```

Alternativ über das Web registrieren: `ENABLE_USER_REGISTRATION=true` in
`.env` setzen, `docker compose up -d` erneut ausführen, das Konto anlegen und
die Variable danach wieder auf `false` stellen (in `.env.example` ist sie
schon `false` — die offene Registrierung bleibt also aus).

Danach im UI eine Organisation und das Projekt `emendo` anlegen. Die DSN
steht unter *Projekt-Einstellungen → Client Keys (SDK Setup)*.

## Spike: Sub-Pfad, nur lokal

`BASE_PATH=/glitchtip` setzt `FORCE_SCRIPT_NAME` von Django; die Index-Seite
bekommt `<base href="/glitchtip/">`, der Browser fragt die statischen Dateien
also unter `/glitchtip/static/…` an. GlitchTip 6.2.6 liefert sie aber nur unter
`/static/…` aus. Ergebnis des Spikes (24.11.2026): Nur die Variante
**„Präfix abstreifen“** (`proxy_pass http://127.0.0.1:8000/;`, mit
Schrägstrich) bedient das UI; mit „Präfix behalten“ antworten alle
`/glitchtip/static/*` mit 404. HTML und API funktionieren mit beiden. Der
Quellcode von GlitchTip (master) behandelt den Präfix inzwischen auch bei
statischen Dateien — nach einem Major-Update (7) den Spike daher wiederholen.

`spike-nginx.conf` startet beide Varianten nebeneinander: Port 8098 behält
den Präfix, Port 8099 streift ihn ab. Spike starten (kein sudo, aus dem
Verzeichnis mit der Datei) und lokal tunneln:

```bash
docker run -d --rm --name glitchtip-spike-nginx --network host \
  -v $PWD/spike-nginx.conf:/etc/nginx/nginx.conf:ro nginx:alpine

ssh -N -L 8099:127.0.0.1:8099 gitlab
```

Für den Login über den Tunnel muss `http://localhost:8099` in
`CSRF_TRUSTED_ORIGINS` stehen (danach wieder entfernen). `localhost`, nicht
`127.0.0.1`: Nur dort nimmt der Browser die `Secure`-Cookies auch über HTTP an.

Checkliste (am Laptop: `http://localhost:8099/glitchtip/`):

- [ ] UI: lädt, Login funktioniert, und man kann eine Organisation und das
      Projekt `emendo` anlegen.
- [ ] Ingestion: `sentry-cli send-event` mit der Spike-DSN
      (`http://<key>@localhost:8099/glitchtip/<project-id>`) oder das
      Minimal-Envelope unten taucht im UI auf.
- [ ] Löschung: siehe unten "Löschen nach Install-ID" — die Antwort ist dort
      dokumentiert.

Minimal-Envelope für den Ingestion-Check (Projektkennung anpassen, hier `1`):

```bash
EVENT='{"event_id":"b24df618f5cf4e3c9b96f1e4e8f0d2c1","timestamp":"2026-01-01T00:00:00.000000Z","level":"info","message":"glitchtip-spike"}'
ENVELOPE=$(printf '{"sent_at":"2026-01-01T00:00:00.000000Z","project_id":1,"sdk":{"name":"sentry.test","version":"1"}}\n{"type":"event","length":132}\n%s' "$EVENT")
curl -sS -X POST --data-binary "$ENVELOPE" \
  http://localhost:8099/glitchtip/api/1/envelope/
```

`200` oder `202` plus das Event im UI bedeutet: Ingestion funktioniert.
Aufschreiben, welche Präfix-Variante funktioniert hat. Falls keine Variante
das UI bedient, ist das der Entscheidungspunkt für einen anderen
Hostingsweg — stoppen und an die Entwicklerin/den Entwickler melden; den
GitLab-nginx nicht ändern.

Danach: `docker rm -f glitchtip-spike-nginx`.

## Produktiver nginx (Entwickler, sudo)

```bash
# Spike-Container entfernen:
docker rm -f glitchtip-spike-nginx

# Snippet an die GitLab-Konfiguration anhängen (aus dem Repo-Verzeichnis):
sudo tee -a /etc/gitlab/gitlab.rb < scripts/telemetry/server/gitlab.rb.snippet

# Neukonfigurieren:
sudo gitlab-ctl reconfigure
```

Verifizieren:

```bash
curl -sI https://git-bw.thuenen.de/glitchtip/   # → 200 oder 302 zum Login
curl -sI https://git-bw.thuenen.de/             # → immer noch GitLab
```

Dann ein Test-Event mit der echten DSN senden und im UI ansehen.
`gitlab.rb.snippet` ist so wie kopiert gültiges Ruby: Im doppelt
angeführten String sind alle nginx-`$`-Variablen bereits als `\$` escaped.

## DSN in den Preset

Achtung: Das UI zeigt die DSN **ohne** den Sub-Pfad an
(`https://<key>@git-bw.thuenen.de/<project_id>`), weil GlitchTip sie nur aus
`GLITCHTIP_DOMAIN` baut. Mit dieser DSN gingen die Events an GitLab. Den Pfad
in `GLITCHTIP_DOMAIN` aufzunehmen hilft nicht: An mehreren Stellen hängt
GlitchTip Pfade, die den Präfix schon enthalten, an diese Domain an, und der
Präfix stünde dann doppelt da. Also `/glitchtip` von Hand einfügen.

Die DSN des Projekts in der Form
`https://<key>@git-bw.thuenen.de/glitchtip/<project_id>` kommt als
`telemetry_url` in den Preset: lokal in `src-tauri/preset/settings.json`
(ist nicht in git), in CI als Secret `EMENDO_PRESET`. Die App sendet nur,
wenn die Anwenderin oder der Anwender den jeweiligen Schalter aktiviert hat.

## Backup und Restore

```bash
# -T: kein TTY, sonst könnten CR/LF-Zeilenendungen in den Dump geraten
docker compose exec -T postgres pg_dump -U postgres glitchtip > /srv/glitchtip/backup-$(date +%F).sql
```

Restore (zuerst den App-Container stoppen, damit während des Restore nichts
geschrieben wird):

```bash
docker compose stop web
docker compose exec -T postgres psql -U postgres -d glitchtip < /srv/glitchtip/backup-$(date +%F).sql
docker compose start web
```

## Update

```bash
docker compose pull && docker compose up -d
```

Migrationen laufen beim Start des `web`-Containers automatisch.

## Löschen nach Install-ID

Es gibt keine API, um einzelne Events zu löschen. Die API löscht ganze
Issues:

```bash
curl -s -X DELETE \
  -H "Authorization: Bearer $GLITCHTIP_TOKEN" \
  "https://git-bw.thuenen.de/glitchtip/api/0/organizations/<org>/issues/?query=user.id:<install-id>&project=<project-id>"
```

Das Token wird unter *User Settings → API Tokens* angelegt und braucht den
Scope `event:write` oder `event:admin`, sonst nichts: `delete.mjs` liest die
numerische Projekt-ID aus den Issues der Installation, nicht vom
Projekt-Endpoint (der bräuchte zusätzlich `project:read`). Im Betrieb geprüft
(25.11.2026): `delete.mjs --install <A>` löschte genau die zwei Issues von A,
die Issues von B und C blieben; ein zweiter Lauf meldet „nothing to delete“. `query=key:value` filtert auf
Issue-Tags; bei der Ingestion wird das `user.id` des Events zum Tag
`user.id`. Weil ein Issue ansonsten die Events aller Installationen
gruppiert, hängt Emendo die Install-ID als letzten Teil an das Fingerprint
jedes Events (`[<kind>, <klasse>, <install-id>]`, SDK-Events ohne eigenes
Fingerprint `["{{ default }}", <install-id>]`), sodass jedes Issue nur die
Events einer einzigen Installation enthält (im Spike geprüft: gleiche Fehler
zweier Installationen landen in zwei Issues, jedes mit dem Tag `user.id`) — dieser Aufruf löscht dann exakt
die Daten dieser Installation. Alle Events verschwinden ohnehin nach
30 Tagen automatisch (siehe unten).

Nützliche List-Endpoints:

- Events eines Projekts:
  `GET https://git-bw.thuenen.de/glitchtip/api/0/projects/<org>/<project>/events/`
  (Cursor-Pagination über den `Link`-Header).
- Ein Event als rohes JSON:
  `GET https://git-bw.thuenen.de/glitchtip/api/0/organizations/<org>/issues/<issue-id>/events/<event-id>/json/`.

## Retention und Scrubbing

- Alle Events werden nach 30 Tagen gelöscht: `GLITCHTIP_RETENTION_DAYS=30`
  und `GLITCHTIP_EVENT_RETENTION_DAYS=30` in `.env` (Standard wäre 90).
- GlitchTip scrubt schon bei der Ingestion: Schlüsselnamen wie `password`,
  `token`, `key` und Kartenzahlen werden maskiert. Das ist pro Projekt
  eingeschaltet und für Emendo harmlos, das keine solchen Schlüssel sendet.

## Client-Log

Die lokale Log-Datei von Emendo liegt bei:

- macOS: `~/Library/Logs/org.emendo.app/emendo.log` (rotiert bei 5 MB nach
  `emendo.log.1`)
- Windows: `%LOCALAPPDATA%\org.emendo.app\logs\emendo.log`

## Dienste

| Dienst | Image | Rolle |
|---|---|---|
| `postgres` | `postgres:18` | Datenbank (`max_locks_per_transaction=512`), Daten in `/srv/glitchtip/postgres` |
| `redis` | `valkey/valkey:9` | Warteschlange und Cache, Daten in `/srv/glitchtip/redis` |
| `web` | `glitchtip/glitchtip:6` | `SERVER_ROLE=all_in_one`; nur `127.0.0.1:8000` |

Die Postgres-18-Images speichern ihre Daten in `/var/lib/postgresql/18/docker`,
nicht mehr in `/var/lib/postgresql/data` wie in älteren Anleitungen; deshalb
bindet `compose.yml` das Host-Verzeichnis an `/var/lib/postgresql` ein.
