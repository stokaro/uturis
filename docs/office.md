# Office and mail

Use `Input::new` to borrow a slice or `Input::from_vec` to give the converter
a buffer, for example the result of `read_file`. Both check the input size.
For Office Open XML and OpenDocument, attach the directory of the same
document with `with_parts`. The application supplies the package engine and
enforces the budget while decompressing each part.

| Kind | What to give the converter |
| --- | --- |
| DOCX, XLSX, PPTX (including PPSX), ODT | All bytes and the directory |
| ODS, ODP, ODG | The directory alone. An empty slice works for conversion. Keep the first eight bytes for recognition. |
| DOC, XLS, PPT, RTF, mail | All bytes |

Use `as_borrowed` for an inspection such as recognition before passing the
owned input to `convert_owned`. For XLS, XLSX, PPT and PPTX, conversion releases
the owned buffer after import, before drawing. The comparison for binary
PowerPoint reads the words first. For large files, let the directory read
parts from disk so it does not keep another copy in memory.

Call `recognize` and `properties` for the type and the properties, including
dates. Use `convert` for the PDF files, text and typed losses. Use `convert_mail`
with a time zone for mail. A mail has its own date. No file is written.

Use `first_pages` for a preview. The engines still parse and lay out the document.
The limit applies before drawing. The text may include later pages. Check
`Missing::LastPagesOnlyInText`. The caller must enforce hard memory and time
limits in its worker. A stop is checked between library calls. An individual
layout or export cannot be interrupted.

## Damaged parts and resource limits

If the converter can still produce pages, a damaged part needed to compare
words sets `Missing::NotCompared`. Damage to an unrelated image does not
prevent the comparison. Other parts can still be read. A password,
cancellation, timeout or exceeded budget stops conversion. An unreadable
required part can leave the converter without a document.

The comparison recognizes text parts by name regardless of ASCII case. It
reads a part by its exact name. Two spellings of the same text part, a
rejected name such as `/word/document.xml` or an uncertain encoding can
leave the comparison incomplete. Check `Missing::NotCompared`. The reader
accepts UTF-8 and UTF-16 in either byte order. For UTF-16 it needs a byte
order mark or an explicit UTF-16LE or UTF-16BE declaration.

For Word files, `Missing::DamagedParts` includes missing headers and
footers referenced by the main document. Unused relationships do not
count. The comparison never fetches a relationship target. An external
target or an ambiguous relationship leaves the comparison incomplete.
The converter checks the root, element boundaries and attributes of the
usual headers, footers and `word/styles.xml`. It does not interpret
individual styles or count style names as document words. If a package
reader cannot supply one of these parts, the report includes both the
damage count and `Missing::NotCompared`.

In the main Word document and on PowerPoint slides, `Missing::Objects`
counts embedded documents and SmartArt diagrams without a preview.
The check looks for an image in the object or its fallback. A picture
elsewhere on the page does not count. The image relationship must name
an entry in the package. This checks for a stored picture. It cannot say
whether the picture is intact or how the converter drew it. The comparison
stops checking previews for the part and reports `Missing::NotCompared`
if it needs more than 64 nested object and alternate content frames or
more than 4,096 relationships or tracked references in the part.
A diagram outside an object or alternate content block adds directly
to the count and does not need a slot in the reference table.

For a presentation, `Missing::Pictures` counts the placeholders the
renderer draws for unreadable pictures on the exported pages. This also
covers a linked picture without a usable local copy. The count is per
drawing. A shadow or reflection adds no extra count. The same picture
on two pages can count twice. The renderer
does not fetch linked images or decode a photo again to check it.

In an OpenDocument letter the comparison also counts frames with an outside
picture link and no local alternative. It keeps no address. A frame can
have an inline image, an embedded object or a local picture instead. This
check inspects the references in content.xml. It cannot verify the pixels.
If the scan exceeds 256 levels of elements, 1,024 attributes per image or
4,096 bytes in an address, the report marks the comparison incomplete.

Only `Limits::input_bytes` bounds this input. The package budget applies to
the adapter. ArtCraft also parses the original bytes itself. With a package, conversion checks declared XML and relationship sizes
before layout. The adapter must enforce real sizes while reading. A small input can require much more memory during layout. Use a
separate worker with a generous stack. A 2 MiB thread stack may be insufficient.
`uturis-child` does not enforce a memory limit on macOS. An allocation
failure can end the process. Use a parent deadline to stop a library call
that cannot check for cancellation.

## Updating the copies

See [ORIGINS.md](../ORIGINS.md) for all revisions. Use the same revisions
as the Depaper comparison build. For each changed upstream package, copy
its src, license files, notices and any build script from the listed directory.
Resolve workspace fields, pin sibling dependencies to their Git revision,
remove example and development targets, prefix the package with uturis-
and set publish to false. Keep the original crate names as dependency aliases.

* GridCraft engine uses our sheet-pdf so the caller need not patch gridcraft-pdf.
  Copy the runtime modules. Leave the separate upstream test modules
  (`tests.rs` and `tests/`) with their fixtures and development dependencies
  in GridCraft. Run those in its own workspace at the pinned revision.
  Inline stash tests assert that warnings are empty without printing them.
* DeckCraft fonts takes the font from last-font. Its text and render crates
  must share that database type. Use craft-font-catalog and craft-text directly to avoid bringing in the application behavior and UI macros. Keep the font build script.
  In the render crate keep the counter in `paint::missing` and the export
  of `count_missing_pictures`. The slide writer measures placeholders on
  the thread that paints the pages. A process-wide counter would mix
  unrelated exports. Keep the `draw_effect` call around shadows and
  reflections in `renderer.rs` to avoid counting the same picture again.
* For Craft PDF, keep only the writer (`src/write.rs` and `src/write/print.rs`),
  link checks (`src/link.rs`), their module declarations, the two writer
  dependencies and the notices. Omit the optional SVG writer. The office
  converter never reads or decrypts a PDF with this crate.
* WordCraft PDF uses the local Craft PDF. Both must use the same Krilla fork.
  Copy its ICC profiles, SOURCE.json and README.craft.md from craft-libs and
  the license files from licenses/pdf-writer. Use the pdf-writer revision in
  the manifest. The patch ledger describes the upstream fork before renaming.

Compare the generated files with Depaper using the same installed fonts.
Run the upstream tests, cargo xtask copies and cargo xtask check. Update
ORIGINS.md and any changed instructions here. Some Git packages have
no registry release and must be checked against the application pins.

For jpeg-encoder, this software is based in part on the work of the Independent JPEG Group.
See the [license](../crates/office/LICENSE-IJG).
