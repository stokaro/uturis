//! The job is attached before the first question. Blocking pipe I/O lives
//! on one thread so the caller can still end the job on a timeout.
use crate::{CHILD_PROCESS, Error, Limits, Result};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

fn send(pipe: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    pipe.write_all(&(bytes.len() as u64).to_le_bytes())?;
    pipe.write_all(bytes)?;
    pipe.flush()
}

fn receive(pipe: &mut impl Read, most: u64) -> io::Result<Vec<u8>> {
    let mut header = [0; 8];
    pipe.read_exact(&mut header)?;
    let length = u64::from_le_bytes(header);
    if length > most {
        return Err(io::Error::other("message too large"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length as usize)
        .map_err(io::Error::other)?;
    bytes.resize(length as usize, 0);
    pipe.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub struct Worker {
    job: Option<job_limits::Guard>,
    child: Child,
    input: Sender<Vec<u8>>,
    output: Receiver<io::Result<Vec<u8>>>,
    name: &'static str,
    wait: Duration,
}

impl Worker {
    pub fn start(task: &str, name: &'static str, limits: Limits) -> Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args([CHILD_PROCESS, task])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let (mut child, job) = job_limits::Limits::new()
            .process_memory(limits.memory)
            .spawn(&mut command)?;
        let mut writer = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("missing input"))?;
        let mut reader = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing output"))?;
        let (input, requests) = channel::<Vec<u8>>();
        let (answers, output) = channel();
        std::thread::Builder::new().spawn(move || {
            for request in requests {
                let result =
                    send(&mut writer, &request).and_then(|_| receive(&mut reader, 128 << 20));
                let failed = result.is_err();
                if answers.send(result).is_err() || failed {
                    break;
                }
            }
        })?;
        let wait = limits.wait.min(Duration::from_secs(limits.seconds));
        Ok(Self {
            job: Some(job),
            child,
            input,
            output,
            name,
            wait,
        })
    }
    pub fn ask(&mut self, question: &[u8]) -> Result<Vec<u8>> {
        self.ask_until(question, || false)
    }
    pub fn ask_until(&mut self, question: &[u8], stopped: impl Fn() -> bool) -> Result<Vec<u8>> {
        let start = Instant::now();
        if self.job.is_none() || self.input.send(question.to_vec()).is_err() {
            self.end();
            return Err(io::Error::other("worker ended").into());
        }
        let result = loop {
            if stopped() {
                break Err(Error::Canceled);
            }
            let left = self.wait.saturating_sub(start.elapsed());
            if left.is_zero() {
                break Err(Error::TookTooLong {
                    program: self.name.into(),
                    seconds: self.wait.as_secs(),
                    worked: None,
                    was_idle: false,
                });
            }
            match self
                .output
                .recv_timeout(left.min(Duration::from_millis(20)))
            {
                Ok(value) => break value.map_err(Error::from),
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(io::Error::other("worker ended").into());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        if result.is_err() {
            self.end();
        }
        result
    }
    fn end(&mut self) {
        if self.job.take().is_some() {
            let _ = self.child.wait();
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.end();
    }
}

pub fn work(
    _: impl IntoIterator<Item = OsString>,
    mut answer: impl FnMut(Vec<u8>) -> Vec<u8>,
) -> ExitCode {
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    loop {
        match receive(&mut input, usize::MAX as u64) {
            Ok(bytes) => {
                if send(&mut output, &answer(bytes)).is_err() {
                    return ExitCode::FAILURE;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return ExitCode::SUCCESS,
            Err(_) => return ExitCode::FAILURE,
        }
    }
}

pub fn work_with_stack(
    _: impl IntoIterator<Item = OsString>,
    stack: usize,
    answer: impl FnMut(Vec<u8>) -> Vec<u8> + Send,
) -> ExitCode {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(stack)
            .spawn_scoped(scope, || work([], answer))
            .ok()
            .and_then(|t| t.join().ok())
            .unwrap_or(ExitCode::FAILURE)
    })
}
