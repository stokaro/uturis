//! Looks at a file before the reader for XML gets it.

use std::collections::HashSet;

use uturis_base::Result;

use super::{too_large_file, too_long};

/// The letters of a file. The largest of 9,683 real drawings has 2 million.
const MOST_LETTERS: usize = 32 << 20;
/// The signs `<`, one or two for each element, text and comment. The largest real drawing has 40,000.
const MOST_PARTS: usize = 1_000_000;
/// The letters that entities bring in. Drawing programs write the names of their formats as
/// entities, a few letters each.
const MOST_LETTERS_OF_ENTITIES: usize = 8 << 20;
const MOST_ENTITIES: usize = 100;
const MOST_PREFIXES: usize = 10_000;
/// For each element with a new prefix or format, the reader copies all prefixes of its parents.
const MOST_COPIES: usize = 50_000_000;
/// The reader looks through the prefixes for each name, and compares each attribute of an element
/// with those before it. A comparison takes one or two nanoseconds.
const MOST_COMPARISONS: usize = 200_000_000;

/// An error if the reader for XML would need too much. It has a limit for entities inside of each
/// other, and none for a long one that is named many times.
pub fn check(text: &str) -> Result<()> {
    if text.len() > MOST_LETTERS {
        return Err(too_large_file());
    }
    let parts = text.matches('<').count();
    let entities = Entities::of(text)?;
    // Each place that names an entity can bring in the longest one, with all that are inside of it.
    let named = entities.copies.saturating_mul(text.matches('&').count());
    let letters = entities.longest.saturating_mul(named);
    let prefixes = entities.prefixes.saturating_mul(named);
    let mut different = HashSet::new();
    let mut count = 0;
    // One more than allowed is enough.
    for name in text.split("xmlns:").skip(1).take(MOST_PREFIXES + 1) {
        let end = name.find(|c: char| c.is_whitespace() || c == '=');
        different.insert(&name[..end.unwrap_or(name.len())]);
        count += 1;
    }
    let different = prefixes.saturating_add(different.len());
    let prefixes = prefixes.saturating_add(count);
    let formats = entities.formats.saturating_mul(named);
    let formats = formats.saturating_add(text.matches("xmlns").count());
    let pairs = entities.pairs.saturating_mul(named);
    let pairs = pairs.saturating_add(pairs_of_attributes(text));
    let names = parts + text.matches(':').count();
    if parts > MOST_PARTS
        || letters > MOST_LETTERS_OF_ENTITIES
        || prefixes > MOST_PREFIXES
        || different.saturating_mul(formats) > MOST_COPIES
        || prefixes.saturating_mul(names) > MOST_COMPARISONS
        || pairs > MOST_COMPARISONS
    {
        return Err(too_long(None));
    }
    Ok(())
}

/// What the entities of a file can bring in.
struct Entities {
    longest: usize,
    /// How many others can be inside of one, with those inside of these.
    copies: usize,
    prefixes: usize,
    /// The prefixes, and the formats without a prefix.
    formats: usize,
    pairs: usize,
}

impl Entities {
    fn of(text: &str) -> Result<Self> {
        let mut all = Self {
            longest: 0,
            copies: 1,
            prefixes: 0,
            formats: 0,
            pairs: 0,
        };
        for (index, (at, sign)) in text.match_indices("<!ENTITY").enumerate() {
            if index == MOST_ENTITIES {
                return Err(too_long(None));
            }
            let rest = &text[at + sign.len()..];
            let Some(start) = rest.find(['"', '\'']) else {
                break;
            };
            let (quote, value) = rest[start..].split_at(1);
            let value = value.split(quote).next().unwrap_or_default();
            all.longest = all.longest.max(value.len());
            all.copies = all.copies.saturating_mul(1 + value.matches('&').count());
            all.prefixes += value.matches("xmlns:").count();
            all.formats += value.matches("xmlns").count();
            all.pairs += pairs_of_attributes(value);
        }
        Ok(all)
    }
}

/// How often the reader compares an attribute with another one of the same element. A long name counts
/// more.
fn pairs_of_attributes(text: &str) -> usize {
    // A value cannot have the sign `<`, so each part here has at most one element.
    let tags = text.split('<').skip(1);
    let tags = tags.filter(|tag| !tag.starts_with(['/', '!', '?']));
    let pairs = tags.map(|tag| {
        let mut quote = None;
        let (mut count, mut letters) = (0_usize, 0);
        for byte in tag.bytes() {
            match (quote, byte) {
                (Some(end), byte) if byte == end => (quote, count) = (None, count + 1),
                (None, b'"' | b'\'') => quote = Some(byte),
                (None, b'>') => break,
                (None, _) => letters += 1,
                _ => {}
            }
        }
        count * count / 2 + count * letters / 16
    });
    pairs.fold(0, usize::saturating_add)
}
