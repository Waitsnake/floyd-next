# JavaFloyd-Dateiformat: bisher gesicherte Erkenntnisse

## Äußere Hülle

Die Nutzdaten von `.floydc` und `.floyds` sind UTF-8-Text, der byteweise mit dem
historischen JavaFloyd-Schlüssel verschleiert wird. Nach dem Entschlüsseln beginnt
die Datei mit fünf zeilenbasierten Feldern:

1. Formatkennung (derzeit beobachtet: `1`)
2. Serial-/Datumsfeld
3. Dateityp (`game` oder `save`)
4. Codezeilen-Zähler
5. Anzahl der Klassen-/Objektdefinitionen

Der Dateityp ist maßgeblich: JavaFloyds `Game.restore()` setzt den Save-Modus,
wenn das dritte Feld `save` lautet. Die Endungen `.floydc` und `.floyds` sind
übliche Dateibezeichnungen, ersetzen aber nicht die Prüfung dieses Feldes.

## Klassenverzeichnis

Jeder Eintrag hat die Form `name:basisklassen-index!A` oder
`name:basisklassen-index!N`:

- `-1` bedeutet keine Basisklasse.
- Ein nichtnegativer Wert ist der Index der Basisklasse im vollständigen
  Klassenverzeichnis.
- `!A` kennzeichnet eine abstrakte Klasse.
- `!N` kennzeichnet eine konkrete Klasse.

Die Reihenfolge ist wichtig: JavaFloyd legt zunächst Platzhalter für alle
Klassen an und löst anschließend die Basisreferenzen über diese Indizes auf.

## Wiederherstellungsreihenfolge in JavaFloyd

Die Bytecode-Analyse von `Game.restore(BufferedReader)` zeigt folgende grobe
Reihenfolge:

1. Formatkennung, Serial-Feld, Dateityp, Codezeilen und Klassenanzahl lesen.
2. Platzhalter für alle Klassen anlegen.
3. Globale Variablen und Verb-Liste wiederherstellen.
4. Klassendefinitionen (Name, Basis, abstrakt/konkret, lokale Variablen und
   Funktionsköpfe) einlesen.
5. Globale Funktionsköpfe einlesen.
6. Für jede Klasse Inhalte und lokale Funktionen wiederherstellen.
7. Globale Funktionskörper wiederherstellen und `main` bestimmen.
8. Bei `save` zusätzlich den gespeicherten Laufzeit-/Spielzustand laden.

Die Serialisierung enthält außerdem typisierte Codeelemente. JavaFloyd liest
jeweils ein Drei-Zeichen-Tag und löst dieses über eine interne Tag-/Klassen-Tabelle
auf; das konkrete Element stellt sich anschließend selbst wieder her. Die Rust-
Implementierung muss diese Tags und ihre Feldreihenfolge explizit nachbilden.

## Historische Implementierungsgrenze in Floyd Next 0.8.0

`serialized_format` validiert die fünf äußeren Felder und extrahiert das
Klassenverzeichnis einschließlich Vererbungsbeziehungen. Es interpretiert noch
keine Funktionskörper, Variablenwerte, Codeelemente oder Save-Zustände. Das ist
absichtlich ein klar abgegrenzter erster Schritt und noch kein ausführbarer
Adventure-Lader.


## Metadata reader (Floyd Next 0.9)

The reader now follows the ordering observed in the original `Game.restore()` implementation:

1. Five-line file header.
2. Global variable map: six variable categories and their names. For save files, the six corresponding runtime-value groups are consumed before the names.
3. Verb list: count followed by quote-terminated pattern, function ID, and flags.
4. For each class: class declaration, six variable-category counts/names (and runtime values for concrete classes in saves), then function headers.
5. Global function headers.
6. Serialized class/function bodies and, for save files, additional runtime state.

`floyd analyze` currently parses and reports sections 1–5. It intentionally does not decode or print serialized statement bodies. The start line of the still-opaque body section is reported, so the next implementation stage can focus on the tagged code-element stream without losing the verified metadata boundary.

## Codeelement-Register (Floyd Next 0.10)

The original `FloydData.CodeTag` table in the supplied JavaFloyd JAR contains
exactly 100 serialized tags. Floyd Next now carries this table as a checked-in
registry (`src/bytecode_tags.rs`), preserving the original three-character tag,
Java class name, and broad category (statement, control-flow, expression,
operator, or system-function). The `floyd tags` command lists the registry;
`floyd tags expression` and the other category names filter it.

This registry is a verified vocabulary, not yet a bytecode decoder. The
payload immediately following each tag is specific to that element's Java
`restore(BufferedReader)` method. In particular, adjacent elements are
serialized without a general delimiter, and quoted strings/numbers are
terminated by quote characters. Floyd Next therefore does not guess element
boundaries from uppercase character sequences. The next implementation stage
will port the restore layouts element by element, starting with common
expressions, assignments, calls, and control-flow nodes.

## Bundled standard library (Floyd Next 0.10)

The eight current standard-library files supplied alongside the Zwenkauer Forst
source are stored under `stdlib/current/`. Four `.old` variants are retained
under `stdlib/history/` as historical snapshots. The command-line preprocessor
searches the adventure's own directory first and then the bundled current
library, so existing local overrides continue to take precedence.

The exact Zwenkauer Forst source is included as
`examples/zwenkauer_forst.floyd` and is used by an integration test that checks
all eight includes, lexing, and parsing. The `.old` suffix is treated only as a
historical filename; its original authoring purpose cannot be proven from the
file contents alone.

## Historische Grafikdateien von JavaFloyd

Die JavaFloyd-Dokumentation 3.4 beschreibt `showImage(int)` als echtes
Runtime-Feature. Die Bilder waren jedoch **nicht Bestandteil von `.floydc`**.
Sie lagen in einer separaten Datei neben dem Spiel:

```text
spiel.floydc
spiel.images
```

Der in `extra_docu/deserialized_javafloyd` erhaltene Code bestätigt diesen
Mechanismus:

- `FloydUI.openFloydFile()` erzeugt `new ImageFile(gamefilename)`.
- `ImageFile(String)` entfernt die letzte Dateiendung und lädt
  `<basename>.images`.
- Die Datei enthält eine serialisierte Java-`Vector<ImageIcon>`.
- `ShowImage.eval()` wertet die Ganzzahl aus und ruft
  `IFloydUI.addImage(imageNo)` auf.
- `FloydUI.addImage()` fügt das Bild an der aktuellen Text-Cursorposition in
  das Swing-Textfeld ein.

Das Manual 3.4 beschreibt den Autorenworkflow:

1. Über **Optionen → Grafik kopieren** mehrere PNG-Dateien auswählen.
2. JavaFloyd erzeugt `neu.images`.
3. Die Datei in den Namen des Spiels umbenennen, beispielsweise
   `nebelmond.images`, und neben die Spieldatei legen.
4. JavaFloyd gibt für die Auswahl Konstanten aus, etwa:

   ```floyd
   #define AGENT 0
   #define BABELFISH 1
   ```

5. Das Spiel verwendet anschließend `showImage(AGENT)`.

Die Bildnummern sind dabei die nullbasierten Positionen der ausgewählten PNGs.
Eine fehlende oder nicht lesbare `.images`-Datei führt im dekompilierten
JavaFloyd beim Anzeigen praktisch zu keiner Ausgabe.

Die gefundene `extra_docu/jashpur.floydc` enthält keine Bilddaten und keinen
`showImage`-Aufruf. Eine optionale `jashpur.images`-Datei wäre davon unabhängig.
Floyd Next lädt das historische Format inzwischen für numerische Aufrufe wie
`showImage(0)` und rendert die enthaltenen Pixel über die konfigurierten
Terminalprotokolle. Zusätzlich bleibt der portable Pfadaufruf
`showImage("assets/bild.png")` verfügbar.
