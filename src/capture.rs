use egui::{ColorImage, Rect};
use xcap::Monitor;

/// Captured monitor framebuffer and its coordinate metadata.
/// `rgba` holds full-resolution physical pixels (`width * height * 4`).
#[derive(Clone)]
pub struct CapturedScreen {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Monitor top-left in virtual desktop logical/screen coordinates.
    pub monitor_x: f32,
    pub monitor_y: f32,
    /// Monitor logical width/height for window placement.
    pub logical_width: f32,
    pub logical_height: f32,
    pub scale_factor: f32,
}

impl CapturedScreen {
    pub fn to_egui_image(&self) -> ColorImage {
        ColorImage::from_rgba_unmultiplied(
            [self.width as usize, self.height as usize],
            &self.rgba,
        )
    }

    /// Crops the original full-resolution RGBA buffer using physical pixel coordinates
    /// (`logical_rect * pixels_per_point`) so Windows 125%/150%/175% DPI scaling
    /// produces pixel-accurate OCR & clipboard crops.
    pub fn crop_logical_rect(&self, logical_rect: Rect, pixels_per_point: f32) -> CroppedRegion {
        let scale = if pixels_per_point > 0.0 {
            pixels_per_point
        } else {
            self.scale_factor.max(1.0)
        };

        let x0 = ((logical_rect.left() * scale).round() as i64).clamp(0, self.width as i64 - 1) as u32;
        let y0 = ((logical_rect.top() * scale).round() as i64).clamp(0, self.height as i64 - 1) as u32;
        let x1 = ((logical_rect.right() * scale).round() as i64).clamp((x0 + 1) as i64, self.width as i64) as u32;
        let y1 = ((logical_rect.bottom() * scale).round() as i64).clamp((y0 + 1) as i64, self.height as i64) as u32;

        let crop_w = (x1 - x0).max(1);
        let crop_h = (y1 - y0).max(1);
        let mut out = Vec::with_capacity((crop_w * crop_h * 4) as usize);

        let stride = self.width as usize * 4;
        for row in y0..y1 {
            let start = row as usize * stride + x0 as usize * 4;
            let end = start + crop_w as usize * 4;
            if end <= self.rgba.len() {
                out.extend_from_slice(&self.rgba[start..end]);
            }
        }

        CroppedRegion {
            rgba: out,
            width: crop_w,
            height: crop_h,
        }
    }
}

#[derive(Clone)]
pub struct CroppedRegion {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Captures the monitor currently under the mouse cursor (falling back to the primary
/// monitor) BEFORE any overlay window is shown.
pub fn capture_active_monitor() -> Result<CapturedScreen, String> {
    let monitors = Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {e}"))?;
    if monitors.is_empty() {
        return Err("No monitors detected".to_string());
    }

    let cursor = current_cursor_pos();
    let target = select_monitor(&monitors, cursor);

    let image = target
        .capture_image()
        .map_err(|e| format!("Screen capture failed: {e}"))?;

    let width = image.width();
    let height = image.height();
    let rgba = image.into_raw();

    let scale_factor = target.scale_factor().unwrap_or(1.0).max(1.0);
    let monitor_x = target.x().unwrap_or(0) as f32;
    let monitor_y = target.y().unwrap_or(0) as f32;

    // On Windows, xcap monitor width/height are in physical pixels while scale_factor
    // gives the DPI multiplier (1.0, 1.25, 1.5, 1.75, 2.0...).
    let logical_width = width as f32 / scale_factor;
    let logical_height = height as f32 / scale_factor;

    Ok(CapturedScreen {
        rgba,
        width,
        height,
        monitor_x,
        monitor_y,
        logical_width,
        logical_height,
        scale_factor,
    })
}

fn select_monitor<'a>(monitors: &'a [Monitor], cursor: Option<(i32, i32)>) -> &'a Monitor {
    if let Some((cx, cy)) = cursor {
        if let Some(m) = monitors.iter().find(|m| {
            let mx = m.x().unwrap_or(0);
            let my = m.y().unwrap_or(0);
            let mw = m.width().unwrap_or(0) as i32;
            let mh = m.height().unwrap_or(0) as i32;
            cx >= mx && cx < mx + mw && cy >= my && cy < my + mh
        }) {
            return m;
        }
    }

    monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .unwrap_or(&monitors[0])
}

#[cfg(target_os = "windows")]
fn current_cursor_pos() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut pt = POINT::default();
    let ok = unsafe { GetCursorPos(&mut pt) }.is_ok();
    if ok {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn current_cursor_pos() -> Option<(i32, i32)> {
    None
}
