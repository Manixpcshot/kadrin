use std::mem::size_of;
use std::ptr;

use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC, HBITMAP, HGDIOBJ, HMONITOR, MONITORINFO, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[derive(Clone, Debug)]
pub struct Monitor {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub label: String,
}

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
        let width = info.rcMonitor.right - info.rcMonitor.left;
        let height = info.rcMonitor.bottom - info.rcMonitor.top;
        monitors.push(Monitor {
            left: info.rcMonitor.left,
            top: info.rcMonitor.top,
            width,
            height,
            label: format!(
                "Display {} — {}×{}",
                monitors.len() + 1,
                width,
                height
            ),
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
        if monitor.width <= 0 || monitor.height <= 0 {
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

    pub fn cursor_position(&self) -> Option<(i32, i32)> {
        let mut point = windows::Win32::Foundation::POINT { x: 0, y: 0 };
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

const HALO_COLOR_BGRA: [u8; 3] = [212, 234, 94];
const HALO_INNER_RADIUS: f32 = 20.0;
const HALO_OUTER_RADIUS: f32 = 25.0;
const HALO_GLOW_RADIUS: f32 = 36.0;

/// Draws a software cursor and an optional teal halo into a BGRA frame.
/// Keeping this in the frame pipeline makes the halo part of the MP4 itself.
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
    let radius = HALO_GLOW_RADIUS.ceil() as i32;
    let min_x = (cursor_x - radius).max(0) as usize;
    let max_x = ((cursor_x + radius + 1).min(width as i32)).max(0) as usize;
    let min_y = (cursor_y - radius).max(0) as usize;
    let max_y = ((cursor_y + radius + 1).min(height as i32)).max(0) as usize;

    for y in min_y..max_y {
        for x in min_x..max_x {
            let dx = x as f32 - cursor_x as f32;
            let dy = y as f32 - cursor_y as f32;
            let distance = (dx * dx + dy * dy).sqrt();
            if distance > HALO_GLOW_RADIUS {
                continue;
            }

            let ring = smoothstep(HALO_INNER_RADIUS - 1.0, HALO_INNER_RADIUS + 1.0, distance)
                * (1.0
                    - smoothstep(
                        HALO_OUTER_RADIUS - 1.0,
                        HALO_OUTER_RADIUS + 1.0,
                        distance,
                    ));
            let glow = if distance > HALO_OUTER_RADIUS {
                (1.0
                    - smoothstep(
                        HALO_OUTER_RADIUS,
                        HALO_GLOW_RADIUS,
                        distance,
                    )) * 0.24
            } else {
                0.0
            };
            let alpha = (ring * 0.92 + glow).clamp(0.0, 1.0);
            if alpha > 0.0 {
                blend_pixel(pixels, width, x, y, HALO_COLOR_BGRA, alpha);
            }
        }
    }
}

fn draw_pointer(pixels: &mut [u8], width: usize, height: usize, cursor_x: i32, cursor_y: i32) {
    const POINTER: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 18.0),
        (4.6, 14.1),
        (8.6, 22.0),
        (12.7, 20.0),
        (8.7, 12.6),
        (16.0, 12.6),
    ];

    let min_x = cursor_x.max(0) as usize;
    let min_y = cursor_y.max(0) as usize;
    let max_x = ((cursor_x + 18).min(width as i32 - 1)).max(0) as usize;
    let max_y = ((cursor_y + 24).min(height as i32 - 1)).max(0) as usize;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let local_x = x as f32 - cursor_x as f32 + 0.5;
            let local_y = y as f32 - cursor_y as f32 + 0.5;
            if point_in_polygon(local_x, local_y, &POINTER) {
                blend_pixel(pixels, width, x, y, [255, 255, 255], 1.0);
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
                blend_pixel(pixels, width, x, y, [12, 18, 28], 0.96);
            }
        }
    }
}

fn blend_pixel(pixels: &mut [u8], width: usize, x: usize, y: usize, color: [u8; 3], alpha: f32) {
    let index = (y * width + x) * 4;
    if index + 3 >= pixels.len() {
        return;
    }
    for channel in 0..3 {
        let destination = f32::from(pixels[index + channel]);
        pixels[index + channel] = (color[channel] as f32 * alpha + destination * (1.0 - alpha))
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    pixels[index + 3] = 255;
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn point_in_polygon(x: f32, y: f32, polygon: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for current in 0..polygon.len() {
        let (xi, yi) = polygon[current];
        let (xj, yj) = polygon[previous];
        if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi) {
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
    fn halo_changes_pixels_only_when_enabled() {
        let width = 96;
        let height = 96;
        let mut with_halo = vec![0u8; width * height * 4];
        let mut without_halo = vec![0u8; width * height * 4];

        draw_cursor_overlay(&mut with_halo, width, height, Some((48, 48)), true);
        draw_cursor_overlay(&mut without_halo, width, height, Some((48, 48)), false);

        let ring_pixel = ((48 * width) + 70) * 4;
        assert!(with_halo[ring_pixel..ring_pixel + 3].iter().any(|byte| *byte > 0));
        assert_eq!(without_halo[ring_pixel], 0);
        assert_eq!(without_halo[ring_pixel + 1], 0);
        assert_eq!(without_halo[ring_pixel + 2], 0);
    }

    #[test]
    fn overlay_is_safe_near_frame_edges() {
        let mut pixels = vec![0u8; 8 * 8 * 4];
        draw_cursor_overlay(&mut pixels, 8, 8, Some((0, 0)), true);
        draw_cursor_overlay(&mut pixels, 8, 8, Some((7, 7)), true);
        draw_cursor_overlay(&mut pixels, 8, 8, None, true);
    }
}
