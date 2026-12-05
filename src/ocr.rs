use std::sync::mpsc::{self, Receiver};
use std::thread;

use crate::capture::CroppedRegion;

#[derive(Debug, Clone)]
pub enum OcrState {
    Idle,
    Running,
    Ready(String),
    Failed(String),
}

pub struct OcrResultMessage {
    pub generation: u64,
    pub outcome: Result<String, String>,
}

/// Spawns offline Windows OCR on a background thread so UI animations never drop a frame.
/// Calls `ctx.request_repaint()` as soon as recognition completes.
pub fn spawn_ocr_task(
    region: CroppedRegion,
    generation: u64,
    ctx: egui::Context,
) -> Receiver<OcrResultMessage> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let outcome = recognize_rgba(&region);
        let _ = tx.send(OcrResultMessage {
            generation,
            outcome,
        });
        ctx.request_repaint();
    });
    rx
}

#[cfg(target_os = "windows")]
struct WinRtThreadGuard {
    should_uninit: bool,
}

#[cfg(target_os = "windows")]
impl WinRtThreadGuard {
    fn init_mta() -> Self {
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
        let should_uninit = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        Self { should_uninit }
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinRtThreadGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                windows::Win32::System::WinRT::RoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn recognize_rgba(region: &CroppedRegion) -> Result<String, String> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;

    if region.width == 0 || region.height == 0 || region.rgba.is_empty() {
        return Ok(String::new());
    }

    let _winrt_guard = WinRtThreadGuard::init_mta();

    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(engine) => engine,
        Err(_) => {
            let langs = OcrEngine::AvailableRecognizerLanguages()
                .map_err(|e| format!("No Windows OCR languages available: {e}"))?;
            let first = langs
                .GetAt(0)
                .map_err(|e| format!("No installed OCR language pack: {e}"))?;
            OcrEngine::TryCreateFromLanguage(&first)
                .map_err(|e| format!("Failed to initialize Windows OCR engine: {e}"))?
        }
    };

    let buffer = CryptographicBuffer::CreateFromByteArray(&region.rgba)
        .map_err(|e| format!("Failed to create WinRT byte buffer: {e}"))?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Rgba8,
        region.width as i32,
        region.height as i32,
        BitmapAlphaMode::Straight,
    )
    .map_err(|e| format!("Failed to create SoftwareBitmap: {e}"))?;

    let async_op = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("OcrEngine::RecognizeAsync failed: {e}"))?;

    let ocr_result = async_op
        .get()
        .map_err(|e| format!("OCR recognition failed: {e}"))?;

    let lines = ocr_result
        .Lines()
        .map_err(|e| format!("Failed to read OCR lines: {e}"))?;

    let count = lines.Size().unwrap_or(0);
    let mut collected = Vec::with_capacity(count as usize);
    for i in 0..count {
        if let Ok(line) = lines.GetAt(i) {
            if let Ok(text) = line.Text() {
                let s = text.to_string_lossy();
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    collected.push(trimmed.to_string());
                }
            }
        }
    }

    Ok(collected.join("\n"))
}

#[cfg(not(target_os = "windows"))]
fn recognize_rgba(_region: &CroppedRegion) -> Result<String, String> {
    Ok(String::new())
}
