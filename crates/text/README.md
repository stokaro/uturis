# uturis-text

Call preview with a reader, a lowercase suffix, limits and a stop. Display text as
inert text. Spans give byte ranges and scope names for the caller's palette.
Blocks are an alternative view. A node's children follow it until the depth
returns to its own level. Always display notices. No code, markup, URI or control
string is an instruction to the application. Send embedded images to a bounded
picture reader.

The Cargo features select source, tables, data, books, notebooks, markup, manual,
diff, terminal and cards separately. When shipping source highlighting, include
the output of grammar_licenses() with your notices. It comes from the embedded
two-face acknowledgements. Source highlighting stops at 64 KiB, 1024 lines or
a line over 2048 bytes. Data trees cover JSON, JSONL, YAML, TOML, XML and XML
property lists. Notebook output uses saved text, PNG and JPEG. Other output is reported.
Other markup and manual pages recognize common headings and keep unfamiliar
lines. Terminal colors cover the 16 foreground colors.

The input budget is the least of input_bytes, 1 MiB and decoder_bytes / 64.
Tables stop at 64 KiB and omit the last possibly incomplete record at the cap.
Reaching a cap always gives a prefix notice, even at exact EOF. The decoder
recognizes BOMs, UTF-8 and a Windows-1252 fallback. This cannot identify all
legacy charsets. A library call can run until its return between stop checks.
The budget bounds input, not total process memory or the shared grammar cache.

For EPUB call epub with a caller-provided Package. No archive is opened here.
This is the PartReader trait from uturis-base. The package from uturis-office implements it.
The caller must enforce the
uncompressed size and reject paths outside the package. A malformed container
can fail before any text is available. Books use an inert HTML tokenizer
for HTML parts. Book previews extract text and images in reading order. Unsupported chapter
markup remains available as inert text. No external images are loaded.
