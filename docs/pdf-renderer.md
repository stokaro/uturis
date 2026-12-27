# The renderer for PDF files

`uturis-pdf` draws pages with [hayro](https://github.com/LaurenzV/hayro) 0.10.0, a renderer in Rust that needs no graphics card. This page says which copies of it are here and why, how to update them, and which rules the crate has for large scans and for missing fonts. The [documentation of the crate](../crates/pdf/src/lib.rs) has its interface and its limits.

The code and most of this text come from [ArcForge](https://github.com/stokaro/arcforge/blob/43ed0b4dd10d8b6480a2602aa1f189d3625e8f05/docs/reference/pdf-renderer.md), which has used it for its preview.

## The crates

| Crate | Version | Here | Changes |
| --- | --- | --- | --- |
| hayro-syntax | 0.10.0 | [`vendor/hayro-syntax`](../vendor/hayro-syntax), as `uturis-hayro-syntax` | [limits and a way to stop](#changes-in-hayro-syntax) |
| hayro-font | 0.6.0 | [`vendor/hayro-font`](../vendor/hayro-font), as `uturis-hayro-font` | [fonts that are not in the file](#changes-in-hayro-font) |
| hayro-interpret | 0.10.0 | [`vendor/hayro-interpret`](../vendor/hayro-interpret), as `uturis-hayro-interpret` | only `Cargo.toml` |
| hayro | 0.10.0 | [`vendor/hayro`](../vendor/hayro), as `uturis-hayro` | only `Cargo.toml` |
| hayro-cmap, hayro-postscript, hayro-ccitt, hayro-jbig2, hayro-jpeg2000 | see `Cargo.lock` | from crates.io | none |

All four copies come from the published crates, which upstream made from its commit `3edadef18b22fa36c9e836306beac99282fa1ff7`. Their examples are left out. They are under MIT or Apache-2.0, and each folder has both texts. hayro-font has the Foxit fonts with their own license in `assets/LICENSE_FOXIT`, and hayro-interpret a color profile with its license in `assets/CGATS_LICENSE.txt`. A comment that begins with `Uturis:` marks most of the changes.

### Why they have other names

hayro-interpret and hayro name hayro-syntax and hayro-font as dependencies. ArcForge replaced both with `[patch.crates-io]`. Such lines work only in the workspace of the program, so each program would need them too. Without them it would get the crates of upstream, which have no limits.

A copy with a name of its own needs no such lines. The price is that hayro-interpret and hayro have to be here too, with their 360 and 100 KB, so that they can name the changed copies. Their source is the one of upstream, byte for byte. hayro asks for kurbo 0.13.2 at least, because 0.13.1 never ends with a dash of negative length. A program that has the older version in its `Cargo.lock` gets the new one with it. The libraries keep the names of upstream (`hayro_syntax` and so on), so nothing else has to change. CI builds a small program outside of this repository that names only `uturis-base`, `uturis-picture` and `uturis-pdf`.

The copies are not members of the workspace. They keep their own lints, and Clippy does not look at them. hayro-syntax has one `unsafe` line, which is upstream's. The other three forbid it.

## Changes in hayro-syntax

hayro has no limits for a whole document, and no way to stop. Streams are unpacked inside of the parser, so nothing outside of it can prevent that.

- `src/limits.rs` is new. `watch` runs work and ends it when a flag is set or a limit is passed. It unwinds the stack with a value of its own, which does not call the panic hook. A panic in the renderer ends in the same place. The caller learns which limit was passed.
- `src/filter/`: the decoders for Flate, LZW, run lengths and ASCII 85 stop at the limit. The decoders for pictures check the size and look at the flag, and JBIG2 has a limit for its memory. JPEG 2000 may not ask for too many tiles or code blocks.
- `src/filter/dct.rs`: a JPEG is decoded in a smaller size when the page shows it small. This is upstream's [#2047](https://github.com/LaurenzV/hayro/pull/2047) from after 0.10.0. A picture over the limit has [rules of its own](#large-scans).
- `src/filter/scan.rs` is new. It makes scans with one bit for each pixel smaller. `src/filter/ccitt.rs` and `src/filter/jbig2.rs` give it their rows, and `src/object/stream.rs` the data of all other filters.
- `src/object/stream.rs`, `src/data.rs`, `src/xref.rs`, `src/page.rs` and `src/content/mod.rs` apply the limits and look at the flag.
- `src/sync.rs`: a lock can still be used after `watch` has ended work that held it.
- `src/crypto/mod.rs`: a file that encrypts only its attachments opens without the password. Its attachments cannot be read then.
- `src/crypto/absent.rs` is new. Without the feature `encryption`, it takes the place of `src/crypto/mod.rs`. It has the same types and no ciphers, and refuses every encrypted file. In ArcForge this was a `cfg` of the compiler.

These changes are new here, and not in ArcForge:

- `src/page.rs`: a page that cannot be read keeps its place, as `Page::is_broken` says. Before, it disappeared, and the pages behind it got its number. Each node of the page tree says how many pages it has. If fewer are found and one kid of the node cannot be read, the missing ones are there. `Pages::is_count_known` is false if the numbers do not fit or there is no list of pages. A page that is in the list twice is there twice.
- `src/page.rs`: a box without an area does not count. Nothing of such a page was seen. The media box takes the place of a crop box, and A4 that of a media box.
- `src/object/array.rs`: `ArrayIter::is_cut` says whether an array has more items than could be read.
- `src/pdf.rs`: `Pdf::is_repaired` says whether the list of objects or that of the pages could not be read.

## Changes in hayro-font

hayro has a callback that finds fonts which a PDF does not contain. It calls it without the name of the font in most cases, and takes the numbers of the glyphs in the missing font for those in the font that it gets.

- `src/lib.rs`: a query always has the name in the PDF, the standard font that hayro would take, and the widths of the glyphs. The answer says what is known about the numbers. A font without a soft hyphen or a no-break space shows its hyphen or space for them.
- `src/cid.rs`: other numbers are not drawn. If a `ToUnicode` map names a character that the font does not have, its number is not tried. The character U+FFFD, control characters and those for private use count as unknown. The characters `·` and `˜` are found in the Foxit fonts, which have other names for them than hayro expects. The name in the query is that of the descendant font, because the name of a Type 0 font can end with that of its CMap.
- `src/standard_font.rs`: an OpenType font that stands in is asked for characters and not for names of glyphs, and a symbol font for codes. If the PDF has no widths, those of the font are used. The glyphs of a font such as Helvetica Neue are not stretched to the widths of Helvetica. `SymbolMT` and the styles of Symbol are the standard font Symbol. `character_width` gives the widths of the standard fonts.
- `src/outline.rs`: the box that a font has for missing characters is not drawn.
- `src/program/mod.rs` keeps the answer with the font.
- `src/program/substitutions.rs` is new here, and not in ArcForge. The auto-hinter of skrifa fits the edges of letters to the pixels. It reads the table of substitutions in a font, and nothing can stop it. A PDF of 90 KB with a few changed bytes kept it busy for 210 seconds. The new code counts the steps first. A font that needs more than 2²⁰ is drawn without the hinter. Of 1,936 fonts from Debian, the highest needs 50,231.

## Update the copies

`cargo xtask copies` says whether crates.io has a newer release. CI runs it once a week, and [AGENTS.md](../AGENTS.md#changed-copies-of-other-crates) has the rules for all copies. Take a new release of all four together, because each one names the others.

1. Get the old and the new release as they are published:

   ```sh
   curl -L https://static.crates.io/crates/hayro-syntax/hayro-syntax-0.10.0.crate | tar -xz
   ```

2. hayro and hayro-interpret: take the new files, and make the same changes in `Cargo.toml` as before. They are the name, the names of the copies among the dependencies, no examples, and in hayro the lowest version of kurbo. Then `diff -r` of `src` against the release has to be empty.
3. hayro-syntax and hayro-font: put the changes on top of the new release. `git merge-file` with the old release as the base does this file by file. Drop a change that upstream now has.
4. Run upstream's own tests. Some need files that are not in the published crates. So put the copy into a clone of upstream at the same commit, in place of its folder, and run `cargo test` there: for hayro-syntax with and without `--features unsafe`.
5. Run `cargo xtask check`, and draw a large number of files before and after. The test files of [hayro](https://github.com/LaurenzV/hayro/tree/main/tests) and [pdf.js](https://github.com/mozilla/pdf.js/tree/master/test/pdfs) are public. Look at each page that changes.
6. Change the versions and the commit on this page and in [ORIGINS.md](../ORIGINS.md).

## Large scans

hayro uses one byte for each pixel of a decoded picture, and a picture may have 2²⁴ pixels. A page with 600 dots per inch has 35 million pixels as A4 (4960 × 7016), 34 million as Letter (5100 × 6600) and 70 million as A3 (7016 × 9921).

**One bit for each pixel.** Such a scan becomes smaller while it still has one bit for each pixel. Squares of 2 × 2 or 3 × 3 pixels become one gray pixel, whichever is the smallest that stays within 2²⁴ pixels. A4 and Letter keep 300 dots per inch, and A3 keeps 200. A page that is drawn with more pixels than that shows no more details.

This works for pictures with one component and one bit, for stencils and soft masks, with each compression that PDF has for them: CCITT, JBIG2, Flate and LZW with or without a predictor, run lengths, and none. The limit is 2²⁷ pixels, about twice an A3 page with 600 dots per inch. The bits need at most 16 MiB, and so do the gray pixels. CCITT needs only the current row. A JBIG2 page is kept as bits until it is complete, and stays with its symbols within 128 MiB. The data of the other filters is unpacked first, and may have 64 MiB.

A picture with an indexed color space has numbers of colors, and there is no number for a color between two others. Its squares become one of the two colors. What a square has too much or too little goes to the next one, so that patterns of dots keep their mean color. The same is true for pictures with a color key.

**JPEG.** A file over 2²⁴ pixels is decoded in a half, a quarter or an eighth of its size. This works for a sequential JPEG in gray or with three components and one scan, with at most 2²⁶ pixels, 16 MiB of data and 16,384 pixels on a side. The result has at most 4 × 2²⁰ pixels.

A picture that is over these limits is left out, and so is each JPEG 2000 picture over 2²⁴ pixels. hayro also leaves out each picture without a width or a height in its dictionary, which PDF requires. The result says nothing about these last ones.

CCITT, JBIG2, JPEG and JPEG 2000 have a size in their own data. It may be larger than the one in the document by an eighth and 16 pixels on each side. The estimate counts this larger size, because it does not decode the picture. Data that is larger still is refused.

## Fonts that are not in the file

A PDF can name a font without containing it. [`fonts.rs`](../crates/pdf/src/fonts.rs) then looks for a font with that name in the places that the caller chose. If there is none, it takes one of the Foxit fonts in hayro, as it does for the 14 standard fonts of PDF. They have about 230 Latin characters, and no Greek or Cyrillic.

### Which font is used

[fontique](https://crates.io/crates/fontique) gets the list of the computer's fonts from Core Text, DirectWrite or fontconfig. It is made when the first file needs it, and kept until the program ends. On Linux, fontconfig is loaded when the program runs. A computer without it has no fonts to offer.

A font is used if its PostScript name or its full name is the name in the PDF. Spaces, hyphens and commas do not count, so `Calibri,Bold` is Calibri Bold. The name of a family alone, or with the words for bold and italic, means that style of the family. No other font takes its place: for `OpenSans-Bold` the regular Open Sans is not used. These are not used either:

- Variable fonts in another style than their default one.
- Fonts without outlines, and files over 64 MiB.

The families whose names start the name in the PDF are searched first. The PostScript name of a font can have nothing of its family: `HiraKakuProN-W3` is in Hiragino Kaku Gothic ProN. So if this finds nothing, the PostScript names of all fonts are searched. This reads a part of each font file once. It took 0.02 seconds for 291 files on Linux, and 1.2 seconds for all fonts of macOS in a shared folder. A stop ends it.

A document maps each font file into memory only once, however many names it has for it.

### Symbol fonts

The text of Wingdings, Webdings and similar fonts has codes that mean letters in every other font, and PDFs often give them the encoding of letters. If such a font is there, its glyphs are found by the codes. If not, the text is left out. The Foxit font for Symbol is used for `SymbolMT` too, and the one for Zapf Dingbats for all fonts with `Dingbats` in their names, also where such a font is installed.

### Characters and numbers of glyphs

If the PDF says which characters its text has, by names, an encoding or a `ToUnicode` map, the glyphs of these characters are used. A character that the font does not have is left out.

Some PDFs give only the numbers of the glyphs in the missing font. The same number can be another glyph in another version of that font. Noto Sans 2.007 and 2.015 have the same character at 419 of 2,840 numbers. A number is therefore shown in two cases only:

- Its character is known. Arial, Times New Roman, Courier New, Verdana, Georgia and Tahoma have the same characters from glyph 3 to 257. Arial Black, Arial Narrow, Comic Sans, Impact and Trebuchet have them up to 171. The table comes from the character maps in the fonts themselves, as macOS has them. It works with the Foxit fonts as well. Some programs give new numbers to the glyphs of a subset. So the table is not used if more than one in five ASCII characters have another width in the PDF than in the font. Fewer can differ in a right PDF, because some programs write the widths after kerning. Where Arial, Times New Roman or Courier New is not there, the widths of the standard fonts are compared, which are the same. The other eight fonts cannot be checked if they are not there.
- The widths in the PDF show that the font has the same glyph there. All widths that the PDF gives for the font have to be those of the font, and two conditions have to be met. The widths of a number and of its neighbors, up to 32 numbers away, must fit no other place in the font. Otherwise `124` could be `235`, because all digits have the same width. And no other glyph with the width of this one may lie between it and the next numbers in the PDF that have another width or are an ASCII letter or digit. Otherwise `ü` could be `û`. For an ASCII character only other ASCII characters count here. So `u` is shown with `ú` beside it, but `<` is not shown with `>` beside it.

All other numbers are left out, and their space stays empty. The result has their count as `NotShown::Characters`. So text with only a few different digits stays empty, and so does text in a font with one width for all characters.

ArcForge has tested this rule with versions of 50 font families, with [`glyph_numbers.py`](https://github.com/stokaro/arcforge/blob/43ed0b4dd10d8b6480a2602aa1f189d3625e8f05/research/pdf-fonts/glyph_numbers.py). Two of 93,906 texts had a wrong character, and 35 of 2.3 million in larger runs. Each time it was `u` for `ú`, so a letter without its accent. On a page of English, 89 % of the characters were shown on average, and with Fira Sans only 18 %. None of this concerns files that say which characters their text has.

## Differences to other programs

- Annotations and form fields are not drawn. The result counts those that a person would see in another program: all that have a picture with something in it, the kinds that other programs draw by themselves (such as highlights, free texts and notes), fields with a value or a frame, and links with a frame. The window of a note, hidden ones and those for paper only do not count.
- An inline picture whose end is followed by a comment can be lost without a note. hayro has repaired this [after 0.10.0](https://github.com/LaurenzV/hayro/pull/1979).
- Knockout groups are drawn as ordinary groups, as macOS does.
