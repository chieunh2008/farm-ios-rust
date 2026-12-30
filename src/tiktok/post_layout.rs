use crate::devices::coordinates::PickerCoordinates;
use crate::types::Point;

/// Tính danh sách tọa độ vòng tròn chọn ảnh trong thư viện Photos Recents của TikTok
/// khi đăng bài dạng slideshow nhiều ảnh.
pub fn recent_picker_targets(
    asset_count: usize,
    select_count: usize,
    picker: &PickerCoordinates,
) -> Vec<Point> {
    let mut points = Vec::with_capacity(select_count);
    let total_rows = asset_count.div_ceil(3);
    for idx in 0..select_count {
        let cell_index = asset_count.saturating_sub(1).saturating_sub(idx);
        let col = (cell_index % 3) as i32;
        let row_from_bottom = total_rows.saturating_sub(1).saturating_sub(cell_index / 3) as i32;
        let base_y = if idx == 0 {
            picker.first_y
        } else {
            picker.tray_y
        };
        points.push(Point {
            x: picker.circle_x + col * picker.column_step,
            y: base_y - row_from_bottom * picker.row_step,
        });
    }
    points
}
