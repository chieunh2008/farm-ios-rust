use anyhow::{Context, Result};
use image::GenericImageView;

use crate::types::Point;

/// Kiểm tra xem ô chọn màu đỏ (Select multiple / Use layout) trên TikTok có đang bật hay không
/// bằng cách đọc mẫu pixel quanh tọa độ điểm chạm trên ảnh chụp màn hình PNG.
pub fn is_red_checkbox_checked(png_bytes: &[u8], point: Point, scale: f64) -> Result<bool> {
    let img = image::load_from_memory(png_bytes).context("Không giải mã được ảnh chụp màn hình")?;
    let (w, h) = img.dimensions();
    let cx = ((point.x as f64) * scale).round() as i32;
    let cy = ((point.y as f64) * scale).round() as i32;
    let radius = (4.0 * scale).round().max(2.0) as i32;

    let mut red_hits = 0usize;
    let mut total = 0usize;

    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let px = cx + dx;
            let py = cy + dy;
            if px < 0 || py < 0 || (px as u32) >= w || (py as u32) >= h {
                continue;
            }
            let rgba = img.get_pixel(px as u32, py as u32).0;
            let (r, g, b) = (rgba[0] as i32, rgba[1] as i32, rgba[2] as i32);
            total += 1;
            // Màu đỏ hồng đặc trưng của nút TikTok (#FE2C55)
            if r > 180 && (r - g) > 70 && (r - b) > 50 {
                red_hits += 1;
            }
        }
    }

    Ok(total > 0 && (red_hits * 100 / total) >= 20)
}
