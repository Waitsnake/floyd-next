# floyd-next
Reimplementation in rust of floyd interpreter for text adventures

## Terminal images

Games can request a local image with `showImage("assets/ganesh.png")`.
The command-line runner keeps the normal text-only fallback by default and
supports these modes:

```text
floyd run game.floyd --images=auto
floyd run game.floyd --images=iterm
floyd run game.floyd --images=sixel
floyd run game.floyd --images=never
```

`auto` detects iTerm2 through `TERM_PROGRAM=iTerm.app`. Sixel output currently
uses the `img2sixel` executable, so it must be installed when `--images=sixel`
is selected. Serialized numeric calls such as `showImage(1)` load the matching
`<game>.images` sidecar when present. The historical format and its limitations
are documented in [`docs/serialized-format.md`](docs/serialized-format.md).

## Credits and licensing

`floyd-next` is an independent, open-source Rust reimplementation of the
Floyd text-adventure language. It is developed as a non-commercial project and
is released under the MIT License. See
[`docs/credits-and-licensing.md`](docs/credits-and-licensing.md) for the
project's background, credits, and notes about the original Floyd
documentation.

