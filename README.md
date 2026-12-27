# Uturis

Uturis is a Rust library that opens pictures, documents and formatted texts and draws them, so that a program can show them. It only shows files. It never changes one.

The main readers share a set of small types.

- `uturis-base` has the small types that all crates share: how to stop the work, the limits, and the kinds of errors.
- `uturis-picture` reads picture files (JPEG, PNG, TIFF, GIF, WebP, BMP and others) and gives their pixels, in full size or smaller. With the feature `svg`, it also draws SVG files.
- `uturis-pdf` draws the pages of PDF files in any size.
- [`uturis-office`](docs/office.md) converts office documents and mail to PDF and text. The application supplies package access.

A program names them with a commit, and needs nothing else. There are no `[patch]` lines:

```toml
[dependencies]
uturis-base = { git = "https://github.com/stokaro/uturis", rev = "<commit>" }
uturis-pdf = { git = "https://github.com/stokaro/uturis", rev = "<commit>" }
```

The code comes from two projects that show files today, each in its own way:

- [ArcForge](https://github.com/stokaro/arcforge), an archive manager. It previews pictures and PDF files out of archives.
- [Depaper](https://github.com/stokaro/depaper), a document archive. It turns office files, mails and pictures into PDF files, and makes page pictures and thumbnails.

Both will use the crates of this repository in place of their own copies. Other projects can follow.

## Goal

- One place for the reading and drawing of pictures, PDF files, office files, HTML without scripts, Markdown and similar formats.
- Viewing only. There is no editing.
- Safe with files from strangers: limits for time, memory and size, and no access to the network.
- A caller hears what could not be shown. Nothing is left out silently.
- Linux, macOS and Windows.

A viewer application is planned for later. It is not a part of the present work, and nothing here depends on a user interface.

## Work on it

- [docs/decisions/structure.md](docs/decisions/structure.md) says which crates are planned, what they do and what they do not do.
- [AGENTS.md](AGENTS.md) has the rules for people and coding agents. `cargo xtask check` runs all checks.
- [docs/pdf-renderer.md](docs/pdf-renderer.md) has the changed copies of other libraries that draw PDF files.
- [ORIGINS.md](ORIGINS.md) lists the code that comes from other projects.

## License

[MIT](LICENSE)

### HTML and Markdown

The `formatted` feature of `uturis-text` reads UTF-8 from a reader with
`formatted::read`. The caller can lower the limits of 4 MiB of input, 2 MiB of
text and addresses, and 20,000 blocks. Check `stopped` before using the prefix.
Links and pictures are inert. `Run::embedded_image` accepts inline raster data
up to a separate byte limit. The caller chooses how to decode and draw it.
`FormattedDocument::pages` prints the plain text in Courier with a page cap.
It reports substitutions for characters outside printable ASCII and uses
alternative text for pictures. Use the blocks for a styled, multilingual view.

### HEIC pictures

Enable `uturis-picture/heic` to read HEIC still pictures. Otherwise the reader
recognizes them and returns `NotSupported`. HEVC patents may apply. The licenses
do not settle patent rights. Each distributor must decide whether to enable it.
Keep [the decoder notice](crates/picture/HEIC-NOTICE). Some camera files with
4:2:2 or 4:4:4 colors are unsupported. Small requests try the embedded thumbnail.
The decoder takes a whole input and checks for cancellation between calls.
