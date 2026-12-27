# How an SVG is drawn

`uturis-picture` draws SVG files with [`resvg`](https://docs.rs/resvg) 0.51.0 and its reader `usvg`. Both cannot be stopped, do not say what they need, and leave out what they do not know without a word. An SVG can also come from anybody. So the library never sees the file:

1. The crate reads the XML, the styles and the pictures itself.
2. It writes a new, plain SVG. This one has only elements, properties and values that the crate knows, names that the crate has given, and pictures that the crate has decoded. A real writer puts each text into the file, and nothing is copied as it is.
3. What the crate does not know is not in the new file, and the result has a note for it.
4. It counts what the new file costs. If this is too much, the file is an error.
5. The library reads the new file. The crate then counts what the drawing costs in the size that is wanted, and draws.

The [documentation of the crate](../crates/picture/src/lib.rs) has the list of what it knows, and what has a note.

The code is in `crates/picture/src/svg/`: `detect.rs` finds out whether a file is an SVG, `xml.rs` looks at the text, `elements.rs`, `sheet.rs` and `value.rs` know the elements, rules and values, `plain.rs` makes the plain drawing and `write.rs` its text. `weight.rs` counts the reading, `cost.rs` the drawing, and `tree.rs` puts all of it together.

## What limits each loop

One step is about a nanosecond on a usual computer of today. To open a file and to draw it can need 1,000,000,000 steps each. More is `LimitKind::WorkTime`. Our own work on a file has an allowance of 300,000,000 smaller steps. A loop that is not in these tables is a mistake, so please look here first after an update of the library.

The crate checks for cancellation while spending its allowance. These counts bound the work and storage of individual stages. Use a worker with process limits for a hard memory or time limit.

### Before the library

| Loop | What makes it long | What limits it |
| --- | --- | --- |
| Reading the XML (`roxmltree`) | The length, and the number of its elements, texts and comments | 32 MiB of text, 1,000,000 signs `<`, 600,000 nodes (`xml.rs`, `tree.rs`) |
| Entities | One that is named many times, and one inside of another one | 100 entities, and 8 MiB of text that they can bring in. Their attributes and prefixes count each time (`xml.rs`) |
| Prefixes of names | The reader goes through them for each name. An element with a new one copies those of its parents | 10,000 in a file, and prefixes × names at most 200,000,000. Prefixes × namespace declarations, including default ones, at most 8,000,000 (`xml.rs`) |
| Attributes of an element | The reader compares each one with the others | 200,000,000 comparisons in a file. Each 16 bytes outside quoted values add to the count (`xml.rs`) |
| Elements inside of each other | The stack | 200 levels (`elements.rs`) |
| Reading a style sheet | Its length, and the blocks inside of blocks | The allowance: each level pays for its letters. 200 levels (`sheet.rs`) |
| Storage for styles | Short selectors and repeated declarations | Before allocation, 300 steps per selector byte, 2,000 per selector, 500 per part or declaration |
| Counting references | Many masks under the same groups | Each parent, attribute and inherited link uses the shared allowance. A cached subtree counts again at each use |
| Font coverage | Characters × faces | Each face pays for the characters still missing. Only the drawing loses these characters. The searchable text keeps them |
| Finding the rules for an element | Elements × rules × parts of a selector × parents and elements before it | The allowance: each comparison pays. A selector looks at each element once for each of its parts (`sheet.rs`) |
| Values of an element | Elements × declarations × letters | The allowance (`plain.rs`) |
| Names such as `--color` | Each element with one of its own copies those of its parent | The allowance, 500 steps for each name (`plain.rs`) |
| `var()` | A name that has two others in it doubles its length each time | 10,000 letters and 100 replacements for a value. Each pass pays for the current length (`value.rs`) |
| Words of a text in a `tref` | Elements × letters | The allowance, 100 steps for a letter (`plain.rs`) |
| Pictures | Pixels, and copies of one picture | Each different one is decoded once. The pixels of all, also of those that cannot be read, have the limit of one picture (`tree.rs`) |
| Text of the new file | Elements × values | It has no value more than the file or its style sheets gave to an element, and these paid |

### Reading, by `usvg`

All of these are in `weight.rs`. "Copies" are those of `use`, and those of patterns, markers, masks and other things for each element that uses them. A thing inside of a thing multiplies.

| Loop | What makes it long | What is counted |
| --- | --- | --- |
| Elements | Elements with all copies | 6,000 steps for each, 1,000 for a small one of a gradient or filter |
| Copies of a `use` | It goes over all nodes of the original first | The elements of the original. The new file has no comments |
| Attributes | For each property, the library looks at the attributes of the element and of all its parents | Attributes × elements inside, 100 steps |
| Values that a group hands down | They are read again for each element inside | Letters × elements inside, 10 steps |
| Paths | Letters, and the curves of arcs and round forms | 10 steps for a letter, 100 for a curve |
| Markers | One copy for each point of a line | Points × weight of the marker, including arc subdivisions and 16 points per round shape or rectangle. Context paint together with linked paint is refused before rendering |
| Gradients, patterns, masks, clip paths, filters | One copy for each user. Each is compared with all before it | Users × weight, and half a step for each pair. A function such as `blur()` counts as a filter |
| Gradients and patterns that lead to another one | The length of this chain | 200 levels |
| Steps of a filter | Each looks for the results of those before it | 50 steps for each pair |
| Letters of a text | Each is looked up in the font and becomes a path | 10,000 steps, spaces too |
| Parts of a text | The text is put together again for each part with a style of its own | Parts × letters, 250 steps |
| Letters of a text, among each other | They are searched one after the other | 2.5 steps for each pair |
| Letters on a path | The library goes along the path for each letter | Letters × points, 1 step |
| A character without a font | The library opens all fonts for it | Each different character is looked for once (`tree.rs`). Font files are read once |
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

354 files that want too much, and random ones, say whether a row is missing in the tables. `crates/picture/tests/svg.rs` has the most important kinds, and `svg_styles.rs` the values and rules with what they mean.
