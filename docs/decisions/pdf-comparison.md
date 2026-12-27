# Which PDF reader to use (#9)

**Proposal for the owner.** Keep hayro for ArcForge's page previews. Use PDFium for
Depaper and for views that need form values or annotations. Keep a common read-only
page interface if a second backend is added. No application changes with this record.

## What differed

Of 15 single-page files, 13 opened in both engines. Three pages matched at the
threshold below. Ten differed. In a visual check the clearest differences were a
missing stamp (annotation_stamp_with_ap), a missing form field (form), a missing
comment icon (note) and different colors and missing lower panels on the PDFium
side (jpx_subsampling). The last comparison alone does not establish which
decoder is right. The JBIG2 test showed the same words with shifted edges.

The invented form below loses all nine characters of "Uturis 42" in hayro.
The left half is hayro and the right half PDFium in both pictures.

![Empty page beside the filled field](images/form-0.png)

![Empty page beside the note](images/note-0.png)

The six font and text checks (mmtype1, nonembedded_type1_tounicode, simpletype3font,
text_form, w3c and text) showed no additional clearly missing letters or confirmed
wrong typefaces by eye. Spacing and outlines differed, including the spacing
around X in nonembedded_type1_tounicode. A matching appearance does not prove a
font match. This set has no independent reference for font substitution.

The public Uturis hayro API exposes pixels and page geometry. It has no page text,
per-character boxes, join or repair API. Recovering a page from cut.pdf does not
write a repaired document. PDFium offers text and boxes through FPDFText, imports
pages through FPDF_ImportPages and can save a document after recovery. Keep joining
and saving in Depaper. Neither engine opened the encrypted sample without its password.

## Measurements

Linux x86-64, Rust 1.100.1, dev opt-level 2, installed fonts, Python 3.12,
pypdfium2 5.13.0, Pillow 13.0.0, reportlab 4.4.9. One run under concurrent build
load. Numbers are milliseconds to open and draw, then sampled peak RSS in MiB
for the whole process, including the Python runtime for PDFium. Neither measure
isolates the engine. Time excludes imports, font discovery setup and image export.
The first stamp measurement varied from 626 to 1729 ms. Use these as observations
only. At 72 dpi, count pixels differing by more than 32 in any RGB channel.
Pad fractional page edges with white. Enable forms and annotations in PDFium.

| File | hayro ms / MiB | PDFium ms / MiB | Pixels by page |
| --- | --- | --- | --- |
| annotation_stamp_with_ap | 1728.76 / 14.6 | 47.46 / 21.3 | [27623] |
| jbig2_symbol_offset | 9.60 / 9.4 | 8.70 / 20.3 | [1176] |
| jpx_subsampling | 16.95 / 6.6 | 1.61 / 17.3 | [38404] |
| mmtype1 | 9.51 / 7.1 | 23.88 / 17.4 | [322] |
| nonembedded_type1_tounicode | 10.86 / 7.0 | 3.95 / 17.8 | [310] |
| simpletype3font | 8.32 / 9.3 | 1.43 / 20.0 | [0] |
| text_form | 7.11 / 7.2 | 7.21 / 18.1 | [159] |
| w3c | 22.12 / 10.6 | 6.85 / 20.5 | [360] |
| alpha | 2.16 / 7.3 | 0.70 / 17.7 | [0] |
| cut | 6.71 / 7.3 | error | — |
| form | 4.96 / 6.4 | 1.27 / 17.9 | [6300] |
| locked | error | error | — |
| note | 6.30 / 6.9 | 9.16 / 17.9 | [332] |
| scan | 5.94 / 7.1 | 7.88 / 17.8 | [0] |
| text | 13.65 / 7.3 | 5.65 / 17.8 | [456] |

## Repeat by hand

Use a fresh directory outside the repository. Take the named PDF files from
[PDF.js](https://github.com/mozilla/pdf.js/tree/901028623eabe97a7bd611627200d4a3659de4aa/test/pdfs)
(jbig2_symbol_offset, jpx_subsampling, mmtype1, nonembedded_type1_tounicode, simpletype3font)
and [PDFium](https://github.com/chromium/pdfium/tree/a84323421e94f484faca52dd9d027934eba42ab8/testing/resources)
(annotation_stamp_with_ap and text_form). Save [W3C dummy.pdf](https://www.w3.org/WAI/ER/tests/xhtml/testfiles/resources/pdf/dummy.pdf)
as w3c.pdf. The script invents the last seven inputs. Run these commands from the root.

```sh
cargo build -p uturis-pdf --example compare
python tools/compare.py target/debug/examples/compare /path/to/test-directory
```

Open jpx_subsampling-0.png and annotation_stamp_with_ap-0.png there for the two
largest differences. Public files and their renderings stay outside this repository.
