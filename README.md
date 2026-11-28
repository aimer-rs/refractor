# Refractor

A code editor built with the  [Aimer](https://github.com/aimer-rs/aimer) framework. It's only contains the editor essential for Aimer's developers daily use. 

## Features

- Editor essential like editor, syntax highlight, lsp, navigation....
- Slim no any bloated feature
- Some shortcuts that enough for daily using
- Search everywhere
- Markdown viewer and document command rendering
- No Extensions plugin....
- No any builtin AI 
- Just a pure editor

## Who need it ?

- A developer who want a editor with minimal design
- Polished and optimize for human coding
- Need an editor that no any builtin AI tool
- Smooth coding experience with low latency
- Someone need the light and fancy code editor

## Who is using right now ?

[Aimer](https://github.com/aimer-rs/aimer) developer teams is using it for build the Aimer UI framework.


## Open it from the terminal

```sh
scripts/install-cli.sh              # installs `refractor` and `refrac` into ~/.local/bin
refractor .                         # the current folder
refrac /path/to/project             # another folder (or a file)
```

Use `--bin-dir /usr/local/bin` to install somewhere else and `--uninstall` to remove it. It needs `Refractor.app` where
macOS can find it (`/Applications`); set `REFRACTOR_APP=/path/to/Refractor.app` for any other build. macOS only for now.

## Screenshots

![Rust Codes](assets/rust_code_screeenshot.png)

