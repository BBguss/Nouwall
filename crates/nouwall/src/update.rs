//! Ask GitHub for the latest release. Runs only when the user turned it on. The
//! request says nothing about the user or the device, and nothing is downloaded.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use nouwall_core::update::Version;
use serde::Deserialize;
use windows::core::{w, Error, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

const TIMEOUT_MS: i32 = 10_000;
const MAX_ANSWER: usize = 1 << 20;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> windows::core::Result<Self> {
        if raw.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Status code and body.
fn request() -> windows::core::Result<(u32, Vec<u8>)> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("nouwall"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)?;
        let connection = Handle::new(WinHttpConnect(session.0, w!("api.github.com"), 443, 0))?;
        let path = w!("/repos/BBguss/Nouwall/releases/latest");
        let request = Handle::new(WinHttpOpenRequest(connection.0, w!("GET"), path, PCWSTR::null(), PCWSTR::null(), null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, null_mut())?;
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let query = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, query, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut size, null_mut())?;
        let mut body = Vec::new();
        let mut part = vec![0u8; 16 * 1024];
        while body.len() < MAX_ANSWER {
            let mut read = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as *mut _, part.len() as u32, &mut read)?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&part[..read as usize]);
        }
        Ok((status, body))
    }
}

/// The version of the latest release. Blocks; call it on a worker thread.
pub fn latest() -> Result<Version, String> {
    let (status, body) = request().map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(format!("HTTP status {status}"));
    }
    let release: Release = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    Version::parse(&release.tag_name).ok_or_else(|| format!("unexpected version {:?}", release.tag_name))
}
