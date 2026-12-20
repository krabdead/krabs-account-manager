//! Window capture (PrintWindow, PW_RENDERFULLCONTENT), Windows OCR and PNG encoding for drop detection.
//! Screen only: no injection, no memory reads, no input sent to Roblox.
//!
//! CONTRACT (drops.rs relies on these; do not rename):
//! - `Frame`, `MINIMIZED`, `capture(hwnd)`, `shrink(..)`, `fingerprint(&Frame)`, `Ocr::new()`, `Ocr::read(&Frame)`,
//!   `encode_png(&Frame)`.

pub const MINIMIZED: &str = "Window is minimized — Windows can't capture it. Restore it to scan.";

/// BGRA pixels, top-down rows, alpha forced to 255.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// Cheap hash of a sparse pixel sample, to skip OCR when a window hasn't changed since the last scan.
pub fn fingerprint(_f: &Frame) -> u64 {
    todo!("capture agent")
}

/// Reusable OCR engine (create once per worker thread).
pub struct Ocr {
    engine: windows::Media::Ocr::OcrEngine,
    max: i32,
}

impl Ocr {
    pub fn new() -> Result<Ocr, String> {
        todo!("capture agent")
    }

    /// Text lines read from the frame (downscaled first if larger than the engine allows).
    pub fn read(&self, _f: &Frame) -> Result<Vec<String>, String> {
        let _ = (&self.engine, self.max);
        todo!("capture agent")
    }
}

/// PNG bytes of the frame (WinRT BitmapEncoder, no new crate).
pub fn encode_png(_f: &Frame) -> Result<Vec<u8>, String> {
    todo!("capture agent")
}

pub fn capture(hwnd: isize) -> Result<Frame, String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow};
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain GDI calls on handles created and freed here; hwnd validity is checked first
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("Window is gone".into());
        }
        if IsIconic(hwnd) != 0 {
            return Err(MINIMIZED.into());
        }
        // PrintWindow waits on the window's thread with no timeout: a frozen client would stall every scan
        if crate::grid::is_hung(hwnd) {
            return Err("Window is not responding".into());
        }
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 || w > 8192 || h > 8192 {
            return Err("Window has no usable size".into());
        }
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bmp);
        // 2 = PW_RENDERFULLCONTENT: copies DWM's image, works for DirectX windows like Roblox
        let printed = PrintWindow(hwnd, dc, 2) != 0;
        SelectObject(dc, old); // GetDIBits needs the bitmap out of any DC
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let got = GetDIBits(screen, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        if !printed || got == 0 {
            return Err("Could not capture the window".into());
        }
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        Ok(Frame { w, h, px })
    }
}

/// Halves the image (nearest pixel) until it fits `max` on both sides.
pub fn shrink(mut w: i32, mut h: i32, mut px: Vec<u8>, max: i32) -> (i32, i32, Vec<u8>) {
    while w > max || h > max {
        let (nw, nh) = (w / 2, h / 2);
        let mut out = Vec::with_capacity((nw * nh * 4) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let i = (((y * 2) * w + x * 2) * 4) as usize;
                out.extend_from_slice(&px[i..i + 4]);
            }
        }
        (w, h, px) = (nw, nh, out);
    }
    (w, h, px)
}

/// One-shot OCR (makes a new engine each call). The scan loop should use `Ocr` instead.
pub fn ocr(w: i32, h: i32, px: &[u8]) -> Result<Vec<String>, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    let run = || -> windows::core::Result<Vec<String>> {
        let max = OcrEngine::MaxImageDimension()? as i32;
        let (w, h, px) = shrink(w, h, px.to_vec(), max);
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let writer = DataWriter::new()?;
        writer.WriteBytes(&px)?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, w, h)?;
        let res = engine.RecognizeAsync(&bmp)?.join()?;
        res.Lines()?.into_iter().map(|l| l.Text().map(|t| t.to_string_lossy())).collect()
    };
    run().map_err(|e| format!("Windows OCR failed: {}", e.message()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real capture + OCR on whatever window is in front: `cargo test --lib -- --ignored ocr_foreground`.
    #[test]
    #[ignore]
    fn ocr_foreground() {
        let h = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
        let lines = Ocr::new().unwrap().read(&capture(h).unwrap()).unwrap();
        println!("{} lines: {:?}", lines.len(), lines.iter().take(5).collect::<Vec<_>>());
        assert!(!lines.is_empty());
    }

    #[test]
    fn shrink_halves_to_fit() {
        let (w, h, px) = shrink(10, 4, vec![9; 10 * 4 * 4], 4);
        assert_eq!((w, h, px.len()), (2, 1, 2 * 4));
    }
}
