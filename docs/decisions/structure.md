# The crates, their borders, and code from other projects

Issue: [#1](https://github.com/stokaro/uturis/issues/1). Date: 2026-12-26.

The owner decided on this day: the code for viewing gets a repository of its own, it is public and under the MIT License, and it only shows files. Everything else on this page comes from a comparison of the code in [ArcForge](https://github.com/stokaro/arcforge) and [Depaper](https://github.com/stokaro/depaper). Another choice needs a changed record.

`uturis-base`, `uturis-picture` and `uturis-pdf` exist. The second one has the code of ArcForge and the kinds of TIFF of Depaper, and the third one the renderer of ArcForge. It also draws SVG files, with the feature `svg`. HEIC ([#5](https://github.com/stokaro/uturis/issues/5)) is planned for it. The other crates are planned.

## The crates

| Crate | What it does | Where the code comes from |
| --- | --- | --- |
| `uturis-base` | The small types that all others share: stop the work, a time limit, the limits of the caller, the kinds of errors, the pixels of a result and what they do not show | new, for both programs ([#15](https://github.com/stokaro/uturis/issues/15)) |
| `uturis-picture` | Reads a picture file and gives pixels: size, direction, frames, a smaller version, a list of what could not be read | ArcForge `crates/ui-egui/src/preview_image*.rs`; Depaper `crates/processing/src/job/picture_file.rs`, `tiff_file.rs`, `svg.rs` |
| `uturis-pdf` | Opens a PDF file and draws its pages as pixels, with an estimate of the work before it begins | ArcForge `crates/ui-egui/src/preview_pdf/` (hayro); Depaper `crates/processing/src/job/viewer.rs` (PDFium) |
| `uturis-text` | Shows files that are a text with a structure: HTML without scripts, Markdown, source code, tables, books and similar | ArcForge `crates/core/src/formatted*`, `crates/ui-egui/src/preview_syntax.rs` |
| `uturis-office` | Reads an office file or a mail, and gives its text, its properties, a PDF and a list of what is missing | Depaper `crates/office` with `odf-pages`, `odf-sheets`, `old-sheets`, `sheet-pdf`, `slide-pdf` and `last-font` |

The four large ones are enough for a viewer: each file becomes a picture, a PDF or a list of text blocks, and a PDF becomes pictures.

## The borders

- **Only viewing, no editing.** No crate changes or saves a file of a user. A PDF that `uturis-office` makes is a new file for showing, and never takes the place of the original. Turning pages, joining files and similar work stays in Depaper.
- No user interface, no server, no database, no file with settings. No public function has a type of `egui`.
- A crate gets bytes, a path, or something that can be read at any place (`Read + Seek`). It does not know archives.
- The caller gives the limits for pixels, memory and time, and can stop the work at any moment. The section [Limits](#limits) has the defaults.
- Nothing is left out silently. What could not be shown is a value of a type and not only a text, because each program has its own languages.
- No network. Only uturis-child may start a copy of the current application.
- `unsafe_code = "forbid"` in all crates of the workspace. The changed copies in `vendor/` keep the rules of their projects.

## How the crates work with the programs

**No circle between the repositories.** ArcForge uses these crates, so they cannot use ArcForge. `uturis-office` defines a small interface for packages such as `docx`, and the caller hands over the implementation: ArcForge its core, Depaper `arcforge-sdk`. Writing is needed only for a changed copy that a library reads, and never for the file of the user. See [#7](https://github.com/stokaro/uturis/issues/7).

**Changed copies of libraries.** `uturis-pdf` needs changed copies of `hayro-syntax` and `hayro-font`. They are under MIT or Apache-2.0 and keep their notices. The copies are in `vendor/` and have names of their own, such as `uturis-hayro-syntax`. `hayro` and `hayro-interpret` need them by name, so these two are there as well, with the source of upstream and another `Cargo.toml`. That is 460 KB more, and in return a program needs no `[patch.crates-io]` lines, and cannot lose the limits by accident. The first version of this record had chosen such lines ([#17](https://github.com/stokaro/uturis/issues/17)). [The renderer for PDF files](../pdf-renderer.md) has the changes and the way to update them. The replacements of Depaper for `krilla` and `gridcraft-pdf` follow the same rule, if [#8](https://github.com/stokaro/uturis/issues/8) finds no better way.

**The pages of PDF files begin with hayro.** It draws only the contents of a page: no notes, no form fields, and no text that a program could select. Depaper keeps PDFium until both are compared with the same files ([#9](https://github.com/stokaro/uturis/issues/9)).

**Stop.** The caller has a small value with a flag that threads share, and a time limit. Work on a PDF ends by unwinding, so a program with `panic = "abort"` cannot use `uturis-pdf`. The library for SVG cannot be stopped at all, so `uturis-picture` estimates its time and memory first and refuses a drawing that needs too much.

**SVG is drawn with resvg,** version 0.51.0. It is under MIT or Apache-2.0, needs no changes here, and no browser. It has no HTML, no scripts, no movement and no fonts inside of a file. The result says so where a file has them. Its option to read pictures from a path is replaced, so that a drawing opens no other file. Pictures inside of a drawing go through the decoders and the limits of this crate. The library never sees the file of a stranger: the crate writes a new, plain one with what it knows. [How an SVG is drawn](../svg.md) has the reasons and the limits.

**Before #10.** ArcForge runs this code in a thread, with the limits inside of it. Depaper has a child process of its own around it.

**What a crate does not know.** ArcForge has a check in its PDF preview for the edition that is built. This check stays there. The crate only says that a file needs a password, as a value.

**Systems.** ArcForge ships for Linux, macOS and Windows, each on x86-64 and ARM64. So all crates build and pass their tests on these six, with Rust 1.100.1 and edition 2024.

**Versions.** Each program names a commit of this repository. `arcforge-core` is on crates.io, and a published crate cannot depend on one that exists only in Git. So the parts that the interface of ArcForge uses come first. Its core can use HTML and Markdown from here only after these crates are on crates.io too, and that needs a yes of the owner.

## Limits

These numbers are constants in ArcForge today, and that of the pages is one in Depaper. They become values that the caller can set, with the same numbers as defaults:

| What | Default |
| --- | --- |
| A file that is read as a whole | 64 MiB |
| A picture that is decoded whole | 24 megapixels, and 96 MiB of memory for its pixels |
| The longest side of a result | 16,384 pixels |
| Frames or pages of a file | 10,000 |
| Opening a PDF file | 3 seconds |
| Drawing a page of a PDF file | 15 seconds |

The pixels and their bytes limit the picture in the file, and the longest side limits the result. A plan with 20,000 × 3,000 pixels can be too large to be decoded whole, and still be shown with 2,000 pixels.

Some limits inside of the changed `hayro-syntax` stay constants, because its parser reads them at many places deep inside.

## Still open

- Can a caller ask for sRGB later ([#3](https://github.com/stokaro/uturis/issues/3))? Today `uturis-picture` gives the colors as they are in the file and names their profile, and both programs work with that.

## Rules for code that moves

- **License.** Only code that is under the MIT License today can come here. ArcForge has some crates under PolyForm Strict, and they stay there.
- **Origins.** [ORIGINS.md](../../ORIGINS.md) lists all code from other projects with its commit. Code of third parties keeps its notice.
- **Independence.** Depaper must not be a derivative work of paperless-ngx, which is under the GPL-3.0. Code of Depaper comes here, and Depaper uses this repository. So nobody who has read the source of paperless-ngx writes code here, and nothing of it enters this repository in any form.
- **ArtCraft.** `uturis-office` will need the libraries for office files from ArtCraft. That project takes no changes from people who read GPL source, so nobody who does writes for these libraries. Our patches for them stay here until the owner decides.
- **Files for tests** are invented. No real document enters this repository.

## How a part moves

1. A part moves together with its tests, in one pull request here.
2. Then each program replaces its copy, in one pull request there, and all its tests must pass.
3. Until then the old copy stays. Nobody changes it without a comment in the issue here.

The order: the workspace ([#2](https://github.com/stokaro/uturis/issues/2)), `uturis-base` ([#15](https://github.com/stokaro/uturis/issues/15)), pictures, the pages of PDF files, formatted texts, office files. Office comes last, because open work in Depaper still changes this code: [#374](https://github.com/stokaro/depaper/issues/374), [#386](https://github.com/stokaro/depaper/issues/386) and [#404](https://github.com/stokaro/depaper/pull/404).

## Optional worker (#10), approved by the owner

A reader can check sizes and stop between calls. It cannot stop an allocation inside a codec.
An application that wants to contain such a failure can opt into uturis-child. The
exception to the process rule covers only a copy of the running executable, including its
rights check. The application must dispatch the worker before starting threads, choose its
task and limits, and handle a failed reply. No document supplies a command or arguments.

The parent sends length-prefixed bytes over pipes. One worker can answer several questions.
Use a fresh worker for each document so the next document cannot see earlier state. Drop it
when done. The parent ends the group after a timeout. Replies are limited to 128 MiB.
See crates/child/tests/exchange.rs. Applications define their own messages and must validate
the replies. The worker clears inherited variables and sets two fixed runtime variables.

Linux limits data memory, address space, CPU time and file size. Network and file restrictions
depend on seccomp and Landlock. Check rights_left before sending data if these are required.
The worker does not provide complete isolation. On macOS memory and access controls are
missing. Windows uses a job object to limit memory and end descendants. It uses the shorter of the CPU and wall budgets as a wall timeout. It has no file or network restrictions.

The cost is an extra process, copies of the input and result, and platform-specific code.
Alternatives are to keep the worker in Depaper, or share only the protocol and leave process
management to each application. Each application decides when to adopt it.
