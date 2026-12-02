use std::sync::atomic::AtomicBool;

use image::{Rgb, RgbImage};

use super::{MAX_DECODE_PIXELS, VideoError, check_cancelled};

const FLAT_LUMA_RANGE: i32 = 14;
const EDGE_LUMA_RANGE: i32 = 25;
const DENOISE_LIMIT: i32 = 4;
const SHARPEN_LIMIT: i32 = 8;

/// Reduce faint luma noise on flat areas and sharpen existing edges slightly.
/// The image is copied at its input dimensions. No pixels are moved and no
/// model, external process, or network access is used.
pub fn enhance_invoice_image(
    image: &RgbImage,
    cancel: &AtomicBool,
) -> Result<RgbImage, VideoError> {
    check_cancelled(cancel)?;
    let (width, height) = image.dimensions();
    if u64::from(width) * u64::from(height) > MAX_DECODE_PIXELS {
        return Err(VideoError::EnhancementLimit);
    }

    let mut enhanced = image.clone();
    if width < 3 || height < 3 {
        check_cancelled(cancel)?;
        return Ok(enhanced);
    }
    // Leave the outer edge alone where there is no full neighborhood.
    for y in 1..height - 1 {
        check_cancelled(cancel)?;
        for x in 1..width - 1 {
            let center = *image.get_pixel(x, y);
            let neighbors = [
                luma(image.get_pixel(x - 1, y)),
                luma(image.get_pixel(x + 1, y)),
                luma(image.get_pixel(x, y - 1)),
                luma(image.get_pixel(x, y + 1)),
            ];
            let delta = luma_adjustment(luma(&center), neighbors);
            if delta != 0 {
                // Shift every channel by the same amount, limited by the first
                // channel that would clip, so colored ink retains its color.
                let [red, green, blue] = center.0.map(i32::from);
                let delta = delta.clamp(-red.min(green).min(blue), 255 - red.max(green).max(blue));
                *enhanced.get_pixel_mut(x, y) =
                    Rgb(center.0.map(|value| (i32::from(value) + delta) as u8));
            }
        }
    }
    check_cancelled(cancel)?;
    Ok(enhanced)
}

fn luma(pixel: &Rgb<u8>) -> i32 {
    let [red, green, blue] = pixel.0.map(i32::from);
    (77 * red + 150 * green + 29 * blue + 128) >> 8
}

fn luma_adjustment(center: i32, [left, right, above, below]: [i32; 4]) -> i32 {
    let low = center.min(left).min(right).min(above).min(below);
    let high = center.max(left).max(right).max(above).max(below);
    let residual = center - (left + right + above + below + 2) / 4;

    let delta = match high - low {
        0..=FLAT_LUMA_RANGE => {
            // Matching pixels on opposite sides can be a faint line. Keep it.
            let matches = |neighbor: i32| (neighbor - center).abs() <= 2;
            if (matches(left) && matches(right)) || (matches(above) && matches(below)) {
                0
            } else {
                (-residual / 2).clamp(-DENOISE_LIMIT, DENOISE_LIMIT)
            }
        }
        EDGE_LUMA_RANGE.. => (residual / 2).clamp(-SHARPEN_LIMIT, SHARPEN_LIMIT),
        _ => 0,
    };
    // Keep the result inside its original neighborhood's luma range.
    delta.clamp(low - center, high - center)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduces_synthetic_paper_noise_at_original_dimensions() {
        let image = RgbImage::from_fn(17, 13, |x, y| {
            Rgb([if (x + y) % 2 == 0 { 213 } else { 203 }; 3])
        });
        let original = image.clone();
        let enhanced = enhance_invoice_image(&image, &AtomicBool::new(false)).unwrap();
        let deviation = |image: &RgbImage| -> u32 {
            image
                .pixels()
                .map(|pixel| u32::from(pixel[0].abs_diff(208)))
                .sum()
        };
        assert_eq!(image, original);
        assert_eq!(enhanced.dimensions(), original.dimensions());
        assert!(deviation(&enhanced) < deviation(&original));
        for (x, y) in [(0, 0), (16, 4), (10, 12), (6, 0)] {
            assert_eq!(enhanced.get_pixel(x, y), original.get_pixel(x, y));
        }
    }

    #[test]
    fn preserves_faint_lines_and_existing_ink_location() {
        let image = RgbImage::from_fn(13, 9, |x, _| match x {
            3 => Rgb([179, 188, 197]),
            9 => Rgb([17, 42, 85]),
            _ => Rgb([200; 3]),
        });
        assert_eq!(
            enhance_invoice_image(&image, &AtomicBool::new(false)).unwrap(),
            image
        );
    }

    #[test]
    fn sharpens_synthetic_soft_edge_with_bounded_black_and_white_levels() {
        let values = [0, 0, 50, 190, 255, 255];
        let image = RgbImage::from_fn(values.len() as u32, 5, |x, _| Rgb([values[x as usize]; 3]));
        let enhanced = enhance_invoice_image(&image, &AtomicBool::new(false)).unwrap();
        assert_eq!(enhanced.get_pixel(1, 2), &Rgb([0; 3]));
        assert_eq!(enhanced.get_pixel(4, 2), &Rgb([255; 3]));
        assert!((42..50).contains(&enhanced.get_pixel(2, 2)[0]));
        assert!((191..=198).contains(&enhanced.get_pixel(3, 2)[0]));

        let colored = RgbImage::from_fn(values.len() as u32, 5, |x, _| match x {
            2 => Rgb([0, 79, 31]),
            3 => Rgb([255, 151, 222]),
            _ => Rgb([values[x as usize]; 3]),
        });
        let enhanced = enhance_invoice_image(&colored, &AtomicBool::new(false)).unwrap();
        assert_eq!(enhanced.get_pixel(2, 2), colored.get_pixel(2, 2));
        assert_eq!(enhanced.get_pixel(3, 2), colored.get_pixel(3, 2));
    }

    #[test]
    fn handles_small_inputs_and_cancel() {
        let image = RgbImage::from_pixel(2, 7, Rgb([0, 100, 255]));
        assert_eq!(
            enhance_invoice_image(&image, &AtomicBool::new(false)).unwrap(),
            image
        );
        assert!(matches!(
            enhance_invoice_image(&image, &AtomicBool::new(true)),
            Err(VideoError::Cancelled)
        ));
    }
}
