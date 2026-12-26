//! Reads picture files and gives their pixels.
//!
//! [`PictureFile`] opens a file, [`PictureFile::info`] reads the head of a frame, and
//! [`PictureFile::decode`] gives its pixels: upright, in RGBA with 8 bits, in full size or within a
//! longest side. The input is a slice, or anything that can be read at any place. The content
//! decides the format, and never the name. The crate changes no file, uses no network and starts no
//! program.
//!
//! # Formats
//!
//! | Format | A large one becomes small while it is read | Frames | With a missing end |
//! | --- | --- | --- | --- |
//! | JPEG | yes | 1 | shown, also if it is damaged |
//! | PNG | yes | all of an APNG | shown, also if it is damaged, but not if it is interlaced |
//! | TIFF | yes, except 32 bits and colors that are stored alone | all pages | the strips and tiles that are complete |
//! | GIF, WebP | no | all | an error |
//! | BMP, DDS, Farbfeld, HDR, PNM, QOI, TGA | no | 1 | an error |
//! | OpenEXR | no | 1, the first layer with RGB | an error |
//! | ICO | no | 1, the largest picture | an error |
//!
//! A frame of an animation is the whole picture at that moment. To show one, the crate decodes all
//! frames before it. The first frame of a PNG is the picture that programs without animations show.
//!
//! JPEG with 12 bits, arithmetic coding or several sizes, TIFF with palettes, Lab, 2 or 4 bits, fax
//! group 3 or JBIG, AVIF and HEIC are not supported. More kinds of TIFF, HEIC and SVG are planned.
//!
//! # Cut and damaged files
//!
//! Such a file is an error, unless the caller asks for a picture with gaps. The table says which
//! formats can give one. The result then says how many rows are missing, why, and what it shows
//! instead: gray for JPEG, and transparent pixels for PNG and TIFF.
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
//! # Limits
//!
//! Every limit of [`Limits`] is checked with the numbers of the head, before a pixel is decoded:
//!
//! - [`Limits::pixels`] counts for a picture that is decoded whole, and for a result. A larger
//!   JPEG, PNG or TIFF can still give a small result, and there is no limit for how large it is. A
//!   program that wants to refuse it compares [`Info`] with a number of its own.
//! - [`Limits::decoder_bytes`] counts for the pixels as the file has them: the whole picture, or a
//!   row, strip or tile. The averages for a small result have the same limit.
//!
//! The pixels are not all of the memory. With the usual limits, the process grew by at most this in
//! our measurements:
//!
//! | Picture | Result | Memory |
//! | --- | --- | --- |
//! | JPEG, PNG and TIFF with 100 megapixels | within 2048 | 42 to 64 MiB |
//! | PNG with 900 megapixels | within 2048 | 80 MiB |
//! | 96 MiB of pixels, decoded whole | within 2048 | 55 to 190 MiB |
//! | 96 MiB of pixels, decoded whole | full size | up to 195 MiB |
//!
//! A JPEG that is progressive needs more, and it is refused or decoded in a smaller size if its
//! work needs more than twice [`Limits::decoder_bytes`]. A later frame of an animation needs three
//! times the bytes of the picture.
//!
//! # Stop and time
//!
//! The readers look at [`Stop`] for every 4 KB of the file and for every row that they put
//! together. A JPEG, PNG or TIFF with 100 megapixels ends less than 100 ms after a stop, and a test
//! measures it. Pictures of the other formats within the usual limits did too when we measured
//! them, with one exception: a lossy WebP is decoded to its end first. With 24 megapixels, this
//! took 0.3 seconds.
//!
//! # Colors
//!
//! The crate converts no colors. The result has the values of the file, and [`Info::profile`] says
//! what they mean. Whether this crate or the program makes sRGB out of them is still open, see
//! [issue 1](https://github.com/stokaro/uturis/issues/1).
//!
//! Three things happen on the way to RGBA with 8 bits:
//!
//! - More than 8 bits are cut to 8, and [`NotShown::Depth`] says so. Floating point values below 0
//!   and above 1 become 0 and 1, so bright parts of an HDR picture become white.
//! - CMYK becomes RGB with a simple formula, see [`Channels::Cmyk`].
//! - Gray values and palettes become RGB.
//!
//! [`Error::Damaged`]: uturis_base::Error::Damaged
//! [`Error::EndMissing`]: uturis_base::Error::EndMissing
//! [`Gap::EndMissing`]: uturis_base::Gap::EndMissing
//! [`Limits`]: uturis_base::Limits
//! [`Limits::pixels`]: uturis_base::Limits::pixels
//! [`Limits::decoder_bytes`]: uturis_base::Limits::decoder_bytes
//! [`NotShown::Depth`]: uturis_base::NotShown::Depth
//! [`Stop`]: uturis_base::Stop

mod end;
mod exif;
mod file;
mod format;
mod info;
mod jpeg;
mod overlay;
mod pixels;
mod png;
mod reduce;
#[cfg(test)]
mod samples;
mod tiff;
mod whole;

pub use file::{Picture, PictureFile, Request, Size};
pub use format::Format;
pub use info::{Channels, Direction, Info, Profile, Resolution};
