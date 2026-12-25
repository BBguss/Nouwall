//! Has wallpaper shaders compiled by a second nouwall process. The compilers can
//! take very long, use up the memory or crash, and only a process can be ended.
//! The result is kept on disk, so a wallpaper compiles once.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nouwall_core::cache::{content_key, DiskCache};
use nouwall_core::child::{self, Ended, Turns, Until};
use nouwall_core::shader_job::{from_bytes, request, to_bytes, Answer};
use nouwall_core::shader_source::FullShader;
use nouwall_core::{tr, ShaderError};
use windows::core::{Owned, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

use crate::paths;
use crate::util::spawn_worker;

/// First argument of the process that compiles, see `hlsl::serve`.
pub const ARGUMENT: &str = "--compile-shader";
/// How long a shader may take. Big ones really need a minute.
const LIMIT: Duration = Duration::from_secs(120);
const MEMORY_LIMIT: usize = 2 << 30;

/// The same shader on two monitors compiles once.
static TURNS: Turns = Turns::new();

/// A shader on its way. Dropping this ends the work.
pub struct Job(Arc<AtomicBool>);

impl Drop for Job {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// `done` gets the answer on another thread, unless the job was dropped.
pub fn start(shader: FullShader, done: impl FnOnce(Answer) + Send + 'static) -> Result<Job, String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let job = Job(cancelled.clone());
    let work = move || {
        if let Some(answer) = compile(&shader, Until { time: Instant::now() + LIMIT, cancelled: &cancelled }) {
            done(answer);
        }
    };
    spawn_worker("shader compiler", work).map_err(|e| e.to_string())?;
    Ok(job)
}

pub(super) fn cache() -> DiskCache {
    DiskCache::new(paths::shader_cache_dir(), 64, 8 * 1024 * 1024)
}

fn key(shader: &FullShader) -> String {
    content_key(&[env!("CARGO_PKG_VERSION").as_bytes(), shader.lang.entry_point().as_bytes(), shader.code.as_bytes()])
}

/// Throw away bytecode that the driver does not accept.
pub fn forget(shader: &FullShader) {
    cache().remove(&key(shader));
}

/// `None` when nobody wants it any more.
fn compile(shader: &FullShader, until: Until) -> Option<Answer> {
    let key = key(shader);
    let ended = match TURNS.take(&key, until) {
        Err(why) => why,
        Ok(_turn) => {
            if let Some(Ok(known)) = cache().get(&key).and_then(|b| from_bytes(&b)) {
                return Some(Ok(known));
            }
            match ask(shader, until) {
                Ok(answer) => {
                    if answer.is_ok() {
                        let _ = cache().put(&key, &to_bytes(&answer)).inspect_err(|e| log::warn!("shader cache: {e}"));
                    }
                    return Some(answer);
                }
                Err(why) => why,
            }
        }
    };
    let text = match ended {
        Ended::Cancelled => return None,
        Ended::TooLong => {
            let seconds = LIMIT.as_secs();
            tr!("the shader was not ready after {seconds} seconds, so nouwall stopped preparing it", "shader belum siap setelah {seconds} detik, jadi nouwall berhenti menyiapkannya")
        }
        Ended::Failed(e) => {
            log::warn!("shader compiler: {e}");
            tr!("the shader compiler stopped", "compiler shader berhenti")
        }
    };
    Some(Err(vec![ShaderError::whole(text)]))
}

fn ask(shader: &FullShader, until: Until) -> Result<Answer, Ended> {
    let started = Instant::now();
    let program = std::env::current_exe().map_err(|e| Ended::Failed(e.to_string()))?;
    let mut command = Command::new(program);
    command.arg(ARGUMENT).creation_flags((CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS).0);
    let bytes = child::ask(command, request(shader), until, |c| contain(c).inspect_err(|e| log::warn!("shader compiler without limits: {e}")))?;
    log::info!("shader compiled in {} ms", started.elapsed().as_millis());
    from_bytes(&bytes).ok_or_else(|| Ended::Failed("not an answer".into()))
}

/// Limit the memory of a process, and end it when nouwall ends. Windows does not
/// report its crash to the user.
fn contain(process: &Child) -> windows::core::Result<Owned<HANDLE>> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION { ProcessMemoryLimit: MEMORY_LIMIT, ..Default::default() };
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    // SAFETY: the handles are open for the calls, and `limits` is the structure
    // that belongs to this class.
    unsafe {
        let job = Owned::new(CreateJobObjectW(None, PCWSTR::null())?);
        let size = std::mem::size_of_val(&limits) as u32;
        SetInformationJobObject(*job, JobObjectExtendedLimitInformation, std::ptr::from_ref(&limits).cast(), size)?;
        AssignProcessToJobObject(*job, HANDLE(process.as_raw_handle()))?;
        Ok(job)
    }
}
