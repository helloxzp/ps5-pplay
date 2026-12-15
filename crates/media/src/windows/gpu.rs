//! Process and thread setup (COM, Media Foundation) and the D3D11 device that decoder and
//! presenter share.

use std::sync::OnceLock;

use ::windows::Win32::Foundation::{HMODULE, HWND};
use ::windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use ::windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use ::windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory2,
};
use ::windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use ::windows::Win32::Media::MediaFoundation::{
    IMFDXGIDeviceManager, MF_VERSION, MFCreateDXGIDeviceManager, MFSTARTUP_LITE, MFStartup,
};
use ::windows::Win32::System::Com::CoIncrementMTAUsage;
use ::windows::core::Interface;

use crate::{Error, Result};

/// Maps a failed Windows call onto [`Error::Os`] (the HRESULT is the status).
pub(super) fn os(call: &'static str) -> impl Fn(::windows::core::Error) -> Error {
    move |e| Error::Os {
        call,
        status: e.code().0,
    }
}

/// Keeps a multithreaded COM apartment alive for the rest of the process
/// (`CoIncrementMTAUsage`), so every thread that touches the sink, the present thread and
/// whichever thread drops it, can use its free-threaded objects without joining or leaving an
/// apartment itself; and starts Media Foundation, also for the life of the process. Cheap after
/// the first call.
pub(super) fn init() -> Result<()> {
    static STARTED: OnceLock<std::result::Result<(), (&'static str, i32)>> = OnceLock::new();
    let started = STARTED.get_or_init(|| {
        // SAFETY: plain call. The cookie is never handed back: the apartment stays.
        let _cookie =
            unsafe { CoIncrementMTAUsage() }.map_err(|e| ("CoIncrementMTAUsage", e.code().0))?;
        // SAFETY: plain call. `MFSTARTUP_LITE`: no sockets; we never use network sources.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.map_err(|e| ("MFStartup", e.code().0))
    });
    (*started).map_err(|(call, status)| Error::Os { call, status })
}

/// The D3D11 device and its Media Foundation device manager.
pub(super) struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub multithread: ID3D11Multithread,
    pub manager: IMFDXGIDeviceManager,
}

impl Gpu {
    /// A video-capable device on `adapter`, or on the default hardware adapter. Multithread
    /// protection is on: the decoder MFT and the present thread share the immediate context.
    pub fn new(adapter: Option<&IDXGIAdapter>) -> Result<Self> {
        init()?;
        let driver = if adapter.is_some() {
            D3D_DRIVER_TYPE_UNKNOWN
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut device = None;
        let mut context = None;
        // SAFETY: all out-pointers are valid locals; `levels` outlives the call.
        unsafe {
            D3D11CreateDevice(
                adapter,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(os("D3D11CreateDevice"))?;
        let (Some(device), Some(context)) = (device, context) else {
            return Err(Error::Unsupported("no Direct3D 11 device"));
        };
        let multithread: ID3D11Multithread = context.cast().map_err(os("ID3D11Multithread"))?;
        // SAFETY: plain call on a live interface.
        let _ = unsafe { multithread.SetMultithreadProtected(true) };

        let mut token = 0u32;
        let mut manager = None;
        // SAFETY: valid out-pointers.
        unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }
            .map_err(os("MFCreateDXGIDeviceManager"))?;
        let manager = manager.ok_or(Error::Unsupported("no DXGI device manager"))?;
        // SAFETY: `token` is the one this manager just handed out.
        unsafe { manager.ResetDevice(&device, token) }.map_err(os("ResetDevice"))?;
        Ok(Self {
            device,
            context,
            multithread,
            manager,
        })
    }
}

/// Holds the immediate-context lock (`ID3D11Multithread::Enter`) for a sequence of calls that
/// must not interleave with the decoder's.
pub(super) struct ContextLock(ID3D11Multithread);

impl ContextLock {
    pub fn new(mt: &ID3D11Multithread) -> Self {
        // SAFETY: plain call; released in `drop`.
        unsafe { mt.Enter() };
        Self(mt.clone())
    }
}

impl Drop for ContextLock {
    fn drop(&mut self) {
        // SAFETY: balances `Enter` in `new`.
        unsafe { self.0.Leave() };
    }
}

/// The adapter that drives the monitor `hwnd` is (mostly) on, so frames are decoded and
/// presented on the GPU that scans them out (no cross-adapter copy). `None` when no adapter
/// claims that monitor; the caller then takes the default adapter.
pub(super) fn adapter_for_window(hwnd: HWND) -> Option<IDXGIAdapter> {
    // SAFETY: plain calls; every interface is checked before use.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        for i in 0.. {
            let adapter: IDXGIAdapter1 = factory.EnumAdapters1(i).ok()?;
            for j in 0.. {
                let Ok(output) = adapter.EnumOutputs(j) else {
                    break;
                };
                if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                    return adapter.cast().ok();
                }
            }
        }
        None
    }
}
