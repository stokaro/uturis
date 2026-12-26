# Origins

This list has all code in the repository that comes from another project, with the commit it was taken from. A pull request that brings such code adds a line. Code of third parties keeps its own notice too, and the line names its license.

| Here | Taken from | Commit | License | Changes |
| --- | --- | --- | --- | --- |
| `xtask/src/main.rs`, `.cargo/config.toml`, `.gitattributes`, `deny.toml`, `.github/workflows/ci.yml`, `.github/pull_request_template.md` | [Depaper](https://github.com/stokaro/depaper), the files with the same names | `4762c886d5b7e0bd465b9b5c126fedd620ffb91b` | MIT, Copyright (c) 2026 Stokaro | Only the parts that are needed here, with other systems and licenses |
| `crates/picture/src/jpeg.rs`, `png.rs`, `tiff.rs`, `reduce.rs` and `samples.rs`, with their tests | [ArcForge](https://github.com/stokaro/arcforge), `crates/ui-egui/src/preview_image_jpeg.rs` and `preview_image_reduce.rs` | `43ed0b4dd10d8b6480a2602aa1f189d3625e8f05` | MIT, Copyright (c) 2026 Stokaro | Split by format; the limits, the stop and the errors are those of `uturis-base`; heads, pages, and pictures with a missing end are new |
| `crates/picture/src/whole.rs`, and the tests for large pictures and for DDS in `crates/picture/tests/large.rs` and `formats.rs` | [ArcForge](https://github.com/stokaro/arcforge), `crates/ui-egui/src/preview_image.rs` | `43ed0b4dd10d8b6480a2602aa1f189d3625e8f05` | MIT, Copyright (c) 2026 Stokaro | Without the types of the interface and the decoder of the system; heads and animations are new |
| The resolution in `crates/picture/src/exif.rs`, `jpeg.rs`, `tiff.rs` and `whole.rs`, and the limit of 10,000 pages in `tiff.rs` | [Depaper](https://github.com/stokaro/depaper), `crates/processing/src/job/picture_file.rs` and `tiff_file.rs` | `65005175e259fbccec2703a11707b32c7c75524d` | MIT, Copyright (c) 2026 Stokaro | Written again after these functions, for input that is read in parts |
| `places` in `crates/picture/src/pixels.rs` | [image](https://github.com/image-rs/image), `thumbnail` in `src/imageops/sample.rs` | version 0.25.10 | MIT or Apache-2.0 | Written again, only the rule which columns and rows become one |
