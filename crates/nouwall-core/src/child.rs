//! Work in another process that can be ended: what cannot be stopped any other
//! way, may use up the memory or may crash.
//!
//! The process gets one message on stdin and answers with one on stdout.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Longest message, in both directions.
const MAX_MESSAGE: u64 = 64 << 20;
/// How often to look whether the work is still wanted.
const POLL: Duration = Duration::from_millis(50);
/// An answer may still be on its way after its process ended.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// Nobody wants the answer any more.
    Cancelled,
    TooLong,
    /// It could not start, or stopped without an answer.
    Failed(String),
}

/// When to give up.
#[derive(Clone, Copy)]
pub struct Until<'a> {
    pub time: Instant,
    pub cancelled: &'a AtomicBool,
}

impl Until<'_> {
    fn passed(&self) -> Option<Ended> {
        if self.cancelled.load(Ordering::Relaxed) {
            Some(Ended::Cancelled)
        } else {
            (Instant::now() >= self.time).then_some(Ended::TooLong)
        }
    }
}

/// Send a message: its length, so the reader knows that it is complete.
pub fn send(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    to.write_all(&(message.len() as u64).to_le_bytes())?;
    to.write_all(message)?;
    to.flush()
}

pub fn receive(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 8];
    from.read_exact(&mut length)?;
    let length = u64::from_le_bytes(length);
    if length > MAX_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = Vec::new();
    from.take(length).read_to_end(&mut message)?;
    if message.len() as u64 == length { Ok(message) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
}

/// Give `message` to a new process and wait for its answer. The process is gone
/// when this returns. What `contain` returns is kept until then.
pub fn ask<G>(mut command: Command, message: Vec<u8>, until: Until, contain: impl FnOnce(&Child) -> G) -> Result<Vec<u8>, Ended> {
    let failed = |e: io::Error| Ended::Failed(e.to_string());
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(failed)?;
    let _contained = contain(&child);
    let answer = talk(&mut child, message, until);
    // An error here means that it ended by itself.
    let _ = child.kill();
    let _ = child.wait();
    answer
}

fn talk(child: &mut Child, message: Vec<u8>, until: Until) -> Result<Vec<u8>, Ended> {
    let failed = |e: io::Error| Ended::Failed(e.to_string());
    let (Some(mut to), Some(mut from)) = (child.stdin.take(), child.stdout.take()) else { return Err(Ended::Failed("no pipe".into())) };
    let (tx, rx) = channel();
    // Both can block for as long as the process likes.
    let talk = move || {
        let answer = send(&mut to, &message).and_then(|()| {
            drop(to);
            receive(&mut from)
        });
        let _ = tx.send(answer);
    };
    std::thread::Builder::new().name("child process".into()).spawn(talk).map_err(failed)?;
    loop {
        match rx.recv_timeout(POLL) {
            Ok(answer) => return answer.map_err(failed),
            Err(RecvTimeoutError::Disconnected) => return Err(Ended::Failed("no answer".into())),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if let Some(why) = until.passed() {
            return Err(why);
        }
        if let Ok(Some(status)) = child.try_wait() {
            let answer = rx.recv_timeout(LAST_WORDS).ok().and_then(Result::ok);
            return answer.ok_or_else(|| Ended::Failed(status.to_string()));
        }
    }
}

/// Lets one thread do some work while others wait that want the same.
#[derive(Default)]
pub struct Turns {
    busy: Mutex<Option<HashSet<String>>>,
    done: Condvar,
}

/// The work belongs to the holder until this is dropped.
pub struct Turn<'a> {
    turns: &'a Turns,
    key: String,
}

impl Turns {
    pub const fn new() -> Self {
        Self { busy: Mutex::new(None), done: Condvar::new() }
    }

    pub fn take(&self, key: &str, until: Until) -> Result<Turn<'_>, Ended> {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        while !busy.get_or_insert_default().insert(key.to_string()) {
            if let Some(why) = until.passed() {
                return Err(why);
            }
            busy = self.done.wait_timeout(busy, POLL).unwrap_or_else(PoisonError::into_inner).0;
        }
        Ok(Turn { turns: self, key: key.to_string() })
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if let Some(busy) = self.turns.busy.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            busy.remove(&self.key);
        }
        self.turns.done.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static NO: AtomicBool = AtomicBool::new(false);

    fn within(time: Duration) -> Until<'static> {
        Until { time: Instant::now() + time, cancelled: &NO }
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[cfg(unix)]
    #[test]
    fn the_answer_comes_back() {
        // The same bytes back are a message again. Like the compiler, this reads
        // all of it first.
        let long = vec![7; 300_000];
        let got = ask(sh("f=$(mktemp) && cat > $f && cat $f && rm $f"), long.clone(), within(Duration::from_secs(20)), |_| ());
        assert!(got.as_ref() == Ok(&long), "{:?}", got.map(|b| b.len()));
    }

    #[cfg(unix)]
    #[test]
    fn a_process_that_does_not_answer_is_ended() {
        let started = Instant::now();
        let mut id = 0;
        // It does not read either, and the message is longer than a pipe holds.
        let none = ask(sh("exec sleep 60"), vec![0; 1 << 20], within(Duration::from_millis(200)), |c| id = c.id());
        assert_eq!(none, Err(Ended::TooLong));
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(!std::path::Path::new(&format!("/proc/{id}")).exists());
    }

    #[cfg(unix)]
    #[test]
    fn work_nobody_wants_is_ended() {
        let stop = AtomicBool::new(false);
        let until = Until { time: Instant::now() + Duration::from_secs(60), cancelled: &stop };
        std::thread::scope(|s| {
            let asked = s.spawn(|| ask(sh("exec sleep 60"), Vec::new(), until, |_| ()));
            stop.store(true, Ordering::Relaxed);
            assert_eq!(asked.join().unwrap(), Err(Ended::Cancelled));
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_crash_is_not_an_answer() {
        for script in ["exit 3", "kill -9 $$", "printf 12", "head -c 20", "printf '\\377\\377\\377\\377\\377\\377\\377\\377'"] {
            let got = ask(sh(script), vec![1; 100], within(Duration::from_secs(20)), |_| ());
            assert!(matches!(got, Err(Ended::Failed(_))), "{script}: {got:?}");
        }
        assert!(matches!(ask(Command::new("/no/such/program"), Vec::new(), within(Duration::from_secs(1)), |_| ()), Err(Ended::Failed(_))));
    }

    #[test]
    fn the_same_work_is_done_by_one_at_a_time() {
        let turns = Turns::new();
        let first = turns.take("a", within(Duration::ZERO)).ok().unwrap();
        assert!(turns.take("b", within(Duration::ZERO)).is_ok());
        assert_eq!(turns.take("a", within(Duration::from_millis(1))).err(), Some(Ended::TooLong));
        std::thread::scope(|s| {
            let second = s.spawn(|| turns.take("a", within(Duration::from_secs(60))).is_ok());
            drop(first);
            assert!(second.join().unwrap());
        });
        assert!(turns.take("a", within(Duration::ZERO)).is_ok());
    }
}
