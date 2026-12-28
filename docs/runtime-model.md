# Laufzeitmodell

## Klasseninitialisierung (Stand 0.14.0)

Die JavaFloyd-Referenz startet ein Spiel in `Game.start()` in dieser Reihenfolge:

1. globale Initialisierungsanweisungen,
2. `internalinit` für jedes konkrete Klassenobjekt; die Basisklasse wird vor der abgeleiteten Klasse initialisiert,
3. `init()`-Funktionen für jedes konkrete Klassenobjekt; wiederum Basis vor Ableitung,
4. Aufruf von `main()`.

`FClass.internalinit()` führt zunächst rekursiv die Basisklasse aus und danach die lokale `@init`-Funktion. `CodeGenerator` fügt Klassenfeldinitialisierungen in diese interne Initialisierung ein. `FClass.initfunc()` ruft zunächst die Basisklasse und danach die lokale `init()`-Methode auf. `Game.start()` führt beide Phasen getrennt für alle konkreten Klassenobjekte aus.

Floyd-Klassen sind benannte Weltobjekte. Sie sind keine Vorlagen, aus denen mit `new` beliebig viele Instanzen erzeugt werden. Abstrakte Klassen werden nicht als konkrete Weltobjekte in die Klassenliste aufgenommen, können aber als Basisklassen dienen.

## Implementierungsstand 0.14.0

Floyd Next bildet diese Semantik für skalare Felder, Methoden und Vererbung ab. Die räumliche Welt, Attribute, ShortNames, dynamische Objektoperationen und die Wiederherstellung serialisierter Spielstände sind noch nicht implementiert. Klassenrumpf-Anweisungen werden der Reihe nach ausgeführt; die vollständige Reihenfolge zwischen Feldinitialisierern und sonstigen Klassenrumpf-Anweisungen muss noch weiter gegen komplexe Originalspiele validiert werden.
