//! The elements of the new file.
//!
//! Nothing gets into them without a payment, and each kind of value has a type. So `weight.rs` has to
//! name all of them, and a new one cannot be forgotten there.

use uturis_base::Result;

use super::work::Work;

/// The bytes of an element, here and in the text of the new file.
const ELEMENT: usize = 200;
/// The same for a value with its name, without its letters.
const VALUE: usize = 40;

/// The value of an attribute or of a property.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Numbers, words and colors. The library reads nothing else in it.
    Text(String),
    /// `url(#…)` of other elements, each with the text behind it. A filter can have several, and a
    /// text before the first one.
    Links {
        before: String,
        links: Vec<(usize, String)>,
    },
    /// `#…` of an `href`.
    Address(usize),
    /// `context-fill` or `context-stroke`: the paint of the element that shows this one, for
    /// example of the line with a marker.
    Context(&'static str),
}

impl Value {
    pub fn letters(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Links { before, links } => {
                let texts = links.iter().map(|(_, text)| text.len() + VALUE);
                before.len() + texts.sum::<usize>()
            }
            Self::Address(_) | Self::Context(_) => 0,
        }
    }

    /// The elements that it refers to.
    pub fn targets(&self) -> impl Iterator<Item = usize> {
        let (links, address) = match self {
            Self::Links { links, .. } => (links.as_slice(), None),
            Self::Address(target) => (&[][..], Some(*target)),
            Self::Text(_) | Self::Context(_) => (&[][..], None),
        };
        links.iter().map(|(target, _)| *target).chain(address)
    }

    /// As the new file has it.
    pub fn to_text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Links { before, links } => {
                let mut text = before.clone();
                for (target, after) in links {
                    text += &format!("url(#{}){after}", name_of(*target));
                }
                text
            }
            Self::Address(target) => format!("#{}", name_of(*target)),
            Self::Context(word) => (*word).to_owned(),
        }
    }
}

/// The names of the new file. No other can be one of them.
pub fn name_of(index: usize) -> String {
    format!("n{index}")
}

/// An attribute, or a property.
#[derive(Debug)]
pub struct Entry {
    pub name: &'static str,
    pub value: Value,
    /// The library takes a few properties only from a `style`.
    pub is_style: bool,
}

/// An element of the new file.
#[derive(Debug)]
pub struct New {
    name: &'static str,
    parent: Option<usize>,
    entries: Vec<Entry>,
    children: Vec<Child>,
    picture: Option<usize>,
}

#[derive(Debug)]
pub enum Child {
    Element(usize),
    Text(String),
}

impl New {
    pub fn start(name: &'static str, parent: Option<usize>, work: &mut Work) -> Result<Self> {
        work.keep(ELEMENT)?;
        Ok(Self {
            name,
            parent,
            entries: Vec::new(),
            children: Vec::new(),
            picture: None,
        })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn parent(&self) -> Option<usize> {
        self.parent
    }

    /// The new value takes the place of an earlier one with this name.
    pub fn set(&mut self, name: &'static str, value: Value, work: &mut Work) -> Result<()> {
        self.put(name, value, false, work)
    }

    /// The same for a property that the library takes only from a `style`.
    pub fn set_style(&mut self, name: &'static str, value: Value, work: &mut Work) -> Result<()> {
        self.put(name, value, true, work)
    }

    /// The same for a text.
    pub fn set_text(&mut self, name: &'static str, value: &str, work: &mut Work) -> Result<()> {
        self.set(name, Value::Text(value.to_owned()), work)
    }

    fn put(
        &mut self,
        name: &'static str,
        value: Value,
        is_style: bool,
        work: &mut Work,
    ) -> Result<()> {
        work.keep(VALUE + self.entries.len() + value.letters())?;
        self.entries.retain(|entry| entry.name != name);
        self.entries.push(Entry {
            name,
            value,
            is_style,
        });
        Ok(())
    }

    /// Text after the last child. Two texts beside each other become one.
    pub fn add_text(&mut self, text: &str, work: &mut Work) -> Result<()> {
        work.keep(VALUE + text.len())?;
        match self.children.last_mut() {
            Some(Child::Text(before)) => before.push_str(text),
            _ => self.children.push(Child::Text(text.to_owned())),
        }
        Ok(())
    }

    pub fn add_child(&mut self, child: usize, work: &mut Work) -> Result<()> {
        work.keep(VALUE)?;
        self.children.push(Child::Element(child));
        Ok(())
    }

    /// The number of the picture that this element shows.
    pub fn show_picture(&mut self, picture: usize) {
        self.picture = Some(picture);
    }

    pub fn picture(&self) -> Option<usize> {
        self.picture
    }

    /// All attributes and properties.
    pub fn entries(&self, work: &mut Work) -> Result<&[Entry]> {
        let links = self
            .entries
            .iter()
            .map(|entry| entry.value.targets().count());
        work.pay(5 + self.entries.len() + links.sum::<usize>())?;
        Ok(&self.entries)
    }

    pub fn value(&self, name: &str, work: &mut Work) -> Result<Option<&Value>> {
        let mut entries = self.entries(work)?.iter();
        let entry = entries.find(|entry| entry.name == name);
        Ok(entry.map(|entry| &entry.value))
    }

    pub fn has(&self, name: &str, text: &str, work: &mut Work) -> Result<bool> {
        let value = self.value(name, work)?;
        Ok(matches!(value, Some(Value::Text(value)) if value == text))
    }

    pub fn children(&self, work: &mut Work) -> Result<&[Child]> {
        work.pay(5 + self.children.len())?;
        Ok(&self.children)
    }

    /// The elements that this one refers to.
    pub fn targets(&self, work: &mut Work) -> Result<Vec<usize>> {
        let entries = self.entries(work)?.iter();
        Ok(entries.flat_map(|entry| entry.value.targets()).collect())
    }

    /// Removes each reference to another element.
    pub fn forget(&mut self, target: usize) {
        for entry in &mut self.entries {
            // Without a color, a form would be black.
            if matches!(entry.name, "fill" | "stroke")
                && entry.value.targets().any(|it| it == target)
            {
                entry.value = Value::Text("none".into());
            }
        }
        self.entries
            .retain(|entry| entry.value.targets().all(|it| it != target));
    }
}
