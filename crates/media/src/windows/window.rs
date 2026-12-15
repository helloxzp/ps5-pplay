//! A bare Win32 window for examples and tests: create it, hand [`Window::hwnd`] to
//! [`MfSink::with_hwnd`](super::MfSink::with_hwnd), and call [`Window::pump`] regularly on the
//! thread that created it.

use std::sync::Once;

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, IDC_ARROW, IsWindow, LoadCursorW, MSG, PM_REMOVE,
    PeekMessageW, RegisterClassExW, SW_SHOW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WM_CLOSE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use ::windows::core::{HSTRING, PCWSTR, w};

use super::gpu::os;
use crate::Result;

const CLASS: PCWSTR = w!("media video");

/// A top-level window whose client area is the video. Closing it destroys it; [`Window::pump`]
/// then returns false.
pub struct Window {
    hwnd: HWND,
}

impl Window {
    /// A visible window with a `width` x `height` client area.
    pub fn new(title: &str, width: u32, height: u32) -> Result<Self> {
        static REGISTER: Once = Once::new();
        // SAFETY (whole block): plain Win32 calls with valid arguments.
        unsafe {
            let instance = GetModuleHandleW(None).map_err(os("GetModuleHandleW"))?;
            REGISTER.call_once(|| {
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(proc_),
                    hInstance: instance.into(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                RegisterClassExW(&class);
            });
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            let _ = AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                &HSTRING::from(title),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(os("CreateWindowExW"))?;
            let _ = ShowWindow(hwnd, SW_SHOW);
            Ok(Self { hwnd })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Handles pending messages. False once the window is gone.
    pub fn pump(&self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: plain message loop calls on this thread's queue.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            IsWindow(Some(self.hwnd)).as_bool()
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: plain call; harmless if the user already closed it.
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: called by Windows for our class with valid arguments.
    unsafe {
        if msg == WM_CLOSE {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
