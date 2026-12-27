use crate::{Error, OUT_OF_MEMORY};
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, kill_process_group, test_kill_process_group, waitid,
};
use std::{
    io,
    os::unix::process::ExitStatusExt,
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};
pub(crate) const MOST_MESSAGES: u64 = 64 << 10;
const LONGEST_END: Duration = Duration::from_secs(10);
/// What one process may use, in bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub memory: u64,
    /// For each file that it writes.
    pub file: u64,
}
pub(crate) fn ended_by_system(
    status: ExitStatus,
    name: &str,
    bounds: Bounds,
    messages: &str,
    started: Instant,
) -> Error {
    let program = name.into();
    let stopped = |program, reason| Error::Stopped { program, reason };
    let megabytes = bounds.memory >> 20;
    let signal = status.signal().unwrap_or(0);
    match Signal::from_named_raw(signal) {
        Some(Signal::XCPU) => Error::TookTooLong {
            program,
            seconds: started.elapsed().as_secs(),
            worked: Some(started.elapsed().as_secs()),
            was_idle: false,
        },
        Some(Signal::XFSZ) => {
            let most = bounds.file;
            stopped(
                program,
                format!("it wrote more than {most} bytes into a file"),
            )
        }
        Some(Signal::KILL) => Error::Killed { program },
        _ if is_out_of_memory(messages) => Error::OutOfMemory { program, megabytes },
        _ => stopped(
            program,
            format!(
                "signal {signal}, for example because it needed more than its limit of \
                 {megabytes} MB of memory"
            ),
        ),
    }
}

/// What a program says before it ends itself: Depaper, the standard library of
/// Rust, and the one of C++.
fn is_out_of_memory(messages: &str) -> bool {
    let signs = [OUT_OF_MEMORY, "memory allocation of", "std::bad_alloc"];
    signs.iter().any(|sign| messages.contains(sign))
}

/// Ends the process and its group when it goes out of scope.
#[derive(Debug)]
pub(crate) struct Running {
    pub child: Child,
    leads_group: bool,
    /// `finish` was successful. The numbers of the process and of its group can
    /// belong to others since then.
    pub is_finished: bool,
}

impl Running {
    pub fn new(child: Child, leads_group: bool) -> Self {
        Self {
            child,
            leads_group,
            is_finished: false,
        }
    }

    /// Looks for the end without a removal from the table of processes. The
    /// number of the group stays valid until then.
    pub fn has_ended(&self) -> io::Result<bool> {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        loop {
            match waitid(WaitId::Pid(Pid::from_child(&self.child)), options) {
                Ok(status) => return Ok(status.is_some()),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub fn finish(&mut self) -> io::Result<ExitStatus> {
        self.end_group();
        let status = self.child.wait()?;
        self.is_finished = true;
        self.wait_for_group();
        Ok(status)
    }

    fn end_group(&self) {
        if self.leads_group {
            // It fails only when nothing is left of the group.
            let _ = kill_process_group(Pid::from_child(&self.child), Signal::KILL);
        }
    }

    /// Waits until the programs that the process started are gone too. A killed
    /// one finishes its system call first, and that can create a file. Then the
    /// private folder could not be removed, with parts of the document in it.
    fn wait_for_group(&self) {
        let group = Pid::from_child(&self.child);
        let start = Instant::now();
        while self.leads_group
            && test_kill_process_group(group).is_ok()
            && start.elapsed() < LONGEST_END
        {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.is_finished {
            return;
        }
        // The process itself can be dead already, and the others in its group
        // still run. The number of the group is valid until the wait.
        self.end_group();
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.wait_for_group();
    }
}

/// A text of a program or of a file for one line of the log: short, and without
/// signs that would change how the log looks.
pub fn plain(text: &str) -> String {
    const LONGEST: usize = 200;
    let is_shown = |sign: char| {
        !sign.is_control() && !matches!(sign, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let text = text.trim();
    let mut short: String = text
        .chars()
        .map(|sign| if is_shown(sign) { sign } else { '\u{fffd}' })
        .take(LONGEST)
        .collect();
    if text.chars().nth(LONGEST).is_some() {
        short.push_str("...");
    }
    short
}
