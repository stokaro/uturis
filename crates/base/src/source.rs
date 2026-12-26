use std::io::{self, BufRead, Read, Seek, SeekFrom};

use crate::{Error, Result, Stop};

trait Input: Read + Seek {}

impl<R: Read + Seek> Input for R {}

/// Stands between a source and a decoder of another library, and remembers what such a decoder does
/// not tell.
///
/// A decoder turns each `io::Error` into an error of its own: that of a source that fails, that of
/// a file that ends too early, and that of a stop. After it, [`Source::settle`] says which one it
/// was:
///
/// ```
/// use std::io::{Cursor, Read};
/// use uturis_base::{Error, Result, Source, Stop};
///
/// /// A decoder that knows only one kind of error.
/// fn decode(mut input: impl Read) -> std::result::Result<[u8; 4], String> {
///     let mut number = [0; 4];
///     input.read_exact(&mut number).map_err(|_| "a wrong number".to_owned())?;
///     Ok(number)
/// }
///
/// fn read(file: &[u8]) -> Result<[u8; 4]> {
///     let stop = Stop::new();
///     let mut source = Source::new(Cursor::new(file), &stop);
///     let number = decode(&mut source).map_err(Error::damaged);
///     source.settle(number)
/// }
///
/// assert_eq!(read(b"1234").unwrap(), *b"1234");
/// assert!(matches!(read(b"12"), Err(Error::EndMissing)));
/// ```
///
/// # What it cannot tell
///
/// The end is missing if a decoder asked for a number of bytes with `read_exact`, and the file has
/// fewer. A decoder that only finds the end proves nothing: many read a whole file first, and then
/// find a wrong checksum. So these cases are [`Error::Damaged`], although the end can be missing:
///
/// - The decoder uses `read` or `fill_buf` alone, or has a buffer of its own around the source. If
///   its error says that the data ends too early, give [`Error::EndMissing`] to [`Source::settle`].
/// - The decoder finds a mistake before it comes to the end.
///
/// And a complete file with a wrong length inside leads a decoder behind the end. This looks like a
/// missing end. A reader that knows how its format ends has to look there.
///
/// # How it reads
///
/// It reads blocks of 128 KB and keeps one of them, so a decoder can go back by a few bytes without
/// another read. A decoder gets 4 KB at a time, with a look for a stop before each. After an error
/// it reads nothing more.
pub struct Source<'a> {
    input: Box<dyn Input + 'a>,
    stop: &'a Stop,
    /// The place of the input itself, if it is known.
    input_at: Option<u64>,
    buffer: Vec<u8>,
    /// The place of the buffer in the file.
    start: u64,
    /// The next byte in the buffer.
    next: usize,
    /// The end of the bytes in the buffer that a decoder may have before the next look for a stop.
    open: usize,
    failure: Option<io::Error>,
    has_failed: bool,
    is_stopped: bool,
    /// A decoder asked for a number of bytes, and there were fewer.
    was_too_short: bool,
}

impl<'a> Source<'a> {
    /// One read of the input. An archive checks each block that it gives, so small ones are slow.
    const BLOCK: usize = 128 * 1024;
    /// A small part of a file can become a thousand times as many pixels.
    const STEP: usize = 4 * 1024;

    /// The file begins at the place 0 of the input. To keep the input, give a `&mut` of it.
    pub fn new(input: impl Read + Seek + 'a, stop: &'a Stop) -> Self {
        Self {
            input: Box::new(input),
            stop,
            input_at: None,
            buffer: Vec::new(),
            start: 0,
            next: 0,
            open: 0,
            failure: None,
            has_failed: false,
            is_stopped: false,
            was_too_short: false,
        }
    }

    /// The stop that ends the reads.
    #[must_use]
    pub fn stop(&self) -> &'a Stop {
        self.stop
    }

    /// Lets the next decoder begin at the start of the file.
    pub fn restart(&mut self) -> &mut Self {
        self.go_to(0);
        self
    }

    /// Reads the first `count` bytes of the file, or fewer if it is shorter.
    ///
    /// # Errors
    ///
    /// [`Error::Read`], or that of a stop.
    pub fn head(&mut self, count: usize) -> Result<Vec<u8>> {
        let mut head = Vec::new();
        let read = self
            .restart()
            .take(count as u64)
            .read_to_end(&mut head)
            .map(|_| head);
        self.settle_io(read)
    }

    /// Puts the real reason into the result of a decoder that read from this source.
    ///
    /// It counts also if the decoder was content, because some go on after a failed read. A result
    /// that is damaged becomes [`Error::EndMissing`] if a `read_exact` got too few bytes.
    ///
    /// # Errors
    ///
    /// That of a stop, then [`Error::Read`] with the first error of the source, then the one of the
    /// decoder.
    pub fn settle<T>(&mut self, result: Result<T>) -> Result<T> {
        let was_too_short = std::mem::take(&mut self.was_too_short);
        if self.is_stopped {
            self.stop.check()?;
        }
        if let Some(error) = self.failure.take() {
            return Err(Error::Read(error));
        }
        match result {
            Err(Error::Damaged { .. }) if was_too_short => Err(Error::EndMissing),
            result => result,
        }
    }

    /// [`Source::settle`] for code that reads from this source by itself. An `io::Error` that is
    /// not one of the source means that the file ends too early, or leads to an impossible place.
    ///
    /// # Errors
    ///
    /// Those of [`Source::settle`].
    pub fn settle_io<T>(&mut self, result: io::Result<T>) -> Result<T> {
        self.settle(result.map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => Error::EndMissing,
            _ => Error::damaged("it leads to a place that is not in the file"),
        }))
    }

    fn position(&self) -> u64 {
        self.start.saturating_add(self.next as u64)
    }

    /// Keeps the buffer if the place is in it.
    fn go_to(&mut self, place: u64) {
        match place.checked_sub(self.start) {
            Some(next) if next <= self.buffer.len() as u64 => self.next = next as usize,
            _ => {
                self.buffer.clear();
                (self.start, self.next, self.open) = (place, 0, 0);
            }
        }
    }

    fn fill(&mut self) -> io::Result<()> {
        if self.is_stopped || self.stop.is_stopped() {
            self.is_stopped = true;
            return Err(io::Error::other("the work was stopped"));
        }
        if self.has_failed {
            return Err(io::Error::other("the source failed before"));
        }
        if self.next >= self.buffer.len() {
            let place = self.position();
            self.buffer.clear();
            (self.start, self.next, self.open) = (place, 0, 0);
            if let Err(error) = self.read_block(place) {
                self.buffer.clear();
                return Err(self.fail(error));
            }
        }
        self.open = self.buffer.len().min(self.next + Self::STEP);
        Ok(())
    }

    fn read_block(&mut self, place: u64) -> io::Result<()> {
        if self.input_at != Some(place) {
            self.input_at = None;
            self.input.seek(SeekFrom::Start(place))?;
        }
        self.buffer.resize(Self::BLOCK, 0);
        let count = loop {
            match self.input.read(&mut self.buffer) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => break result?,
            }
        };
        self.buffer.truncate(count);
        self.input_at = place.checked_add(count as u64);
        Ok(())
    }

    /// Keeps the error, and gives another one for the decoder.
    fn fail(&mut self, error: io::Error) -> io::Error {
        self.has_failed = true;
        self.failure = Some(error);
        io::Error::other("the source failed")
    }
}

impl Read for Source<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let ready = self.fill_buf()?;
        let count = ready.len().min(bytes.len());
        bytes[..count].copy_from_slice(&ready[..count]);
        self.consume(count);
        Ok(count)
    }

    fn read_exact(&mut self, mut bytes: &mut [u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let count = self.read(bytes)?;
            if count == 0 {
                self.was_too_short = true;
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            bytes = &mut bytes[count..];
        }
        Ok(())
    }
}

impl BufRead for Source<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.next >= self.open {
            self.fill()?;
        }
        Ok(&self.buffer[self.next..self.open])
    }

    fn consume(&mut self, count: usize) {
        self.next = (self.next + count).min(self.open);
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let place = match to {
            SeekFrom::Start(place) => Some(place),
            SeekFrom::Current(by) => self.position().checked_add_signed(by),
            SeekFrom::End(by) => {
                if self.has_failed {
                    return Err(io::Error::other("the source failed before"));
                }
                self.input_at = None;
                match self.input.seek(SeekFrom::End(0)) {
                    Ok(end) => end.checked_add_signed(by),
                    Err(error) => return Err(self.fail(error)),
                }
            }
        };
        let place = place.ok_or(io::ErrorKind::InvalidInput)?;
        self.go_to(place);
        Ok(place)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.position())
    }
}
