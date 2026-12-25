//! The end of the engine. On the way out it talks to Explorer, to the browser
//! processes and to the graphics driver, and none of them may keep it alive.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};

/// Longer than any step needs, also on a slow computer.
const STEP_LIMIT: Duration = Duration::from_secs(8);

/// Writes how long each step took to the log, and ends the process when one
/// does not come back.
pub struct Steps {
    done: Sender<()>,
    since: Instant,
}

impl Steps {
    pub fn begin() -> Self {
        let (done, next) = mpsc::channel();
        let guard = move || loop {
            match next.recv_timeout(STEP_LIMIT) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => {
                    log::error!("exit: the step after this line does not end, stopping here");
                    end(1);
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        if let Err(e) = std::thread::Builder::new().name("quit guard".into()).spawn(guard) {
            log::warn!("exit: nothing watches the time: {e}");
        }
        log::info!("exit");
        Self { done, since: Instant::now() }
    }

    pub fn done(&mut self, what: &str) {
        log::info!("exit: {what}, {} ms", self.since.elapsed().as_millis());
        self.since = Instant::now();
        let _ = self.done.send(());
    }
}

/// Run something that needs COM and waits for other programs, but give up after
/// `limit`.
/// The windows of this thread keep answering, because it may wait for them too.
pub fn within<T: Send + 'static>(limit: Duration, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let run = move || {
        // SAFETY: a thread of its own, so nothing else decided about COM here.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let _ = tx.send(work());
        if com {
            unsafe { CoUninitialize() };
        }
    };
    std::thread::Builder::new().name("quit".into()).spawn(run).ok()?;
    let until = Instant::now() + limit;
    loop {
        // SAFETY: plain message loop of the thread that owns the windows.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(result) => return Some(result),
            Err(RecvTimeoutError::Timeout) if Instant::now() < until => {}
            Err(_) => return None,
        }
    }
}

/// End the process now. A normal exit first runs the closing code of every
/// driver and codec in it, while their threads are already gone.
pub fn end(code: u32) -> ! {
    log::logger().flush();
    // SAFETY: nothing runs after this, and everything worth keeping is on disk.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::exit(code as i32)
}
