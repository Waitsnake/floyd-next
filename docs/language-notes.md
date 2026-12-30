# Floyd language notes (working document)

These notes are grounded in the `.floyd` sources bundled from the serialized JavaFloyd archive. They are observations, not a claim that the complete grammar or runtime semantics have been recovered.

## Observed source constructs

- Types and declarations: `int`, `string`, `void`, plus source-level uses of `object`.
- Functions with typed parameters and return statements.
- `if` / `else`, loops, `switch`-related syntax in the token inventory, and `return`.
- Classes with methods and setup calls such as `setShort`, `with`, and `moveto`.
- Adventure setup calls such as `verb(...)` and `setPlayer(...)`.
- `write(...)` for output.
- Preprocessor directives: `#include <...>`, `#define`, `#ifdef`, `#ifndef`, and `#endif` occur in the archive. `#else` is supported by the Rust preprocessor for conventional conditional branches.

## Preprocessor implementation

The Rust implementation currently handles object-like macro definitions, nested conditional blocks, relative includes, include directories, and include-cycle detection. It does not yet implement function-like macros or preserve a full source map through included files.

## Known syntax requiring further investigation

The source archive contains constructs beyond the current lexer/parser milestone, including `fetch`, `object`, and numerous adventure-library calls. Their exact grammar and runtime behavior must be recovered from the original implementation and examples before execution support is claimed.

## Parser-Erweiterungen in 0.4.0

Aus den Originaldateien belegte Konstrukte, die der inkrementelle Parser nun kennt:

- `verb("...", AKTION, flags);` als regulärer Aufruf einer Floyd-Verbdefinition.
- `write(...)` als aufrufbare Ausgabeanweisung.
- Klassenvererbung in der Form `class spieler:stdcreature { ... }`.
- Benutzerdefinierte Typnamen, insbesondere Deklarationen wie `object ziel;`.
- Mehrere Variablen in einer Deklaration (`int k,a;`) und Arraydeklarationen mit geklammerten Initialisierungslisten (`int werte[3]=(1,2,3);`).

Diese Syntaxunterstützung erzeugt derzeit nur AST-Knoten. Sie führt die Ausdrücke oder Adventure-Aktionen noch nicht aus.
