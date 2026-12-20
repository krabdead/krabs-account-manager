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
pub fn fingerprint(f: &Frame) -> u64 {
    // FNV-1a over a 128x128 grid (a small toast must change it); alpha skipped
    let mut h: u64 = 0xcbf29ce484222325;
    let (w, ht) = (f.w.max(0) as usize, f.h.max(0) as usize);
    for gy in 0..128 {
        for gx in 0..128 {
            let i = ((gy * ht / 128) * w + gx * w / 128) * 4;
            if let Some(p) = f.px.get(i..i + 3) {
                for &b in p {
                    h = (h ^ b as u64).wrapping_mul(0x100000001b3);
                }
            }
        }
    }
    h
}

fn bitmap(f: &Frame, max: i32) -> windows::core::Result<windows::Graphics::Imaging::SoftwareBitmap> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Storage::Streams::DataWriter;
    let shrunk;
    let (w, h, px): (i32, i32, &[u8]) = if f.w > max || f.h > max {
        shrunk = shrink(f.w, f.h, f.px.clone(), max); // only oversize frames are copied
        (shrunk.0, shrunk.1, &shrunk.2)
    } else {
        (f.w, f.h, &f.px)
    };
    let writer = DataWriter::new()?;
    writer.WriteBytes(px)?;
    SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, w, h)
}

/// Reusable OCR engine (create once per worker thread).
pub struct Ocr {
    engine: windows::Media::Ocr::OcrEngine,
    max: i32,
}

impl Ocr {
    pub fn new() -> Result<Ocr, String> {
        use windows::Media::Ocr::OcrEngine;
        let make = || Ok::<_, windows::core::Error>(Ocr {
            engine: OcrEngine::TryCreateFromUserProfileLanguages()?,
            max: OcrEngine::MaxImageDimension()? as i32,
        });
        make().map_err(|e| format!("Windows OCR unavailable: {}", e.message()))
    }

    /// Text lines read from the frame (downscaled first if larger than the engine allows).
    pub fn read(&self, f: &Frame) -> Result<Vec<String>, String> {
        let run = || -> windows::core::Result<Vec<String>> {
            let res = self.engine.RecognizeAsync(&bitmap(f, self.max)?)?.join()?;
            res.Lines()?.into_iter().map(|l| l.Text().map(|t| t.to_string_lossy())).collect()
        };
        run().map_err(|e| format!("Windows OCR failed: {}", e.message()))
    }
}

/// PNG bytes of the frame (WinRT BitmapEncoder, no new crate). Frames over 1600 px are shrunk first.
pub fn encode_png(f: &Frame) -> Result<Vec<u8>, String> {
    use windows::Graphics::Imaging::BitmapEncoder;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    let run = || -> windows::core::Result<Vec<u8>> {
        let stream = InMemoryRandomAccessStream::new()?;
        let enc = BitmapEncoder::CreateAsync(BitmapEncoder::PngEncoderId()?, &stream)?.join()?;
        enc.SetSoftwareBitmap(&bitmap(f, 1600)?)?;
        enc.FlushAsync()?.join()?;
        let n = stream.Size()? as u32;
        let rd = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        rd.LoadAsync(n)?.join()?;
        let mut out = vec![0u8; n as usize];
        rd.ReadBytes(&mut out)?;
        Ok(out)
    };
    run().map_err(|e| format!("PNG encode failed: {}", e.message()))
}

/// Why this window can't be captured right now (gone, hidden, minimized, hung, no size), or None. Cheap, no
/// blocking: `drop_clients` shows it per client.
pub fn problem(hwnd: isize) -> Option<String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic, IsWindow, IsWindowVisible};
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: read-only window queries; a stale handle just fails the IsWindow check
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Some("Window is gone".into());
        }
        if IsWindowVisible(hwnd) == 0 {
            return Some("Window is hidden".into());
        }
        if IsIconic(hwnd) != 0 {
            return Some(MINIMIZED.into());
        }
        if crate::grid::is_hung(hwnd) {
            return Some("Window is not responding".into());
        }
        let mut c = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut c);
        if c.right <= 0 || c.bottom <= 0 {
            return Some("Window has no usable size".into());
        }
    }
    None
}

/// Copies the `cw`x`ch` region at (ox, oy) out of a `w`-wide BGRA image.
fn crop(px: &[u8], w: i32, (ox, oy, cw, ch): (i32, i32, i32, i32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for y in oy..oy + ch {
        let i = ((y * w + ox) * 4) as usize;
        out.extend_from_slice(&px[i..i + (cw * 4) as usize]);
    }
    out
}

/// Client area of the window (no title bar or borders). Windows over 4096 px are halved to fit.
pub fn capture(hwnd: isize) -> Result<Frame, String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    if let Some(p) = problem(hwnd) {
        return Err(p);
    }
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain GDI calls on handles created and freed here; hwnd validity is checked first
    unsafe {
        // PrintWindow waits on the window's thread with no timeout: a frozen client would stall every scan
        // is_hung needs ~5 s of silence to trip; the 500 ms ping catches a freeze that just began
        let mut res = 0usize;
        if windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
            hwnd,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_NULL,
            0,
            0,
            windows_sys::Win32::UI::WindowsAndMessaging::SMTO_ABORTIFHUNG | windows_sys::Win32::UI::WindowsAndMessaging::SMTO_BLOCK,
            500,
            &mut res,
        ) == 0
        {
            return Err("Window is not responding".into());
        }
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return Err("Window has no usable size".into());
        }
        if w > 8192 || h > 8192 || (w as i64 * h as i64) > 64_000_000 {
            return Err("Window is too large to capture".into()); // 64 M px = 256 MB BGRA
        }
        // client origin inside the window bitmap, to cut the title bar and borders off
        let mut c = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut c);
        let mut o = POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut o);
        let crop_to = (o.x - r.left, o.y - r.top, c.right, c.bottom);
        let ok_crop = crop_to.0 >= 0 && crop_to.1 >= 0 && c.right > 0 && c.bottom > 0 && crop_to.0 + c.right <= w && crop_to.1 + c.bottom <= h;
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
        let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
        let got = GetDIBits(screen, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        if !printed || got == 0 {
            return Err("Could not capture the window".into());
        }
        let (w, h) = if ok_crop {
            px = crop(&px, w, crop_to);
            (c.right, c.bottom)
        } else {
            (w, h)
        };
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        let (w, h, px) = shrink(w, h, px, 4096);
        Ok(Frame { w, h, px })
    }
}

/// Halves the image (nearest pixel) until it fits `max` on both sides.
pub fn shrink(mut w: i32, mut h: i32, mut px: Vec<u8>, max: i32) -> (i32, i32, Vec<u8>) {
    while w > max || h > max {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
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
    #[ignore]
    fn png_foreground() {
        let h = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
        let png = encode_png(&capture(h).unwrap()).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn fingerprint_detects_change() {
        let mut f = Frame { w: 200, h: 100, px: vec![7; 200 * 100 * 4] };
        let a = fingerprint(&f);
        assert_eq!(a, fingerprint(&f.clone()));
        f.px[3] = 0; // alpha ignored
        assert_eq!(a, fingerprint(&f));
        f.px[(7 * 200 + 15) * 4] ^= 0xff; // sampled at grid (10,10)
        assert_ne!(a, fingerprint(&f));
    }

    #[test]
    fn crop_cuts_region() {
        let px: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8).collect(); // 4x3
        assert_eq!(crop(&px, 4, (1, 1, 2, 1)), px[(4 + 1) * 4..(4 + 3) * 4].to_vec());
    }

    #[test]
    fn shrink_halves_to_fit() {
        let (w, h, px) = shrink(10, 4, vec![9; 10 * 4 * 4], 4);
        assert_eq!((w, h, px.len()), (2, 1, 2 * 4));
    }
}
