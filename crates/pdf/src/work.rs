//! Runs the work on a document, and ends it when the caller wants that or a limit is passed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::Builder;
use std::time::Duration;

use hayro::hayro_syntax::limits::{Ended, Exceeded, watch};
use uturis_base::{Error, LimitKind, Result, Stop};

/// Forms, patterns and masks can be inside of each other, and each level takes some of the stack.
const STACK_SIZE: usize = 16 << 20;
/// How often the caller's thread looks for a stop.
const PAUSE: Duration = Duration::from_millis(12);

/// Runs `work` in a thread of its own, which has a large stack. The caller's thread waits for it
/// and looks for a stop, because the decoders know only a flag and no deadline.
pub(crate) fn run<T: Send>(stop: &Stop, work: impl FnOnce() -> T + Send) -> Result<T> {
    stop.check()?;
    let flag = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let (finished, wait) = mpsc::channel::<()>();
        let watched = &flag;
        let worker = Builder::new()
            .name("uturis-pdf".to_owned())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, move || {
                let result = watch(watched, work);
                drop(finished);
                result
            })
            .map_err(|_| Error::not_supported("a PDF, because no thread could be started"))?;
        while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(PAUSE) {
            if stop.is_stopped() {
                flag.store(true, Ordering::Relaxed);
                break;
            }
        }
        let result = worker.join().unwrap_or(Err(Ended::Panicked));
        // A decoder that was stopped fails like one with bad data, and the rest of the page can be
        // complete. So the flag counts, and not the result.
        if flag.load(Ordering::Relaxed) {
            stop.check()?;
        }
        result.map_err(|ended| match ended {
            Ended::Limit(limit) => passed(limit),
            Ended::Stopped | Ended::Panicked => {
                Error::damaged("the PDF has something that the renderer cannot handle")
            }
        })
    })
}

fn passed(limit: Exceeded) -> Error {
    let (kind, most) = match limit {
        Exceeded::Bytes(bytes) => (LimitKind::WorkBytes, bytes as u64),
        Exceeded::Objects(objects) => (LimitKind::Objects, objects as u64),
        Exceeded::Time(time) => (LimitKind::WorkTime, time.as_millis() as u64),
    };
    Error::Limit {
        kind,
        most,
        needed: None,
    }
}
