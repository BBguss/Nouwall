//! A child window that shows a picture over a web page while the page sleeps.

use std::sync::Once;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetDC, ReleaseDC, SetStretchBltMode, StretchDIBits, ValidateRect, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, HDC, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::Com::IStream;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::picture::{self, Picture};

const CLASS: PCWSTR = w!("nouwall-still");

/// Holds the compressed picture; pixels exist only while it is painted.
pub struct Still {
    hwnd: HWND,
    /// The window reads it through a pointer, see `proc`.
    _image: Box<IStream>,
}

fn paint(hwnd: HWND, dc: HDC, p: &Picture) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: p.size.0 as i32,
            // Negative: the first row is the top one.
            biHeight: -(p.size.1 as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut r = RECT::default();
    // SAFETY: `info` describes exactly the pixels that are passed.
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
        SetStretchBltMode(dc, HALFTONE);
        let (w, h) = (p.size.0 as i32, p.size.1 as i32);
        StretchDIBits(dc, 0, 0, r.right, r.bottom, 0, 0, w, h, Some(p.pixels.as_ptr().cast()), &info, DIB_RGB_COLORS, SRCCOPY);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // Clicks belong to the desktop, as they do with the page itself.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            // SAFETY: set in `show` to an image that lives as long as the window.
            let image = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const IStream;
            if let Some(p) = image.as_ref().and_then(|i| picture::decode(i, None).ok()) {
                paint(hwnd, dc, &p);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

impl Still {
    /// Cover `parent` with the picture in `image` (PNG).
    pub fn show(parent: HWND, size: (u32, u32), image: IStream) -> Result<Self> {
        static REGISTER: Once = Once::new();
        // Before the window appears, so it never shows anything else.
        let picture = picture::decode(&image, None)?;
        let image = Box::new(image);
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            REGISTER.call_once(|| {
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(proc),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                RegisterClassExW(&class);
            });
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE,
                CLASS,
                None,
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                size.0 as i32,
                size.1 as i32,
                Some(parent),
                None,
                Some(instance),
                None,
            )?;
            let still = Self { hwnd, _image: image };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &raw const *still._image as isize);
            still.raise(SWP_SHOWWINDOW | SWP_NOREDRAW);
            let dc = GetDC(Some(hwnd));
            paint(hwnd, dc, &picture);
            ReleaseDC(Some(hwnd), dc);
            let _ = ValidateRect(Some(hwnd), None);
            Ok(still)
        }
    }

    fn raise(&self, more: SET_WINDOW_POS_FLAGS) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | more);
        }
    }

    /// Stay above a page that was just shown again.
    pub fn keep_on_top(&self) {
        self.raise(SET_WINDOW_POS_FLAGS(0));
    }

    pub fn resize(&self, size: (u32, u32)) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, 0, 0, size.0 as i32, size.1 as i32, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        // The window goes before the image it points to.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
