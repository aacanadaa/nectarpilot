//! Windows capture backend: GDI `PrintWindow` / `BitBlt` with a DXGI Desktop
//! Duplication probe/capture and a clean `WindowWgc` probe.
//!
//! All modes flow through [`CaptureModeSelector`]: `Auto` starts at
//! `WindowWgc`, demotes to `DxgiDuplication` when WGC is unavailable, probes
//! DXGI/D3D11 (and demotes to `PrintWindow` if duplication cannot be
//! initialized), then to `BitBlt` after consecutive failures. Frames are
//! cropped to an optional [`RoiRect`] and paced by [`FpsPacer`].

use crate::error::PlatformError;
use crate::traits::{
    crop_rgb_frame, CaptureDemotion, CaptureMode, CaptureModeSelector, FpsPacer, GameWindowInfo,
    RoiRect,
};
use crate::{CaptureBackend, WindowLocator};
use nectarpilot_vision::RgbFrame;
use std::ffi::c_void;
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, ROP_CODE, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic, IsWindow};

const DXGI_ACQUIRE_TIMEOUT_MS: u32 = 16;

/// DPI-aware client-area snapshot of the target window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClientSnapshot {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub dpi_scale: f32,
    pub is_minimized: bool,
}

fn hwnd_from_u64(hwnd: u64) -> HWND {
    HWND(hwnd as usize as *mut c_void)
}

/// Query the client rect, screen origin and DPI scale for `hwnd`.
pub(crate) fn client_snapshot(hwnd: u64) -> Result<ClientSnapshot, PlatformError> {
    if hwnd == 0 {
        return Err(PlatformError::Capture(
            "no target window bound (hwnd is zero)".to_owned(),
        ));
    }
    let handle = hwnd_from_u64(hwnd);
    // SAFETY: documented read-only window geometry queries; hwnd is checked
    // with IsWindow before use.
    unsafe {
        if !IsWindow(handle).as_bool() {
            return Err(PlatformError::Capture(format!(
                "window handle 0x{hwnd:x} is no longer valid"
            )));
        }
        let is_minimized = IsIconic(handle).as_bool();
        let mut rect = RECT::default();
        GetClientRect(handle, &mut rect).map_err(|err| {
            PlatformError::Capture(format!("GetClientRect failed for 0x{hwnd:x}: {err}"))
        })?;
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        if width == 0 || height == 0 {
            if is_minimized {
                return Ok(ClientSnapshot {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    dpi_scale: 1.0,
                    is_minimized: true,
                });
            }
            return Err(PlatformError::Capture(format!(
                "window 0x{hwnd:x} has an empty client area"
            )));
        }
        let mut origin = POINT { x: 0, y: 0 };
        if !ClientToScreen(handle, &mut origin).as_bool() {
            return Err(PlatformError::Capture(format!(
                "ClientToScreen failed for 0x{hwnd:x}"
            )));
        }
        let dpi = GetDpiForWindow(handle);
        let dpi_scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        Ok(ClientSnapshot {
            x: origin.x,
            y: origin.y,
            width,
            height,
            dpi_scale,
            is_minimized,
        })
    }
}

/// Convert top-down 32-bit BGRX/BGRA bytes into a packed [`RgbFrame`].
pub fn bgrx_to_rgb(
    bytes: &[u8],
    width: u32,
    height: u32,
    stride: usize,
) -> Result<RgbFrame, PlatformError> {
    if width == 0 || height == 0 {
        return Err(PlatformError::Capture(
            "capture dimensions must be non-zero".to_owned(),
        ));
    }
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| PlatformError::Capture("capture row size overflow".to_owned()))?;
    if stride < row_bytes {
        return Err(PlatformError::Capture(format!(
            "stride {stride} is smaller than row size {row_bytes}"
        )));
    }
    let needed = stride
        .checked_mul(height as usize)
        .ok_or_else(|| PlatformError::Capture("capture buffer size overflow".to_owned()))?;
    if bytes.len() < needed {
        return Err(PlatformError::Capture(format!(
            "capture buffer is {} bytes, expected at least {needed}",
            bytes.len()
        )));
    }
    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| PlatformError::Capture("pixel count overflow".to_owned()))?;
    let mut out = Vec::with_capacity(pixel_count * 3);
    for row in 0..height as usize {
        let start = row * stride;
        let row_slice = &bytes[start..start + row_bytes];
        for pixel in row_slice.chunks_exact(4) {
            // BGRX / BGRA byte order -> RGB.
            out.push(pixel[2]);
            out.push(pixel[1]);
            out.push(pixel[0]);
        }
    }
    RgbFrame::from_rgb(width, height, out)
        .map_err(|err| PlatformError::Capture(format!("failed to build frame: {err}")))
}

struct WindowDc {
    hwnd: HWND,
    hdc: HDC,
}

impl Drop for WindowDc {
    fn drop(&mut self) {
        if !self.hdc.0.is_null() {
            // SAFETY: matching ReleaseDC for the GetDC in capture_gdi.
            unsafe {
                ReleaseDC(self.hwnd, self.hdc);
            }
        }
    }
}

struct MemoryDc(HDC);

impl Drop for MemoryDc {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: matching DeleteDC for CreateCompatibleDC.
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct SelectedBitmap {
    hdc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}

impl Drop for SelectedBitmap {
    fn drop(&mut self) {
        // SAFETY: restore the previous GDI object before deleting the bitmap.
        unsafe {
            if !self.old.0.is_null() {
                let _ = SelectObject(self.hdc, self.old);
            }
            let _ = DeleteObject(self.bitmap);
        }
    }
}

fn capture_gdi(
    hwnd: HWND,
    width: u32,
    height: u32,
    use_print_window: bool,
) -> Result<RgbFrame, PlatformError> {
    let width_i = i32::try_from(width)
        .map_err(|_| PlatformError::Capture("window width exceeds GDI limits".to_owned()))?;
    let height_i = i32::try_from(height)
        .map_err(|_| PlatformError::Capture("window height exceeds GDI limits".to_owned()))?;
    if width_i <= 0 || height_i <= 0 {
        return Err(PlatformError::Capture(
            "window has an empty client area".to_owned(),
        ));
    }

    // SAFETY: GDI handles are checked for null and released via RAII guards.
    unsafe {
        let window_hdc = GetDC(hwnd);
        if window_hdc.0.is_null() {
            return Err(PlatformError::Capture(
                "GetDC failed for target window".to_owned(),
            ));
        }
        let _window_dc = WindowDc {
            hwnd,
            hdc: window_hdc,
        };

        let mem_hdc = CreateCompatibleDC(window_hdc);
        if mem_hdc.0.is_null() {
            return Err(PlatformError::Capture(
                "CreateCompatibleDC failed".to_owned(),
            ));
        }
        let _mem_dc = MemoryDc(mem_hdc);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width_i,
                biHeight: -height_i, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(mem_hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|err| PlatformError::Capture(format!("CreateDIBSection failed: {err}")))?;
        if bitmap.0.is_null() || bits.is_null() {
            if !bitmap.0.is_null() {
                let _ = DeleteObject(bitmap);
            }
            return Err(PlatformError::Capture(
                "CreateDIBSection returned a null buffer".to_owned(),
            ));
        }
        let old = SelectObject(mem_hdc, HGDIOBJ(bitmap.0));
        let _selected = SelectedBitmap {
            hdc: mem_hdc,
            bitmap,
            old,
        };

        if use_print_window {
            let mut ok = PrintWindow(hwnd, mem_hdc, PRINT_WINDOW_FLAGS(0x2)).as_bool();
            if !ok {
                // Older windows/apps may only support the legacy flag set.
                ok = PrintWindow(hwnd, mem_hdc, PRINT_WINDOW_FLAGS(0)).as_bool();
            }
            if !ok {
                return Err(PlatformError::Capture(
                    "PrintWindow failed for target window".to_owned(),
                ));
            }
        } else {
            BitBlt(
                mem_hdc,
                0,
                0,
                width_i,
                height_i,
                window_hdc,
                0,
                0,
                ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
            )
            .map_err(|err| PlatformError::Capture(format!("BitBlt failed: {err}")))?;
        }

        let stride = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| PlatformError::Capture("frame stride overflow".to_owned()))?;
        let len = stride
            .checked_mul(height as usize)
            .ok_or_else(|| PlatformError::Capture("frame size overflow".to_owned()))?;
        let bytes = std::slice::from_raw_parts(bits as *const u8, len);
        bgrx_to_rgb(bytes, width, height, stride)
    }
}

struct DxgiDuplicator {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplicationHandle,
    output_left: i32,
    output_top: i32,
    last_frame: Option<RgbFrame>,
}

type IDXGIOutputDuplicationHandle = windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication;

impl DxgiDuplicator {
    fn new() -> Result<Self, String> {
        // SAFETY: standard D3D11/DXGI device creation with all COM objects
        // released through their reference-counted wrappers.
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut feature_level = D3D_FEATURE_LEVEL::default();
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE(std::ptr::null_mut()),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                    D3D_FEATURE_LEVEL_10_0,
                ]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut feature_level),
                Some(&mut context),
            )
            .map_err(|err| format!("D3D11CreateDevice failed: {err}"))?;
            let device = device.ok_or_else(|| "D3D11CreateDevice returned no device".to_owned())?;
            let context =
                context.ok_or_else(|| "D3D11CreateDevice returned no context".to_owned())?;
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|err| format!("IDXGIDevice cast failed: {err}"))?;
            let adapter = dxgi_device
                .GetAdapter()
                .map_err(|err| format!("IDXGIDevice::GetAdapter failed: {err}"))?;
            let output = adapter
                .EnumOutputs(0)
                .map_err(|err| format!("IDXGIAdapter::EnumOutputs failed: {err}"))?;
            let desc = output
                .GetDesc()
                .map_err(|err| format!("IDXGIOutput::GetDesc failed: {err}"))?;
            let output_width =
                (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(0) as u32;
            let output_height =
                (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(0) as u32;
            if output_width == 0 || output_height == 0 {
                return Err("DXGI output has zero dimensions".to_owned());
            }
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|err| format!("IDXGIOutput1 cast failed: {err}"))?;
            let duplication = output1
                .DuplicateOutput(&device)
                .map_err(|err| format!("IDXGIOutput1::DuplicateOutput failed: {err}"))?;
            Ok(Self {
                device,
                context,
                duplication,
                output_left: desc.DesktopCoordinates.left,
                output_top: desc.DesktopCoordinates.top,
                last_frame: None,
            })
        }
    }

    fn capture_window(&mut self, window: &ClientSnapshot) -> Result<RgbFrame, String> {
        // SAFETY: all resource lifetimes are bounded by the Acquire/Release
        // frame pair; ReleaseFrame is always called after a successful acquire.
        unsafe {
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match self.duplication.AcquireNextFrame(
                DXGI_ACQUIRE_TIMEOUT_MS,
                &mut frame_info,
                &mut resource,
            ) {
                Ok(()) => {}
                Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    return self.last_frame.clone().ok_or_else(|| {
                        "DXGI duplication timed out waiting for the first frame".to_owned()
                    });
                }
                Err(err) => return Err(format!("AcquireNextFrame failed: {err}")),
            }

            let result = (|| -> Result<RgbFrame, String> {
                let resource = resource
                    .ok_or_else(|| "AcquireNextFrame returned no desktop resource".to_owned())?;
                let texture: ID3D11Texture2D = resource
                    .cast()
                    .map_err(|err| format!("desktop texture cast failed: {err}"))?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                texture.GetDesc(&mut desc);
                if desc.Width == 0 || desc.Height == 0 {
                    return Err("desktop texture has zero dimensions".to_owned());
                }
                if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                    return Err(format!("unsupported DXGI desktop format {}", desc.Format.0));
                }

                let staging_desc = D3D11_TEXTURE2D_DESC {
                    Width: desc.Width,
                    Height: desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: desc.Format,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging_opt: Option<ID3D11Texture2D> = None;
                self.device
                    .CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))
                    .map_err(|err| format!("CreateTexture2D (staging) failed: {err}"))?;
                let staging = staging_opt
                    .ok_or_else(|| "CreateTexture2D returned no staging texture".to_owned())?;
                self.context.CopyResource(&staging, &texture);

                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|err| format!("ID3D11DeviceContext::Map failed: {err}"))?;
                let mapped_result = (|| -> Result<RgbFrame, String> {
                    let width = desc.Width;
                    let height = desc.Height;
                    let wx = window.x - self.output_left;
                    let wy = window.y - self.output_top;
                    let x1 = wx.clamp(0, width as i32) as u32;
                    let y1 = wy.clamp(0, height as i32) as u32;
                    let x2 = (wx.saturating_add(window.width as i32)).clamp(0, width as i32) as u32;
                    let y2 =
                        (wy.saturating_add(window.height as i32)).clamp(0, height as i32) as u32;
                    if x2 <= x1 || y2 <= y1 {
                        return Err(
                            "target window is outside the duplicated DXGI output".to_owned()
                        );
                    }
                    let out_w = x2 - x1;
                    let out_h = y2 - y1;
                    let stride = mapped.RowPitch as usize;
                    let data = mapped.pData as *const u8;
                    if data.is_null() {
                        return Err("DXGI mapped data pointer is null".to_owned());
                    }
                    let len = stride
                        .checked_mul(height as usize)
                        .ok_or_else(|| "DXGI mapped buffer size overflow".to_owned())?;
                    let bytes = std::slice::from_raw_parts(data, len);
                    let mut out = Vec::with_capacity(out_w as usize * out_h as usize * 3);
                    for row in y1..y2 {
                        let row_start = row as usize * stride + x1 as usize * 4;
                        let row_end = row_start + out_w as usize * 4;
                        if row_end > bytes.len() {
                            return Err("DXGI frame buffer is shorter than expected".to_owned());
                        }
                        for pixel in bytes[row_start..row_end].chunks_exact(4) {
                            out.push(pixel[2]);
                            out.push(pixel[1]);
                            out.push(pixel[0]);
                        }
                    }
                    RgbFrame::from_rgb(out_w, out_h, out)
                        .map_err(|err| format!("failed to build DXGI frame: {err}"))
                })();
                self.context.Unmap(&staging, 0);
                mapped_result
            })();

            let _ = self.duplication.ReleaseFrame();
            if let Ok(ref frame) = result {
                self.last_frame = Some(frame.clone());
            }
            result
        }
    }
}

/// Windows capture backend with automatic mode selection/demotion, ROI
/// cropping and FPS pacing.
pub struct WindowsCaptureBackend {
    hwnd: u64,
    selector: CaptureModeSelector,
    pacer: FpsPacer,
    roi: Option<RoiRect>,
    dxgi: Option<DxgiDuplicator>,
}

impl WindowsCaptureBackend {
    /// Create a backend for `hwnd` using `mode`. No OS calls are made until
    /// [`CaptureBackend::capture`] or [`Self::prepare_mode`] is invoked.
    pub fn new(hwnd: u64, mode: CaptureMode) -> Self {
        Self {
            hwnd,
            selector: CaptureModeSelector::new(mode),
            pacer: FpsPacer::new(FpsPacer::DEFAULT_FPS),
            roi: None,
            dxgi: None,
        }
    }

    /// Convenience constructor that locates the primary Roblox window with
    /// the native locator. Returns an error when no Roblox window exists.
    pub fn from_primary_window(mode: CaptureMode) -> Result<Self, PlatformError> {
        let locator = crate::windows::WindowsWindowLocator::new();
        let windows = locator.find_game_windows()?;
        let window: &GameWindowInfo = windows.first().ok_or_else(|| {
            PlatformError::WindowNotFound("no visible RobloxPlayerBeta.exe window".to_owned())
        })?;
        Ok(Self::new(window.hwnd, mode))
    }

    pub fn with_target_fps(mut self, fps: f32) -> Self {
        self.pacer = FpsPacer::new(fps);
        self
    }

    pub fn with_roi(mut self, roi: RoiRect) -> Self {
        self.roi = Some(roi);
        self
    }

    pub fn hwnd(&self) -> u64 {
        self.hwnd
    }

    pub fn set_hwnd(&mut self, hwnd: u64) {
        if self.hwnd != hwnd {
            self.hwnd = hwnd;
        }
    }

    pub fn set_roi(&mut self, roi: Option<RoiRect>) {
        self.roi = roi;
    }

    pub fn roi(&self) -> Option<RoiRect> {
        self.roi
    }

    /// Current effective capture mode (never `Auto`).
    pub fn mode(&self) -> CaptureMode {
        self.selector.current_mode()
    }

    pub fn selector(&self) -> &CaptureModeSelector {
        &self.selector
    }

    pub fn demotion_history(&self) -> &[CaptureDemotion] {
        self.selector.demotion_history()
    }

    pub fn pacer(&self) -> &FpsPacer {
        &self.pacer
    }

    /// Switch the requested capture mode and reset selector state.
    pub fn set_mode(&mut self, mode: CaptureMode) {
        self.selector = CaptureModeSelector::new(mode);
        self.dxgi = None;
    }

    /// Probe/demote until the current mode is ready to use. Returns `Ok(())`
    /// when a concrete mode (`DxgiDuplication`, `PrintWindow` or `BitBlt`) is
    /// ready, and records demotions for unavailable WGC/DXGI modes.
    pub fn prepare_mode(&mut self) -> Result<(), PlatformError> {
        loop {
            match self.selector.current_mode() {
                CaptureMode::Auto => {
                    return Err(PlatformError::Capture(
                        "capture selector resolved to Auto".to_owned(),
                    ))
                }
                CaptureMode::WindowWgc => {
                    // Windows Graphics Capture requires a WinRT capture session;
                    // this clean-room build probes it as unavailable and demotes
                    // cleanly through the selector.
                    let before = self.selector.current_mode();
                    self.selector.mark_unavailable(
                        CaptureMode::WindowWgc,
                        "Windows Graphics Capture session is not enabled in this build",
                    );
                    if self.selector.current_mode() == before {
                        return Err(PlatformError::Capture(
                            "WindowWgc is unavailable and no fallback mode exists".to_owned(),
                        ));
                    }
                }
                CaptureMode::DxgiDuplication => {
                    if self.dxgi.is_some() {
                        return Ok(());
                    }
                    match DxgiDuplicator::new() {
                        Ok(duplicator) => {
                            self.dxgi = Some(duplicator);
                            return Ok(());
                        }
                        Err(reason) => {
                            let before = self.selector.current_mode();
                            self.selector.mark_unavailable(
                                CaptureMode::DxgiDuplication,
                                &format!("DXGI desktop duplication unavailable: {reason}"),
                            );
                            if self.selector.current_mode() == before {
                                return Err(PlatformError::Capture(format!(
                                    "DXGI duplication unavailable: {reason}"
                                )));
                            }
                        }
                    }
                }
                CaptureMode::PrintWindow | CaptureMode::BitBlt => return Ok(()),
            }
        }
    }

    fn capture_with_current_mode(
        &mut self,
        snapshot: &ClientSnapshot,
    ) -> Result<RgbFrame, PlatformError> {
        let mode = self.selector.current_mode();
        match mode {
            CaptureMode::DxgiDuplication => {
                let duplicator = self.dxgi.as_mut().ok_or_else(|| {
                    PlatformError::Capture("DXGI duplicator is not initialized".to_owned())
                })?;
                duplicator
                    .capture_window(snapshot)
                    .map_err(PlatformError::Capture)
            }
            CaptureMode::PrintWindow => capture_gdi(
                hwnd_from_u64(self.hwnd),
                snapshot.width,
                snapshot.height,
                true,
            ),
            CaptureMode::BitBlt => capture_gdi(
                hwnd_from_u64(self.hwnd),
                snapshot.width,
                snapshot.height,
                false,
            ),
            CaptureMode::WindowWgc | CaptureMode::Auto => Err(PlatformError::Capture(format!(
                "capture mode {} is not available",
                mode.name()
            ))),
        }
    }
}

impl CaptureBackend for WindowsCaptureBackend {
    fn name(&self) -> &'static str {
        "windows-capture"
    }

    fn capture(&mut self) -> Result<RgbFrame, PlatformError> {
        if self.hwnd == 0 {
            return Err(PlatformError::Capture(
                "no target window bound (hwnd is zero)".to_owned(),
            ));
        }
        // Validate window state before any pacing sleep or GPU probing.
        let initial = client_snapshot(self.hwnd)?;
        if initial.is_minimized {
            return Err(PlatformError::Capture(
                "target window is minimized".to_owned(),
            ));
        }

        if let Some(mode) = self.selector.maybe_recover() {
            if mode != CaptureMode::DxgiDuplication {
                self.dxgi = None;
            }
        }
        self.prepare_mode()?;
        self.pacer.wait();

        let snapshot = client_snapshot(self.hwnd)?;
        if snapshot.is_minimized {
            return Err(PlatformError::Capture(
                "target window is minimized".to_owned(),
            ));
        }

        match self.capture_with_current_mode(&snapshot) {
            Ok(frame) => {
                self.selector.record_success();
                let cropped = match self.roi {
                    Some(roi) => {
                        let rect = roi.clamp_to(frame.width(), frame.height())?;
                        crop_rgb_frame(&frame, rect)?
                    }
                    None => frame,
                };
                Ok(cropped)
            }
            Err(err) => {
                let before = self.selector.current_mode();
                let after = self.selector.record_failure(&err.to_string());
                if after != before {
                    self.dxgi = None;
                }
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgrx_to_rgb_converts_pixels_and_honours_stride() {
        // 2x2 BGRA with one padded row of 2 extra pixels.
        let stride = 16; // 4 pixels per row
        let mut bytes = vec![0u8; stride * 2];
        // Row 0: pixel (0,0) = BGRX (10, 20, 30, 255), pixel (1,0) = (40, 50, 60, 0)
        bytes[0..4].copy_from_slice(&[10, 20, 30, 255]);
        bytes[4..8].copy_from_slice(&[40, 50, 60, 0]);
        // Row 1: pixel (0,1) = (70, 80, 90, 255), pixel (1,1) = (100, 110, 120, 255)
        bytes[stride..stride + 4].copy_from_slice(&[70, 80, 90, 255]);
        bytes[stride + 4..stride + 8].copy_from_slice(&[100, 110, 120, 255]);

        let frame = bgrx_to_rgb(&bytes, 2, 2, stride).unwrap();
        assert_eq!(frame.width(), 2);
        assert_eq!(frame.height(), 2);
        assert_eq!(frame.pixel(0, 0), [30, 20, 10]);
        assert_eq!(frame.pixel(1, 0), [60, 50, 40]);
        assert_eq!(frame.pixel(0, 1), [90, 80, 70]);
        assert_eq!(frame.pixel(1, 1), [120, 110, 100]);

        // Validation failures.
        assert!(bgrx_to_rgb(&bytes, 0, 2, stride).is_err());
        assert!(bgrx_to_rgb(&bytes, 2, 2, 4).is_err());
        assert!(bgrx_to_rgb(&bytes[..8], 2, 2, stride).is_err());
    }

    #[test]
    fn capture_without_a_window_fails_safely() {
        for mode in [
            CaptureMode::Auto,
            CaptureMode::WindowWgc,
            CaptureMode::DxgiDuplication,
            CaptureMode::PrintWindow,
            CaptureMode::BitBlt,
        ] {
            let mut backend = WindowsCaptureBackend::new(0, mode);
            let err = backend.capture().unwrap_err();
            assert!(matches!(err, PlatformError::Capture(_)), "mode {mode:?}");
            // Invalid handles are also handled without panicking.
            let mut backend = WindowsCaptureBackend::new(0x7FFF_FFFF_FFFF, mode);
            let err = backend.capture().unwrap_err();
            assert!(matches!(err, PlatformError::Capture(_)), "mode {mode:?}");
        }
    }

    #[test]
    fn backend_configuration_helpers_work() {
        let roi = RoiRect::normalized(0.25, 0.25, 0.5, 0.5).unwrap();
        let mut backend = WindowsCaptureBackend::new(0x1234, CaptureMode::PrintWindow)
            .with_target_fps(60.0)
            .with_roi(roi);
        assert_eq!(backend.name(), "windows-capture");
        assert_eq!(backend.hwnd(), 0x1234);
        assert_eq!(backend.roi(), Some(roi));
        assert!((backend.pacer().target_fps() - 60.0).abs() < f32::EPSILON);
        assert_eq!(backend.mode(), CaptureMode::PrintWindow);
        assert!(backend.demotion_history().is_empty());
        backend.set_hwnd(0x5678);
        assert_eq!(backend.hwnd(), 0x5678);
        backend.set_roi(None);
        assert_eq!(backend.roi(), None);
        backend.set_mode(CaptureMode::BitBlt);
        assert_eq!(backend.mode(), CaptureMode::BitBlt);
    }

    #[test]
    fn prepare_mode_demotes_wgc_and_records_history() {
        let mut backend = WindowsCaptureBackend::new(0, CaptureMode::Auto);
        // This may probe DXGI/D3D11; on machines without a GPU it demotes
        // further to PrintWindow. Either way WGC is probed unavailable first.
        let _ = backend.prepare_mode();
        assert_ne!(backend.mode(), CaptureMode::WindowWgc);
        assert_ne!(backend.mode(), CaptureMode::Auto);
        let history = backend.demotion_history();
        assert!(!history.is_empty());
        assert_eq!(history[0].from, CaptureMode::WindowWgc);
        assert!(history[0].permanent);
        assert!(backend.selector().is_unavailable(CaptureMode::WindowWgc));
    }

    #[test]
    fn dxgi_probe_never_panics() {
        // Availability depends on the host GPU/session; both outcomes are safe.
        match DxgiDuplicator::new() {
            Ok(_) => {}
            Err(reason) => assert!(!reason.is_empty()),
        }
    }
}
