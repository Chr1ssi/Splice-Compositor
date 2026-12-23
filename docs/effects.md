# Effekte, Screenshots und Übersicht

Alle Effekte sind standardmäßig **aus** und gelten nie für Vollbildfenster, also auch nicht
für Spiele: Direct Scanout und Latenz bleiben unberührt. Einstellungen in `config.toml`
(`Super+Shift+r` lädt neu):

```toml
[effects]
corner_radius = 12       # abgerundete Fenster und Rahmen (logische Pixel, 0-64)
window_opacity = 0.94    # alle Fenster leicht durchsichtig (nie Videofenster)
inactive_opacity = 0.95  # Fenster ohne Fokus (nie Videofenster)
animation_ms = 160       # Übersicht, Einblenden ohne Gleiten (0 = alle Animationen aus)
animation_open_ms = 180  # neue Fenster wachsen und blenden ein (0 = sofort da)
animation_close_ms = 150 # geschlossene Fenster schrumpfen und blenden aus (0 = sofort weg)
animation_move_ms = 250  # Fenster federn an ihren neuen Platz (0 = springen)
animation_workspace_ms = 250 # Workspaces gleiten seitlich (0 = Fenster blenden stattdessen ein)
shadow = 24              # weicher Schatten
blur = 6                 # unscharfes Wallpaper hinter durchsichtigen Fenstern (1-16)

[[rules]]                # Transparenz pro Programm (app_id siehe Log: „new window: app_id=…“)
app_id = "kitty"
opacity = 0.92
```

- **Videofenster** bleiben undurchsichtig, auch ohne Vollbild, und bekommen weder `window_opacity` noch
  `inactive_opacity` noch Blur. Ein Fenster gilt als Video, wenn eine Regel `video = true` setzt (`video = false`
  nimmt es aus), sonst wenn der Client seiner Fläche oder einer Unterfläche den Inhaltstyp `video`
  (`wp-content-type`) gibt oder einen Idle-Inhibitor auf dem Fenster hält (mpv, VLC, solange sie spielen). Browser
  sperren den Bildschirm über das Portal, das kein Fenster nennt: Für sie braucht es eine Regel
  (`app_id = "librewolf"`, `video = true`), dann ist das ganze Browserfenster undurchsichtig.
- Eine Regel mit `opacity` **ersetzt** `window_opacity` für ihr Fenster (`opacity = 1.0` nimmt es aus); die
  Deckkraft ohne Fokus wird darauf multipliziert.

- **Blur** ist „Xray“: Durchsichtige Fenster zeigen eine weichgezeichnete Kopie des
  Wallpapers (samt Layern unter den Fenstern), nicht der Fenster dahinter. Die Kopie wird nur neu
  berechnet, wenn sich das Wallpaper ändert. Ein Fenster ist durchsichtig, wenn seine Deckkraft
  (`window_opacity`, Regel, `inactive_opacity` ohne Fokus) unter 1 liegt und es kein Video ist.
- **Fensteranimationen**: `animation_ms` = 0 schaltet alle ab, auch die anderen. Ein neues Fenster wächst mit Rahmen,
  Schatten und Blur von 90 % auf seine Größe und blendet dabei ein (`animation_open_ms`). Es beginnt damit, sobald das
  Programm zum ersten Mal gezeichnet hat; bis dahin ist nichts zu sehen, auch kein leerer Rahmen. An einen neuen Platz
  auf demselben Monitor federt ein Fenster und schießt dabei etwa 4 % über das Ziel hinaus (`animation_move_ms`); ein
  neues Ziel unterwegs übernimmt seinen Schwung. Beim Ziehen mit der Maus folgen die Fenster dem Zeiger ohne Feder,
  auf einen anderen Monitor springen sie. Ein geschlossenes Fenster schrumpft auf 90 % und blendet aus
  (`animation_close_ms`), auch wenn sein Programm abstürzt: Splice merkt sich dafür, was es zuletzt gezeichnet hat.
  Die anderen Kacheln nehmen den Platz sofort ein, es liegt solange davor. Vollbild, Overlays und Fenster mit
  `block_from_capture` verschwinden sofort, ebenso alles beim Workspace-Wechsel.
- **Workspace-Wechsel**: Der alte Workspace gleitet seitlich hinaus, der neue daneben herein
  (`animation_workspace_ms`): der mit der höheren Nummer von rechts, der Gaming-Workspace ist der letzte. Vollbildfenster
  gleiten mit; Leiste, Wallpaper, angeheftete Fenster (`sticky`), Overlays und das Scratchpad bleiben stehen. Schaltet
  man unterwegs zurück oder weiter, geht es von dort aus, wo die Workspaces gerade sind. Aus der Übersicht heraus
  gleitet nichts, sie zoomt selbst in den gewählten Workspace. Mit `animation_workspace_ms` = 0 blenden die Fenster nur
  ein (`animation_ms`).
- **Wallpaper-Wechsel**: Mit `animation_ms` > 0 blendet ein neues Wallpaper in 600 ms über das alte (ease-out).
- **Shell**: Mit `animation_ms` > 0 blenden Panels, Launcher, Tray-Menüs und das Ausschaltmenü (samt Abdunkelung)
  in 120 ms ein (ease-out); geschlossen verschwinden sie sofort.
  Dasselbe Bild für eine andere Monitorgröße ersetzt das alte ohne Überblendung. Wechselt man mitten in der
  Überblendung, verschwindet das auslaufende Bild sofort. Der Blur zeigt während der Überblendung noch das
  alte Wallpaper und springt danach um.
- **Cyberdeck-Stil** (`[appearance] style = "cyberdeck"`, siehe `docs/shell.md`): Mit `corner_radius` > 0 bekommen
  Fenster statt gerundeter abgeschrägte Ecken oben links und unten rechts (die Abschrägung ist `corner_radius` lang,
  auch beim Blur-Hintergrund), die Rahmenlinie folgt dem Schnitt, und am fokussierten Fenster stehen an den anderen
  beiden Ecken (oben rechts, unten links) Klammern in der Rahmenfarbe knapp außerhalb des Rahmens (16 Pixel lang).
  Mit `shadow` > 0 wird der Schatten zum Leuchten in der Rahmenfarbe, ohne den Versatz nach unten, und zwar nur um
  das fokussierte Fenster; die anderen haben weder Klammern noch Leuchten noch Schatten. `corner_radius = 0` schaltet das alles aus, `style = "default"` stellt Rundung und
  schwarzen Schatten wieder her. Auch das gilt nie für Vollbildfenster.
- Die Shader wurden nested (Mesa) getestet; auf der NVIDIA-Hardware bitte kurz ansehen. Kompilieren
  sie nicht oder schlägt die Berechnung fehl, steht einmal eine Warnung im Log und der Effekt bleibt
  bis zum nächsten Neuladen der Konfiguration aus.

## Bewegtes Wallpaper

Das Wallpaper kann kurz „glitchen“ (in Bänder zerreißen, verrutschen, die Farbkanäle aufspalten) und Partikel
tragen: Staub, der aufsteigt und funkelt, Regen oder Schnee. Beides ist standardmäßig aus:

```toml
[wallpaper_effects]
glitch = 0.4              # wie oft: 0 = nie, 1 = alle paar Sekunden (im Mittel 40 s bis 3 s)
glitch_strength = 1.0     # wie weit verschoben und aufgespalten wird (0.1-2.0)
particles = "dust"        # "none", "dust", "rain" oder "snow" für Wallpaper ohne eigene Regel
dust = 0.8                # Helligkeit je Partikelart (0.0-2.0)
rain = 0.9
snow = 0.9

[[wallpaper_rules]]       # Partikel pro Wallpaper: Dateiname, `*` als Platzhalter
file = "wallhaven-lyj56q.jpg"
particles = "snow"
```

- Von mehreren passenden `[[wallpaper_rules]]` gilt die letzte. Ohne gewähltes Wallpaper gilt `particles`.
- **Im Commandcenter** (Seite „Wallpaper“, nur mit einem Wallpaper-Bild) lassen sich beide umschalten, ohne die
  Konfiguration anzufassen; die Wahl bleibt über Neustarts und das Neuladen der Konfiguration erhalten:
  - *Partikel* gelten nur für das aktuelle Bild (`$XDG_STATE_HOME/splice/wallpaper-particles`, eine Zeile
    `art dateiname` je Wallpaper) und gehen `[[wallpaper_rules]]` und `particles` vor. Löschen der Zeile (oder der
    Datei) gibt das Wallpaper wieder der Konfiguration zurück. Die Helligkeit kommt weiter aus `dust`, `rain` und
    `snow`.
  - *Glitch* gilt für alle Wallpaper: Aus, Selten, Mittel, Oft entsprechen `glitch` = 0, 0.15, 0.4, 0.85
    (`$XDG_STATE_HOME/splice/wallpaper-glitch`: `off`, `rare`, `medium`, `often`) und gehen `glitch` vor; ohne Wahl
    ist die Stufe markiert, die `glitch` am nächsten liegt. Die Stärke kommt weiter aus `glitch_strength`. Löschen der
    Datei gibt den Glitch wieder der Konfiguration zurück.
- Die Partikel laufen in Desktop-Koordinaten über alle Monitore durch. Staub schimmert leicht in der Farbe des aktiven Rahmens,
  Regen und Schnee bleiben weiß.
- **Kosten**: Die Partikel bewegen sich 30-mal pro Sekunde und lassen dafür die Monitore neu zeichnen, auf denen sie
  zu sehen sind; ein Mausklick oder neuer Fensterinhalt bewegt sie nicht zusätzlich. Ein Glitch dauert 120-450 ms und
  zeichnet in dieser Zeit etwa alle 80 ms ein neues Bild, dazwischen kostet er nichts.
- **Nie** auf einem Monitor mit Vollbildfenster (Spiele behalten Direct Scanout und ihr Timing) und nicht, solange
  die Sitzung gesperrt ist. Der Blur hinter durchsichtigen Fenstern zeigt immer das ruhige Wallpaper.
- Kompilieren die Shader nicht, steht einmal eine Warnung im Log und das Wallpaper bleibt still bis zum nächsten
  Neuladen der Konfiguration.

## Screenshots

| Taste | Wirkung |
|---|---|
| `Super+s` | Bereich ziehen oder Fenster anklicken (Enter = ganzer Monitor, Esc/Rechtsklick = abbrechen) |
| `Super+Shift+s` | Monitor unter dem Mauszeiger |
| `Super+Ctrl+s` | fokussiertes Fenster (mit Rahmen) |

Farbpipette (`color_picker`, ohne Standardtaste): Neben dem Mauszeiger zeigt eine Lupe die Pixel
darum, das mittlere markiert; die Bar zeigt dessen Hex-Wert. Ein Klick (oder Enter) kopiert ihn als
`#rrggbb` in die Zwischenablage und meldet ihn mit einem Farbfeld, Esc oder eine andere Maustaste
bricht ab. Die Farbe kommt wie bei Screenshots aus dem fertigen Bild, ohne Cursor und Lupe.

Das PNG landet in `screenshot_directory` (Standard `~/Bilder/Screenshots`, Name
`Screenshot_JJJJ-MM-TT_HH-MM-SS.png`) und in der Zwischenablage (braucht `wl-copy`); mit
`notify-send` gibt es eine Benachrichtigung. Cursor und Auswahl-Overlay sind nie im Bild.

## Workspace-Übersicht

`Super+Tab` zeigt auf **jedem Monitor** alle seine Workspaces als Vorschau mit den echten Fenstern,
dahinter eine Kachel `+` für einen neuen Workspace und eine für das Scratchpad (grau umrandet).
Beim Öffnen zoomt die Übersicht aus dem gezeigten Workspace heraus, beim Schließen wieder hinein
(Dauer `animation_ms`, ohne Animation sofort). Tasten und Klicks wirken auf den Monitor unter dem
Mauszeiger; dort ist die gewählte Kachel weiß umrandet.

| Eingabe | Wirkung |
|---|---|
| Klick auf eine Kachel, Pfeiltasten + Enter | dorthin wechseln (`+`: neuer Workspace, Scratchpad: einblenden) |
| `1` … `9` | direkt zu diesem Workspace, egal auf welchem Monitor |
| Klick auf ein Fenster | Fenster zeigen und fokussieren |
| Fenster ziehen | auf einen anderen Workspace verschieben, auch auf einen anderen Monitor; auf `+` in einen neuen Workspace, auf das Scratchpad dorthin. Die Übersicht bleibt offen. |
| `q` oder Mittelklick auf ein Fenster | Fenster schließen |
| Esc, Klick neben die Kacheln | schließen |

Kachelrahmen: weiß die gewählte, rot eine mit einem Fenster, das Aufmerksamkeit will
(`urgent_border`), in der Akzentfarbe der gerade gezeigte Workspace. Die Tasten ändert man in
`[bindings]` (`overview`, `screenshot`, `screenshot_screen`, `screenshot_window`).

Standard-Tastenbelegungen rechnen mit einer 80-%-Tastatur (ohne Nummernblock und ohne
Druck-Taste); alles lässt sich in `[bindings]` ändern.
