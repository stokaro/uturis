//! Reads picture files and gives their pixels.
//!
//! [`PictureFile`] opens a file, [`PictureFile::info`] reads the head of a frame, and
//! [`PictureFile::decode`] gives its pixels: upright, with 8 bits for each channel, in full size or
//! within a longest side. They are gray, RGB or RGBA, as in the file, and [`Pixels::into_rgba`]
//! makes one form out of the three. The input is a slice, or anything that can be read at any
//! place. The content decides the format, and never the name. The crate changes no file, uses no
//! network and starts no program.
//!
//! # Formats
//!
//! | Format | A large one becomes small while it is read | Frames | With a missing end |
//! | --- | --- | --- | --- |
//! | JPEG | yes | 1 | shown, also if it is damaged |
//! | PNG | yes | all of an APNG | shown, also if it is damaged, but not if it is interlaced |
//! | TIFF | yes, except 32 bits | all pages | the strips and tiles that are complete, and the good lines of a fax of group 3 |
//! | GIF, WebP | no | all | an error |
//! | BMP, DDS, Farbfeld, HDR, PNM, QOI, TGA | no | 1 | an error |
//! | OpenEXR | no | 1, the first layer with RGB | an error |
//! | ICO | no | 1, the largest picture | an error |
//!
//! A frame of an animation is the whole picture at that moment. To show one, the crate decodes all
//! frames before it. The first frame of a PNG is the picture that programs without animations show.
//!
//! A TIFF can be a BigTIFF, and it can have both orders of bytes and of bits, palettes, 1 to 16 bits
//! for a value, and each color stored alone. Its pixels can be packed with fax group 3 and 4, LZW
//! (also in the form from before TIFF 6.0), Deflate, JPEG, PackBits, LZMA, Zstandard, or the
//! compression 32771, which is a fax too.
//!
//! LZMA and Zstandard are the features `tiff-lzma` and `tiff-zstd`, which are on by default. Without
//! one of them, such a TIFF gives [`Error::NotSupported`].
//!
//! JPEG with 12 bits, arithmetic coding or several sizes is not supported. The same is true for
//! TIFF with Lab, JBIG, JPEG 2000 or WebP, with 32 bits in tiles for each color alone, with fewer
//! pixels for the colors than for the brightness if each is stored alone, or with a fax of group 4
//! that has more than 65,535 rows in one strip. It is also true for DDS with sides that are no
//! multiple of 4. HEIC needs the optional feature `heic`. AVIF is recognized only.
//!
//! An SVG has no size in pixels and needs fonts, so [`PictureFile`] does not read it, and
//! [`Drawing`] does, see [Drawings](#drawings).
//!
//! # Cut and damaged files
//!
//! Such a file is an error, unless the caller asks for a picture with gaps. The table says which
//! formats can give one. The result then says why rows are missing, and what it shows instead: gray
//! for JPEG, and for PNG and TIFF white, or transparent pixels if there is alpha. It says how many
//! rows are missing if the file is cut, and for a TIFF. In a damaged JPEG or PNG, rows that are shown
//! can be wrong too, so there is no exact number. But `at_least` still counts the rows at the end that
//! are not shown: all behind the damage in a PNG, and in a JPEG those that stay gray, because its
//! decoder can go on behind the damage. A program can use the number to refuse a picture that is
//! almost empty. It is 0 for a progressive JPEG, and for one that is too large to be decoded whole. A
//! page that is exactly as gray itself, with 128 in each channel, cannot be told apart from an empty
//! one if it is damaged.
//!
//! For TIFF, the count is a lower bound. Raw, LZW and PackBits strips have no checksum,
//! so a wrong byte can change pixels without a warning. A cut progressive JPEG can look
//! damaged if it ends inside a scan. In a test of 852 cuts, this happened 13 times.
//!
//! Some programs write bytes in front of a marker of a JPEG that do not belong there. As in libjpeg,
//! they change nothing. There is a note if they are not all zeros and could belong to the picture:
//! more than 5 can be a segment that lost its marker, and with it for example the colors. Directly
//! behind a table, one is enough, because it can be the last number of a table that got too long. So
//! a file whose picture is right can have this note too. With four colors and without the mark of
//! Adobe, such a file is an error, because the lost segment can be the one that says which way around
//! the values are.
//!
//! A fax of group 3 can lose lines in two ways, and each has a note of its own. A damaged line shows
//! the line above it, as fax machines do it. Lines that are not there are white, or black in a file
//! that counts its colors the other way around. If a tenth of the lines or less is left, the page is
//! an error. A fax has no checksum, so a wrong bit can also give a wrong line without a note,
//! mostly if lines depend on the one above.
//!
//! [`Error::EndMissing`] and [`Gap::EndMissing`] need a sure sign, so that a complete file with one
//! wrong byte is never called cut:
//!
//! - JPEG, PNG, GIF and QOI have a mark at their end.
//! - WebP, BMP and DDS name their size.
//! - For a TIFF, two strips or tiles that follow each other have to be behind the end of the file.
//!   Many programs write the list of the pages last, and then a cut file has no list.
//!
//! A cut file is [`Error::Damaged`] for the other formats, and for a TIFF without this sign.
//!
//! Damage can also stay hidden. JPEG has no checksum, so one wrong byte inside of its data can give
//! a picture with wrong colors, without an error and without a note.
//!
//! # Limits
//!
//! Every limit of [`Limits`] is checked with the numbers of the head, before a pixel is decoded:
//!
//! - [`Limits::pixels`] counts for a picture that is decoded whole, and for a result. A larger
//!   JPEG, PNG or TIFF can still give a small result, and there is no limit for how large it is. A
//!   program that wants to refuse it compares [`Info`] with a number of its own.
//! - [`Limits::decoder_bytes`] counts for the pixels as the file has them: the whole picture, or a
//!   row, strip or tile. The averages for a small result have the same limit. If a TIFF stores each
//!   color alone, the strips of all colors count together. A strip of a fax of group 3 has to be in
//!   memory as it is packed, so it counts too, and the error has the bytes that it needs.
//!
//! The pixels are not all of the memory. The readers of JPEG, PNG and TIFF need up to twice
//! [`Limits::decoder_bytes`], and refuse a file that needs more, such as a PNG with very long rows. A
//! TIFF with LZMA or Zstandard can need two and a half times as much. A result that has to be turned
//! is there twice for a moment. This is how far the process grew in our measurements:
//!
//! | Picture | Result | Memory |
//! | --- | --- | --- |
//! | JPEG, PNG and TIFF with 100 megapixels in RGB | within 2048 | 54 to 62 MiB |
//! | PNG and TIFF with 100 megapixels in RGBA, 8 and 16 bits | within 2048 | 83 MiB |
//! | PNG with 900 megapixels in black and white | within 2048 | 20 MiB |
//! | PNG with the longest rows, TIFF with the largest strip | within 2048 | 91 and 122 MiB |
//! | JPEG, PNG and TIFF with 25 megapixels in RGB | full size | 73 MiB |
//! | JPEG and PNG with 100 megapixels in gray | full size | 96 MiB |
//! | TIFF with 139 megapixels in black and white | full size | 134 MiB |
//! | the other formats, with up to 96 MiB of pixels | both | 55 to 240 MiB |
//!
//! All rows except those of the scans are with the usual limits. A lossy WebP with alpha needs most.
//! A JPEG whose passes need too much memory is decoded in a smaller size, or refused. A later frame
//! of an animation needs three times the bytes of the picture.
//!
//! # Stop and time
//!
//! The readers look at [`Stop`] for every 4 KB of the file and for every row that they put
//! together. A JPEG, PNG or TIFF with 100 megapixels needed at most 45 ms after a stop, wherever it
//! came. Some decoders read all of their data before they begin, and then nothing ends them:
//!
//! - A lossy WebP with 24 megapixels took up to 0.8 seconds, and a lossless one 0.15 seconds.
//! - A fax with 480 megapixels in one strip took 0.25 seconds.
//!
//! The other formats with 24 megapixels ended after about 0.1 seconds.
//!
//! # Smaller pictures
//!
//! Each pixel of a smaller picture is the average of the pixels at its place. They are put together
//! before the picture is turned, and the half goes up. With alpha, a color counts as much as its
//! alpha. So red stripes on a transparent ground become half transparent and stay red, and the edge
//! of a logo does not get darker. A place where all pixels are transparent is 0 in all four numbers,
//! and the colors behind them cannot be seen. This does not change a picture that keeps its size: its
//! pixels are those of the file.
//!
//! The limits decide whether a PNG or a TIFF is decoded whole first, or made smaller while it is
//! read. The result does not show which one it was. Without alpha, it is the same in both ways, and
//! numbers of 16 bits are rounded to 8 before the average for that. With alpha, the two results can
//! differ by 1 with 16 bits, or with more than 258 pixels at a place, or if the file has its colors
//! multiplied with alpha.
//!
//! Two cases are less exact:
//!
//! - A TIFF with alpha of 16 bits that is within the limits, while the exact sums need too much
//!   memory. With the usual limits, that is a result of more than 6 megapixels, or a strip near the
//!   limit that stores each color alone. Its numbers are rounded to 8 bits first, so colors that are
//!   almost transparent have a wrong weight.
//! - A JPEG that is too large to be decoded whole. Its decoder makes it smaller by itself, in steps
//!   of an eighth and not with averages. Only the rest of the way has the averages.
//!
//! # Colors
//!
//! The crate converts no colors. The result has the values of the file, and [`Info::profile`] says
//! what they mean. Whether a caller can ask for sRGB later is open, see
//! [issue 3](https://github.com/stokaro/uturis/issues/3).
//!
//! The profile fits the pixels of [`Picture`], also those of a gray file. It does not fit the
//! result of [`Pixels::into_rgba`] for a gray file, and never the one of a CMYK file.
//!
//! Four things happen to the values on the way:
//!
//! - More than 8 bits are rounded to 8, and [`NotShown::Depth`] says so. Floating point values below
//!   0 and above 1 become 0 and 1, so bright parts of an HDR picture become white.
//! - Colors that are multiplied with alpha in the file are divided by it. Every OpenEXR has such
//!   colors, and a TIFF that says so with the number 1 in `ExtraSamples`. A pixel with an alpha of 0
//!   has the color 0. A color above its alpha becomes 1. In floating point it is bright light, so for
//!   a smaller picture it counts as it is, and only the average is cut to 1.
//! - CMYK becomes RGB with a simple formula, see [`Channels::Cmyk`] and [`JpegInfo`].
//! - Palettes become RGB, and black and white becomes gray.
//!
//! # Drawings
//!
//! [`Drawing`] draws SVG files with [`resvg`](https://docs.rs/resvg). It needs the feature `svg`,
//! which is off by default, because it makes a program about 4 MB larger. Without it, an SVG is
//! still a known format, and [`Drawing::open`] gives [`Error::NotSupported`].
//!
//! The program gives the fonts, and the size of the result. A drawing uses no other file: no
//! picture, style sheet or font at an address or in a folder, and no entity from another file.
//!
//! The library never sees the file of a stranger. The crate reads the file, and writes a new one
//! with only what it knows. This is all of it:
//!
//! | | Known |
//! | --- | --- |
//! | Elements | `a`, `circle`, `clipPath`, `defs`, `ellipse`, `filter`, `g`, `image`, `line`, `linearGradient`, `marker`, `mask`, `path`, `pattern`, `polygon`, `polyline`, `radialGradient`, `rect`, `stop`, `svg`, `switch`, `symbol`, `text`, `textPath`, `tref`, `tspan`, `use` |
//! | Steps of a filter | `feBlend`, `feColorMatrix`, `feComponentTransfer`, `feComposite`, `feConvolveMatrix`, `feDiffuseLighting`, `feDisplacementMap`, `feDistantLight`, `feDropShadow`, `feFlood`, `feFuncA`, `feFuncB`, `feFuncG`, `feFuncR`, `feGaussianBlur`, `feImage`, `feMerge`, `feMergeNode`, `feMorphology`, `feOffset`, `fePointLight`, `feSpecularLighting`, `feSpotLight`, `feTile`, `feTurbulence` |
//! | Properties, as an attribute or in a style | `alignment-baseline`, `background-color`, `baseline-shift`, `clip-path`, `clip-rule`, `color`, `color-interpolation`, `color-interpolation-filters`, `direction`, `display`, `dominant-baseline`, `fill`, `fill-opacity`, `fill-rule`, `filter`, `flood-color`, `flood-opacity`, `font-family`, `font-kerning`, `font-optical-sizing`, `font-size`, `font-stretch`, `font-style`, `font-variant`, `font-variation-settings`, `font-weight`, `image-rendering`, `isolation`, `kerning`, `letter-spacing`, `lighting-color`, `marker-end`, `marker-mid`, `marker-start`, `mask`, `mask-type`, `mix-blend-mode`, `opacity`, `overflow`, `paint-order`, `shape-rendering`, `stop-color`, `stop-opacity`, `stroke`, `stroke-dasharray`, `stroke-dashoffset`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-opacity`, `stroke-width`, `text-anchor`, `text-decoration`, `text-rendering`, `transform`, `transform-origin`, `visibility`, `white-space`, `word-spacing`, `writing-mode` |
//! | In a style only | `cx`, `cy`, `d`, `height`, `r`, `rx`, `ry`, `width`, `x`, `y`, with numbers and lengths, and the short forms `font` and `marker` |
//! | Colors | names, `#` with 3, 4, 6 and 8 signs, `currentColor`, and `rgb()`, `rgba()`, `hsl()`, `hsla()` in their old and new forms |
//! | Values | `var()` with names such as `--color`, `light-dark()` with its first value, `inherit`, `initial`, `unset`, `!important` |
//! | Selectors | `*`, names, classes, `#id`, `[a]` with all comparisons, `:not()`, `:is()`, `:where()`, `:nth-child()` and its relatives, `:root`, and the four ways to join them |
//! | Rules | `@layer`, and `@media` for a screen in light colors |
//! | Conditions, for a `switch` and for others | `systemLanguage` with English, `requiredExtensions` with HTML or MathML. `requiredFeatures` is always true, as in a browser |
//! | References | `#name` inside of the file, and `data:` for pictures |
//!
//! A value that the crate does not understand does not replace the one before it, as in CSS. There is
//! no note if the one before it stands in the same rule, because programs write such pairs for newer
//! and older viewers. The result has a note for what is not there:
//!
//! | Note | What the file has |
//! | --- | --- |
//! | [`NotShown::Parts`] | another element of SVG, such as text of old versions of Inkscape (`flowRoot`) or a mesh; another value of a property above; another selector or `@media`; a rule inside of a rule; `all`, `backdrop-filter`, `clip`, `mask-border`, `mask-composite`, `mask-image`, `offset-path`, `rotate`, `scale`, `text-decoration-color`, `text-decoration-style`, `text-decoration-thickness`, `text-orientation`, `text-shadow`, `text-transform`, `transform-box`, `translate`, `vector-effect`, `-webkit-mask`, `-webkit-mask-image`, `-webkit-text-stroke`, if they do something; a font inside of the file; something that contains itself; small capitals, if the font has none |
//! | [`NotShown::Outside`] | a picture, a drawing, a style sheet or a font at an address or in another file |
//! | [`NotShown::Images`] | a picture inside of the file that this crate cannot read. An SVG inside of an SVG is one of them. The others are decoded with the limits and the notes of [`PictureFile`] |
//! | [`NotShown::Characters`] | characters that no font of the program has, each with its number |
//! | [`NotShown::Script`] | a script. Nothing runs |
//! | [`NotShown::Movement`] | an animation, or `@keyframes`. The result is what the file shows without it |
//! | [`NotShown::Html`] | HTML inside of a drawing, also if the file has a text for viewers without HTML and this has other words. The words of the HTML are in [`Drawing::text`] |
//!
//! Other properties and attributes have no note. Most of them change nothing that a picture shows
//! (`cursor`, `aria-label`), or no browser knows them. One that does belongs into the first row.
//! The same is true for the elements `title`, `desc`, `metadata`, `view`, `cursor`,
//! `color-profile`, `font-face`, `font-face-src`, `handler` and `hkern`, and for all elements of
//! other formats, such as the notes of a drawing program. A reference to a name that is not in the
//! file, or to an element that cannot be used there, has no note either, because browsers draw the same.
//!
//! Files in UTF-8, UTF-16, Latin-1 and the table 1252 of Windows are read, and also files that do
//! not name the namespace of SVG. A file that is packed with gzip (`.svgz`) has to be unpacked
//! first.
//!
//! **A small file can want more than any computer has,** for example with copies of copies or with
//! filters over the whole picture. The library cannot be stopped, and it does not say what it
//! needs. So the crate counts the work for each of its loops before it begins. An estimate of more
//! than a second is [`Error::Limit`] with [`LimitKind::WorkTime`], and more memory than
//! [`Limits::decoder_bytes`] for the layers is one too. The estimate is for a usual computer of
//! today. The longest of 354 files that were made to need long took 2.4 seconds on a busy one. [How
//! an SVG is drawn](https://github.com/stokaro/uturis/blob/main/docs/svg.md) has a table with each
//! loop and what limits it.
//!
//! A file with numbers above a billion, with places of more than a million pixels, or with more
//! than 200 levels of elements or copies, is not supported. This depth fits into a stack of 2 MB.
//!
//! The library ends the program at some rare drawings. The checks find those that we know, and a
//! `catch_unwind` around the library makes an error of the others. The program still writes the
//! message of its panic hook then. With `panic = "abort"`, such a file would end the program.
//!
//! [`Error::Damaged`]: uturis_base::Error::Damaged
//! [`Error::EndMissing`]: uturis_base::Error::EndMissing
//! [`Error::NotSupported`]: uturis_base::Error::NotSupported
//! [`Gap::EndMissing`]: uturis_base::Gap::EndMissing
//! [`Error::Limit`]: uturis_base::Error::Limit
//! [`LimitKind::WorkTime`]: uturis_base::LimitKind::WorkTime
//! [`Limits`]: uturis_base::Limits
//! [`Limits::pixels`]: uturis_base::Limits::pixels
//! [`Limits::decoder_bytes`]: uturis_base::Limits::decoder_bytes
//! [`NotShown::Characters`]: uturis_base::NotShown::Characters
//! [`NotShown::Depth`]: uturis_base::NotShown::Depth
//! [`NotShown::Html`]: uturis_base::NotShown::Html
//! [`NotShown::Images`]: uturis_base::NotShown::Images
//! [`NotShown::Movement`]: uturis_base::NotShown::Movement
//! [`NotShown::Outside`]: uturis_base::NotShown::Outside
//! [`NotShown::Parts`]: uturis_base::NotShown::Parts
//! [`NotShown::Script`]: uturis_base::NotShown::Script
//! [`Stop`]: uturis_base::Stop

mod end;
mod exif;
mod file;
mod format;
#[cfg(feature = "heic")]
mod heic;
mod info;
mod jpeg;
mod overlay;
mod pixels;
mod png;
mod reduce;
#[cfg(test)]
mod samples;
mod svg;
mod tiff;
mod whole;

pub use file::{PictureFile, Request, Size};
pub use format::Format;
pub use info::{Channels, Direction, Info, JpegInfo, Profile, Resolution};
pub use svg::{DrawRequest, Drawing, Fonts, UsualFont, WantedFonts};
pub use uturis_base::{Picture, Pixels};
