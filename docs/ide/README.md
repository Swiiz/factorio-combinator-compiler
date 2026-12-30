# Online IDE content

All text in the online IDE lives here. `python build.py content` rebuilds it, without recompiling Rust.

| To add | Do this |
| --- | --- |
| An example | Put a `.c`, `.asm` or `.h` file in `examples/`. Optionally describe it in `examples.md`. |
| A lesson | Add `lessons/NN-name.md`: `# title`, one summary line, one ```c block, optional notes. |
| A help page | Add `pages/NN-name.md`: `# title`, one summary line, then Markdown. |
| An error hint | Add a `## regular expression` section to `hints.md`. |
| A setting | Add `settings/NN-id.md`. Compiler settings also need the field in `fcc-wasm/src/lib.rs`. |
| A piece of text | Add a `## key` to a file in `strings/`, then use `{{key}}` in `index.html` or `t('key')` in scripts. |

File names are read in alphabetical order. The build stops with a message if a file is malformed or a text key is missing.

Supported Markdown: headings, paragraphs, bullet and numbered lists, tables, fenced code, `code`, **bold** and [links](https://factorio.com).
