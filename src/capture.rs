//! Windows screen capture (GDI) and the cursor overlay baked into every frame.
//!
//! The maths lives in `halo` so it stays portable; this file is the only place
//! that talks to GDI.

use std::mem::size_of;
use std::ptr;

use windows::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::halo::{blend_pixel_slot, halo_alpha};
use crate::model::Monitor;

/// Display labels are built once, in Persian, so the popup can show them as-is.
pub fn list_monitors() -> windows::core::Result<Vec<Monitor>> {
    let mut monitors = Vec::new();
    unsafe {
        let succeeded = EnumDisplayMonitors(
            None,
            None,
            Some(enumerate_monitor),
            LPARAM(&mut monitors as *mut Vec<Monitor> as isize),
        );
        if !succeeded.as_bool() {
            return Err(windows::core::Error::from_win32());
        }
    }
    Ok(monitors)
}

unsafe extern "system" fn enumerate_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let monitors = &mut *(data.0 as *mut Vec<Monitor>);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        monitors.push(Monitor {
            left: info.rcMonitor.left,
            top: info.rcMonitor.top,
            width: info.rcMonitor.right - info.rcMonitor.left,
            height: info.rcMonitor.bottom - info.rcMonitor.top,
        });
    }
    BOOL(1)
}

/// Owns the GDI resources used for a top-down BGRA screen snapshot.
pub struct ScreenCapture {
    screen_dc: HDC,
    memory_dc: HDC,
    bitmap: HBITMAP,
    previous_bitmap: HGDIOBJ,
    pixels: *mut u8,
    width: i32,
    height: i32,
    monitor: Monitor,
}

impl ScreenCapture {
    pub fn new(monitor: Monitor) -> windows::core::Result<Self> {
        if !monitor.is_usable() {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x8007_0057u32 as i32),
                "The selected display has an invalid resolution",
            ));
        }

        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.0.is_null() {
                return Err(windows::core::Error::from_win32());
            }
            let memory_dc = CreateCompatibleDC(screen_dc);
            if memory_dc.0.is_null() {
                ReleaseDC(None, screen_dc);
                return Err(windows::core::Error::from_win32());
            }

            let bitmap_info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: monitor.width,
                    biHeight: -monitor.height,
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
            let mut pixels = ptr::null_mut();
            let bitmap = match CreateDIBSection(
                screen_dc,
                &bitmap_info,
                DIB_RGB_COLORS,
                &mut pixels,
                None,
                0,
            ) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(memory_dc);
                    ReleaseDC(None, screen_dc);
                    return Err(error);
                }
            };
            if pixels.is_null() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(memory_dc);
                ReleaseDC(None, screen_dc);
                return Err(windows::core::Error::from_win32());
            }

            let previous_bitmap = SelectObject(memory_dc, HGDIOBJ(bitmap.0));
            if previous_bitmap.0.is_null() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(memory_dc);
                ReleaseDC(None, screen_dc);
                return Err(windows::core::Error::from_win32());
            }

            Ok(Self {
                screen_dc,
                memory_dc,
                bitmap,
                previous_bitmap,
                pixels: pixels as *mut u8,
                width: monitor.width,
                height: monitor.height,
                monitor,
            })
        }
    }

    pub fn capture(&mut self) -> windows::core::Result<()> {
        unsafe {
            BitBlt(
                self.memory_dc,
                0,
                0,
                self.width,
                self.height,
                self.screen_dc,
                self.monitor.left,
                self.monitor.top,
                SRCCOPY,
            )?;
        }
        Ok(())
    }

    pub fn pixels(&self) -> &[u8] {
        let len = self.width as usize * self.height as usize * 4;
        unsafe { std::slice::from_raw_parts(self.pixels, len) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u8] {
        let len = self.width as usize * self.height as usize * 4;
        unsafe { std::slice::from_raw_parts_mut(self.pixels, len) }
    }

    /// Pointer position relative to this display, or `None` when the pointer
    /// is on a different screen.
    pub fn cursor_position(&self) -> Option<(i32, i32)> {
        let mut point = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut point).ok()? };
        let x = point.x - self.monitor.left;
        let y = point.y - self.monitor.top;
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            Some((x, y))
        } else {
            None
        }
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory_dc, self.previous_bitmap);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.memory_dc);
            ReleaseDC(None, self.screen_dc);
        }
    }
}

const HALO_COLOR_BGRA: [u8; 3] = [188, 150, 255];
const POINTER_COLOR_BGRA: [u8; 3] = [255, 255, 255];
const POINTER_OUTLINE_BGRA: [u8; 3] = [10, 13, 26];

const POINTER: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.0, 18.0),
    (4.6, 14.1),
    (8.6, 22.0),
    (12.7, 20.0),
    (8.7, 12.6),
    (16.0, 12.6),
];

/// Draws a software cursor and an optional halo into a BGRA frame.
/// Keeping this in the frame pipeline makes both part of the MP4 itself.
pub fn draw_cursor_overlay(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    cursor: Option<(i32, i32)>,
    halo_enabled: bool,
) {
    let Some((cursor_x, cursor_y)) = cursor else {
        return;
    };
    if pixels.len() < width.saturating_mul(height).saturating_mul(4) {
        return;
    }

    if halo_enabled {
        draw_halo(pixels, width, height, cursor_x, cursor_y);
    }
    draw_pointer(pixels, width, height, cursor_x, cursor_y);
}

fn draw_halo(pixels: &mut [u8], width: usize, height: usize, cursor_x: i32, cursor_y: i32) {
    let radius = 36;
    let min_x = (cursor_x - radius).max(0) as usize;
    let max_x = ((cursor_x + radius + 1).min(width as i32)).max(0) as usize;
    let min_y = (cursor_y - radius).max(0) as usize;
    let max_y = ((cursor_y + radius + 1).min(height as i32)).max(0) as usize;

    for y in min_y..max_y {
        for x in min_x..max_x {
            let dx = x as f32 - cursor_x as f32;
            let dy = y as f32 - cursor_y as f32;
            let alpha = halo_alpha((dx * dx + dy * dy).sqrt());
            if alpha > 0.0 {
                blend_pixel_slot(pixels, width, x, y, HALO_COLOR_BGRA, alpha);
            }
        }
    }
}

fn draw_pointer(pixels: &mut [u8], width: usize, height: usize, cursor_x: i32, cursor_y: i32) {
    let min_x = cursor_x.max(0) as usize;
    let min_y = cursor_y.max(0) as usize;
    let max_x = ((cursor_x + 18).min(width as i32 - 1)).max(0) as usize;
    let max_y = ((cursor_y + 24).min(height as i32 - 1)).max(0) as usize;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let local_x = x as f32 - cursor_x as f32 + 0.5;
            let local_y = y as f32 - cursor_y as f32 + 0.5;
            if point_in_polygon(local_x, local_y, &POINTER) {
                blend_pixel_slot(pixels, width, x, y, POINTER_COLOR_BGRA, 1.0);
            }
        }
    }

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let local_x = x as f32 - cursor_x as f32 + 0.5;
            let local_y = y as f32 - cursor_y as f32 + 0.5;
            let mut outline = f32::INFINITY;
            for index in 0..POINTER.len() {
                let a = POINTER[index];
                let b = POINTER[(index + 1) % POINTER.len()];
                outline = outline.min(distance_to_segment(local_x, local_y, a, b));
            }
            if outline <= 1.15 {
                blend_pixel_slot(pixels, width, x, y, POINTER_OUTLINE_BGRA, 0.96);
            }
        }
    }
}

fn point_in_polygon(px: f32, py: f32, polygon: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for current in 0..polygon.len() {
        let (x1, y1) = polygon[current];
        let (x2, y2) = polygon[previous];
        if (y1 > py) != (y2 > py) && px < (x2 - x1) * (py - y1) / (y2 - y1) + x1 {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn distance_to_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let length_squared = dx * dx + dy * dy;
    if length_squared == 0.0 {
        return (px - a.0).hypot(py - a.1);
    }
    let t = (((px - a.0) * dx + (py - a.1) * dy) / length_squared).clamp(0.0, 1.0);
    (px - (a.0 + t * dx)).hypot(py - (a.1 + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_draws_a_ring_around_the_pointer() {
        let width = 160;
        let height = 160;
        let mut with_halo = vec![0u8; width * height * 4];
        let mut without_halo = vec![0u8; width * height * 4];
        draw_cursor_overlay(&mut with_halo, width, height, Some((48, 48)), true);
        draw_cursor_overlay(&mut without_halo, width, height, Some((48, 48)), false);

        let ring_pixel = ((48 * width) + 70) * 4;
        assert!(with_halo[ring_pixel..ring_pixel + 3]
            .iter()
            .any(|byte| *byte > 0));
        assert_eq!(&without_halo[ring_pixel..ring_pixel + 3], &[0, 0, 0]);
    }

    #[test]
    fn overlay_is_safe_near_frame_edges() {
        let mut pixels = vec![0u8; 64 * 64 * 4];
        draw_cursor_overlay(&mut pixels, 64, 64, Some((0, 0)), true);
        draw_cursor_overlay(&mut pixels, 64, 64, Some((63, 63)), true);
        draw_cursor_overlay(&mut pixels, 64, 64, None, true);
    }

    #[test]
    fn a_short_frame_is_never_written_past_its_end() {
        let mut pixels = vec![0u8; 16];
        draw_cursor_overlay(&mut pixels, 64, 64, Some((32, 32)), true);
        assert_eq!(pixels.len(), 16);
    }
}
