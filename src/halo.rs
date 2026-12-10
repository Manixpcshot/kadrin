//! Cursor-halo maths, kept pure so the frame pipeline is deterministic and
//! testable. `capture.rs` feeds it real BGRA frames; nothing here calls Windows.

pub const HALO_INNER_RADIUS: f32 = 20.0;
pub const HALO_OUTER_RADIUS: f32 = 25.0;
pub const HALO_GLOW_RADIUS: f32 = 36.0;

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    if (edge1 - edge0).abs() < f32::EPSILON {
        return if value < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Blends `color` into a BGRA frame at (`x`, `y`) with straight alpha.
/// Out-of-bounds writes are ignored, which keeps overlays safe at frame edges.
pub fn blend_pixel_slot(
    pixels: &mut [u8],
    width: usize,
    x: usize,
    y: usize,
    color: [u8; 3],
    alpha: f32,
) {
    let Some(index) = (y * width).checked_add(x).map(|slot| slot * 4) else {
        return;
    };
    if index + 3 >= pixels.len() {
        return;
    }
    let alpha = alpha.clamp(0.0, 1.0);
    let inverse = 1.0 - alpha;
    for channel in 0..3 {
        let existing = f32::from(pixels[index + channel]);
        let target = f32::from(color[channel]);
        pixels[index + channel] = (existing * inverse + target * alpha).round() as u8;
    }
}

/// Opacity of the halo at a distance from the pointer: a hollow ring with a
/// soft outward glow, so the pointer itself stays readable.
pub fn halo_alpha(distance: f32) -> f32 {
    if distance > HALO_GLOW_RADIUS {
        return 0.0;
    }
    let ring = smoothstep(HALO_INNER_RADIUS - 1.0, HALO_INNER_RADIUS + 1.0, distance)
        * (1.0 - smoothstep(HALO_OUTER_RADIUS - 1.0, HALO_OUTER_RADIUS + 1.0, distance));
    let glow = if distance > HALO_OUTER_RADIUS {
        (1.0 - smoothstep(HALO_OUTER_RADIUS, HALO_GLOW_RADIUS, distance)) * 0.24
    } else {
        0.0
    };
    (ring * 0.92 + glow).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_is_hollow_in_the_middle() {
        assert!(halo_alpha(0.0) < 0.02, "centre stays clear for the pointer");
        assert!(
            halo_alpha(22.5) > 0.8,
            "the brightest band sits on the ring"
        );
    }

    #[test]
    fn the_halo_fades_out_completely() {
        assert!(halo_alpha(HALO_GLOW_RADIUS + 0.5) < 0.001);
        assert!(halo_alpha(HALO_OUTER_RADIUS + 6.0) < 0.25);
    }

    #[test]
    fn blending_keeps_channels_in_range() {
        let mut pixels = vec![255u8; 4];
        blend_pixel_slot(&mut pixels, 1, 0, 0, [0, 0, 0], 0.5);
        assert_eq!(&pixels[..3], &[128, 128, 128]);
    }

    #[test]
    fn blending_out_of_bounds_is_a_no_op() {
        let mut pixels = vec![10u8; 8];
        blend_pixel_slot(&mut pixels, 1, 4, 0, [255, 255, 255], 1.0);
        assert_eq!(pixels, vec![10u8; 8]);
    }
}
