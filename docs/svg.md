# How an SVG is drawn

`uturis-picture` draws SVG files with [`resvg`](https://docs.rs/resvg) 0.51.0 and its reader `usvg`. Both cannot be stopped, do not say what they need, and leave out what they do not know without a word. An SVG can also come from anybody. So the library never sees the file:

1. The crate reads the XML, the styles and the pictures itself.
2. It writes a new, plain SVG. This one has only elements, properties and values that the crate knows, names that the crate has given, and pictures that the crate has decoded. A real writer puts each text into the file, and nothing is copied as it is.
3. What the crate does not know is not in the new file, and the result has a note for it.
4. It counts what the new file costs. If this is too much, the file is an error.
5. The library reads the new file. The crate then counts what the drawing costs in the size that is wanted, and draws.

The [documentation of the crate](../crates/picture/src/lib.rs) has the list of what it knows, and what has a note.

The code is in `crates/picture/src/svg/`: `detect.rs` finds out whether a file is an SVG, `xml.rs` looks at the text, `elements.rs`, `sheet.rs` and `value.rs` know the elements, rules and values, `plain.rs` makes the plain drawing, `drawing.rs` has its elements, and `write.rs` writes its text. `letters.rs` finds the fonts. `weight.rs` counts the reading, `cost.rs` the drawing, and `tree.rs` puts all of it together. `work.rs` has the allowance for the crate itself.

## What limits each loop

One step is about a nanosecond on a usual computer of today. To open a file and to draw it can need 1,000,000,000 steps each. More is `LimitKind::WorkTime`. A loop that is not in these tables is a mistake, so please look here first after an update of the library.

### One place for our own work

The crate itself has an allowance of 300,000,000 smaller steps for a file (`work.rs`). A loop does not have to remember that. It gets what it needs only for a payment:

- `Elements` keeps the nodes of the file for itself. A name of an attribute, a value, a text or a list of children comes from a method that takes the allowance and pays for what it reads.
- `New`, an element of the new file, takes a value, a text or a child only with the allowance, and gives its lists only with it too. A byte that stays in the memory costs 5 steps, so a file cannot fill more than 60 MB with copies.
- A value of the new file has a type: a text, links to other elements, an address, or the paint of another element (`context-fill`). `weight.rs` has one `match` over them, without a default. So the compiler asks what a new kind costs.

Each payment also looks at `Stop` now and then.

For the library this is not possible, because its loops are not ours. There, only the tables help.

### Before the library

| Loop | What makes it long | What limits it |
| --- | --- | --- |
| Reading the XML (`roxmltree`) | The length, and the number of its elements, texts and comments | 32 MiB of text, 1,000,000 signs `<`, 600,000 nodes (`xml.rs`, `tree.rs`) |
| Copies of prefixes | For each element with a new prefix or format, the reader copies those of its parents | Different prefixes × elements with new ones, at most 50,000,000 (`xml.rs`) |
| Entities | One that is named many times, and one inside of another one | 100 entities, and 8 MiB of text that they can bring in. Their attributes and prefixes count each time (`xml.rs`) |
| Prefixes of names | The reader goes through them for each name | 10,000 in a file, and prefixes × names at most 200,000,000 (`xml.rs`) |
| Attributes of an element | The reader compares each one with the others. A long name takes longer | 200,000,000 comparisons in a file, so about 20,000 attributes of one element (`xml.rs`) |
| Elements inside of each other | The stack | 200 levels (`elements.rs`) |
| Reading a style sheet | Its length, and the blocks inside of blocks | The allowance: each level pays for its letters. 5 levels (`sheet.rs`) |
| Rules in the memory | Selectors and declarations need much more room than their letters | The allowance: 150 steps for a letter of a selector, 300 for a declaration (`sheet.rs`) |
| Finding the rules for an element | Elements × rules × parts of a selector × parents and elements before it | The allowance: each comparison pays. A selector looks at each element once for each of its parts (`sheet.rs`) |
| Values of an element | Elements × declarations × letters | The allowance (`plain.rs`) |
| Names such as `--color` | Each element with one of its own copies those of its parent | The allowance, 500 steps for each name and 5 for a letter (`plain.rs`) |
| `var()` | A name that has two others in it doubles its length each time. Each element does it again | 10,000 letters and 100 replacements for a value, and the allowance: each replacement pays for the whole value before and after it (`value.rs`) |
| Words of a text in a `tref` | Elements × letters | The allowance (`plain.rs`) |
| Counting the plain drawing | Each mask, pattern or marker looks at all elements around it | The allowance. The count also ends as soon as it is above the limit (`weight.rs`) |
| Letters in the fonts | Different letters × fonts that do not have them | The allowance. Each letter is looked for once (`letters.rs`) |
| Pictures | Pixels, and copies of one picture | Each different one is decoded once. The pixels of all, also of those that cannot be read, have the limit of one picture (`tree.rs`) |
| Text of the new file | Elements × values | The allowance: a value pays when it gets into the new file (`drawing.rs`) |

### Reading, by `usvg`

All of these are in `weight.rs`. "Copies" are those of `use`, and those of patterns, markers, masks and other things for each element that uses them. A thing inside of a thing multiplies. The weight of an element is counted once and then known, also if a reference has led there first.

| Loop | What makes it long | What is counted |
| --- | --- | --- |
| Elements | Elements with all copies | 6,000 steps for each, 1,000 for a small one of a gradient or filter |
| Copies of a `use` | It goes over all nodes of the original first | The elements of the original. The new file has no comments |
| Attributes | For each property, the library looks at the attributes of the element and of all its parents | Attributes × elements inside, 100 steps |
| Values that a group hands down | They are read again for each element inside | Letters × elements inside, 10 steps |
| Paths | Letters, and the curves of arcs and round forms | 10 steps for a letter, 100 for a curve |
| Markers | One copy for each point of a line. An arc becomes several curves, each with a point | Points × weight of the marker. Rectangles, circles and ellipses get no markers: the library would draw them, and browsers do not |
| `context-fill` and `context-stroke` | A thing in a marker or a copy of a `use` asks for the paint of the element that shows it, and gets a copy of its pattern | Each of them counts as one more element that inherits the paint |
| Gradients, patterns, masks, clip paths, filters | One copy for each user. Each is compared with all before it | Users × weight, and half a step for each pair. A function such as `blur()` counts as a filter |
| Gradients and patterns that lead to another one | The length of this chain | 200 levels |
| Steps of a filter | Each looks for the results of those before it | 50 steps for each pair |
| Letters of a text | Each is looked up in the font and becomes a path | 10,000 steps, spaces too |
| Parts of a text | The text is put together again for each part with a style of its own | Parts × letters, 250 steps |
| Letters of a text, among each other | They are searched one after the other | 2.5 steps for each pair |
| Letters on a path | The library goes along the path for each letter | Letters × points, 1 step |
| Letters that are not in the first font | The library puts the whole text together again with each further font | The parts of the texts × letters × fonts that the drawing needs, 250 steps (`letters.rs`). Font files are read once |
| Things that contain themselves | The library follows them to its deepest level | These references are cut (`weight.rs`), and there is a note |

### Drawing, by `resvg` and `tiny-skia`

All of these are in `cost.rs`, for the size that is wanted.

| Loop | What makes it long | What is counted |
| --- | --- | --- |
| Pixels of a form | Its size, and what it is painted with | Its pixels: 1 step for a color, 6 for a linear gradient, 12 for a radial one, 40 for a pattern |
| Lines of a form | Each row looks at all lines that cross it, and sorts them | Points, rows of all lines, and how many of them cross |
| Stops of a gradient | They are searched for each pixel | 0.1 steps for each stop and pixel. In `linearRGB`, the library makes up to 256 of one, and 64 are counted |
| Lines with a width | Each point, each curve, each dash, and the joins between them | All of these, before the library makes the outline. It also looks for the borders of each line in the size of the file, and that is counted when the file is opened |
| Layers | Groups with an opacity, a mask, a clip path or a filter, inside of each other | Pixels × 12, and their memory against `Limits::decoder_bytes` |
| Filters | Pixels × steps × the size of a matrix, a radius, the octaves of a noise or the inputs of an `feMerge` | All of them, and the memory of the results that are needed at the same time |
| Tiles of a pattern | It is drawn once for each form that uses it, and then repeated | Its own drawing once for each form |
| Pictures inside | Each is decoded again each time that it is drawn | 20 steps for each of its pixels, and 40 for each pixel in the result |

`cost.rs` also refuses places above 1,000,000 pixels and numbers above a billion, because the libraries calculate with 32 bits, and end the program at some larger ones.

## How it was measured

The numbers come from measurements in release builds on Linux with x86-64, and from the review of the first version on ARM64. Two comparisons say whether the plain file still means the same:

- **With plain `resvg`,** pixel by pixel: the 1,861 test pictures of `resvg` 0.51.0, and 7,823 drawings from the packages of Debian. A difference without a note is a mistake, unless browsers do the same as this crate.
- **With `rsvg-convert`,** in blocks of 10 × 10 pixels on white, so that a letter of another font does not count much. What differs should be fonts, or the size of a file that names none.

412 files that want too much say whether a row is missing in the tables. So do random files: real ones with changes, random style sheets, random numbers, and random combinations of masks, patterns, markers, filters and copies that refer to each other, with a limit for the memory of the program. The last kind found the row for markers on rectangles. `crates/picture/tests/svg.rs` has the most important kinds, and `svg_styles.rs` the values and rules with what they mean.
