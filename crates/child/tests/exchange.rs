//! An application dispatches its worker before starting threads.
fn main() -> std::process::ExitCode {
    use std::{process::ExitCode, time::Duration};
    use uturis_child::{CHILD_PROCESS, Error, Limits, Worker, work};
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|s| s == CHILD_PROCESS) {
        assert_eq!(args.next().unwrap(), "read");
        return work(args, |mut question| {
            assert!(std::env::var_os("PATH").is_none());
            if question.is_empty() {
                std::thread::sleep(Duration::from_secs(30));
            }
            question.reverse();
            question
        });
    }
    let limits = Limits {
        memory: 256 << 20,
        seconds: 2,
        wait: Duration::from_secs(2),
    };
    let mut worker = Worker::start("read", "reader", limits).unwrap();
    assert_eq!(worker.ask(b"abc").unwrap(), b"cba");
    assert_eq!(worker.ask(&vec![7; 200_000]).unwrap(), vec![7; 200_000]);
    assert!(matches!(worker.ask(&[]), Err(Error::TookTooLong { .. })));
    assert!(worker.ask(b"next").is_err());
    let mut worker = Worker::start("read", "reader", limits).unwrap();
    let start = std::time::Instant::now();
    assert_eq!(
        worker.ask_until(&[], || start.elapsed() >= Duration::from_millis(50)),
        Err(Error::Canceled)
    );
    assert!(worker.ask(b"next").is_err());
    ExitCode::SUCCESS
}
