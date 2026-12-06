use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct BackdropCapture {
    pub data_url: String,
    pub phys_height: u32,
    pub scale_factor: f64,
    pub revision: u32,
    pub includes_toast: bool,
}

#[derive(PartialEq)]
pub struct BackdropPixels {
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    scale: f64,
}

impl BackdropPixels {
    pub fn encode(&self, revision: u32, includes_toast: bool) -> Option<BackdropCapture> {
        let mut rgb = Vec::with_capacity(self.bgra.len() / 4 * 3);
        for px in self.bgra.chunks_exact(4) {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }

        let mut png_bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut png_bytes, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.write_header().ok()?.write_image_data(&rgb).ok()?;

        Some(BackdropCapture {
            data_url: format!("data:image/png;base64,{}", B64.encode(&png_bytes)),
            phys_height: self.height,
            scale_factor: self.scale,
            revision,
            includes_toast,
        })
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::DwmFlush;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowDisplayAffinity, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };

    // Remove only our own window from one screen read; never hide or move it.
    pub struct SampleExclusion {
        hwnd: HWND,
        previous: u32,
    }

    impl SampleExclusion {
        pub fn begin(hwnd: HWND) -> Option<Self> {
            // Older Windows interprets this flag as a black rectangle, not a true exclusion.
            if windows_version::OsVersion::current().build < 19041 {
                return None;
            }
            let mut previous = WDA_NONE;
            unsafe {
                // The getter may fail for non-layered windows. This panel uses the default affinity.
                let _ = GetWindowDisplayAffinity(hwnd, &mut previous);
                if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                    return None;
                }
                let guard = Self { hwnd, previous };
                if DwmFlush() < 0 {
                    return None;
                }
                Some(guard)
            }
        }
    }

    impl Drop for SampleExclusion {
        fn drop(&mut self) {
            unsafe { SetWindowDisplayAffinity(self.hwnd, self.previous) };
        }
    }
}

#[cfg(windows)]
pub fn capture_panel_backdrop(
    window: &tauri::WebviewWindow,
    visible: bool,
    top_inset: f64,
) -> Option<BackdropPixels> {
    let pos = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let scale = window.scale_factor().ok()?;
    let top_px = (top_inset * scale).round() as i32;
    let _exclusion = if visible {
        Some(win::SampleExclusion::begin(window.hwnd().ok()?.0)?)
    } else {
        None
    };
    capture_screen_region(
        pos.x,
        pos.y + top_px,
        size.width as i32,
        size.height as i32 - top_px,
        scale,
    )
}

#[cfg(windows)]
fn capture_screen_region(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f64,
) -> Option<BackdropPixels> {
    use std::mem;
    use std::ptr;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
        DIB_RGB_COLORS, SRCCOPY,
    };

    if width <= 0 || height <= 0 {
        return None;
    }

    let bgra = unsafe {
        let screen_dc = GetDC(ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(ptr::null_mut(), screen_dc);
            return None;
        }
        let bmp = CreateCompatibleBitmap(screen_dc, width, height);
        if bmp.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
            return None;
        }

        let old_obj = SelectObject(mem_dc, bmp);
        let blt_ok = !old_obj.is_null()
            && BitBlt(mem_dc, 0, 0, width, height, screen_dc, x, y, SRCCOPY | CAPTUREBLT) != 0;
        if !old_obj.is_null() {
            // GetDIBits requires the bitmap to be deselected first.
            SelectObject(mem_dc, old_obj);
        }

        let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
        let mut bmi: BITMAPINFO = mem::zeroed();
        bmi.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height; // top-down scanlines
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let lines = if blt_ok {
            GetDIBits(
                mem_dc,
                bmp,
                0,
                height as u32,
                buf.as_mut_ptr() as *mut _,
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(ptr::null_mut(), screen_dc);

        if lines != height {
            return None;
        }

        buf
    };

    Some(BackdropPixels {
        bgra,
        width: width as u32,
        height: height as u32,
        scale,
    })
}

#[cfg(not(windows))]
pub fn capture_panel_backdrop(
    _window: &tauri::WebviewWindow,
    _visible: bool,
    _top_inset: f64,
) -> Option<BackdropPixels> {
    None
}
