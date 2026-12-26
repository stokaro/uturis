# Uturis

Uturis is a Rust library that opens pictures, documents and formatted texts and draws them, so that a program can show them. It only shows files. It never changes one.

It is at its start: there is no code yet. The code comes from two projects that show files today, each in its own way:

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

## License

[MIT](LICENSE)
