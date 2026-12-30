# Credits and licensing

## floyd-next

`floyd-next` is an independent reimplementation of the Floyd text-adventure
interpreter in Rust. It is open source, intended for non-commercial use, and
licensed under the [MIT License](../LICENSE).

“Non-commercial” describes the current project purpose. The MIT License itself
is a permissive license and does not impose a non-commercial restriction.

The implementation is written independently and is not a copy of the
historical interpreter. The Floyd 3.2 handbook and other preserved technical
materials are used as language and compatibility references. The goal is to
run existing Floyd source files unchanged, while keeping the implementation
itself maintainable and portable.

## Floyd reference

The Floyd 3.2 handbook states:

> Floyd ist Open Source und darf für nicht-kommerzielle Zwecke ohne
> Einschränkungen weiterverbreitet werden. Mit Floyd geschriebene Programme
> gehören ihren Autoren. Für eventuell durch Floyd verursachte Schäden (z. B.
> Kopfschmerzen um 3:00 Uhr morgens vor dem Rechner ...)

This project records that statement as historical reference material. The
handbook remains the authoritative source for the wording and context of the
original Floyd distribution terms. A copy of the handbook is included in this
repository as [`floyd_dokumentation_v3.4.pdf`](floyd_dokumentation_v3.4.pdf).

## Acknowledgement

With thanks to **Oliver Berse** and **Raimund Seisenberger** for creating the
original Floyd system, its language, and its documentation. `floyd-next` is an
independent reimplementation intended to preserve and continue the usefulness
of that work.

## Individual games and source distribution

Individual Floyd games remain the work of their respective authors. The
`floyd-next` project does not require authors to publish the source code of
their games.

An author may distribute a game as a serialized `.floydc` file instead of source
code. This is especially appropriate for active mystery caches and other
adventures where publishing the source could reveal solutions, coordinates, or
other content that players are meant to discover by playing.

## Scope of these notes

These notes describe the project's intent and the provenance of its reference
material. They do not replace the MIT License, the original Floyd handbook, or
any rights notices that may accompany individual games or source files.
