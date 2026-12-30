use std::collections::HashMap;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::types::{Point, ScreenSize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasscodeKeypadLayout {
    pub column_x: [i32; 3],
    pub row_y: [i32; 4],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickerCoordinates {
    pub circle_x: i32,
    pub column_step: i32,
    pub first_y: i32,
    pub tray_y: i32,
    pub row_step: i32,
    pub cell_x: i32,
    pub cell_step: i32,
    pub cell_y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwipeCoordinates {
    pub x: i32,
    pub start_y: i32,
    pub end_y: i32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TikTokCoordinates {
    pub profile_tab: Point,
    pub home_tab: Point,
    pub account_switcher: Point,
    pub create: Point,
    pub upload: Point,
    pub select_multiple: Point,
    pub use_layout: Point,
    pub picker: PickerCoordinates,
    pub picker_next: Point,
    pub editor_next: Point,
    pub caption: Point,
    pub keyboard_back: Point,
    pub draft: Point,
    pub finish: Point,
    pub like: Point,
    pub save: Point,
    pub swipe: SwipeCoordinates,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCoordinates {
    pub name: String,
    pub display_name: String,
    pub product_types: Vec<String>,
    pub screen_size: ScreenSize,
    pub passcode_keypad: PasscodeKeypadLayout,
    pub tiktok: TikTokCoordinates,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoordinateProfileSummary {
    pub name: String,
    pub display_name: String,
    pub product_types: Vec<String>,
    pub screen_size: ScreenSize,
}

pub const DEFAULT_COORDINATE_PROFILE: &str = "iphone8";

pub const CALIBRATABLE_POINTS: &[&str] = &[
    "profileTab",
    "homeTab",
    "accountSwitcher",
    "create",
    "upload",
    "selectMultiple",
    "useLayout",
    "pickerNext",
    "editorNext",
    "caption",
    "keyboardBack",
    "draft",
    "finish",
    "like",
    "save",
];

pub fn point_label_vi(name: &str) -> &'static str {
    match name {
        "profileTab" => "TikTok: Tab Hồ sơ (Profile)",
        "homeTab" => "TikTok: Tab Trang chủ (Home)",
        "accountSwitcher" => "TikTok: Chuyển tài khoản",
        "create" => "TikTok: Nút Tạo mới (+)",
        "upload" => "TikTok: Tải lên (Upload)",
        "selectMultiple" => "TikTok: Chọn nhiều ảnh",
        "useLayout" => "TikTok: Dùng bố cục (Layout)",
        "pickerNext" => "TikTok: Chọn media · Tiếp",
        "editorNext" => "TikTok: Trình sửa · Tiếp",
        "caption" => "TikTok: Ô nhập mô tả (Caption)",
        "keyboardBack" => "TikTok: Đóng bàn phím / Quay lại",
        "draft" => "TikTok: Lưu nháp (Draft)",
        "finish" => "TikTok: Đăng bài (Post)",
        "like" => "TikTok: Nút Thích (Tim)",
        "save" => "TikTok: Nút Lưu (Bookmark)",
        _ => "Điểm chạm tùy chỉnh",
    }
}

pub fn iphone8_profile() -> DeviceCoordinates {
    DeviceCoordinates {
        name: "iphone8".into(),
        display_name: "iPhone 8 / SE (375×667)".into(),
        product_types: vec![
            "iPhone10,1".into(),
            "iPhone10,4".into(),
            "iPhone12,8".into(),
            "iPhone14,6".into(),
        ],
        screen_size: ScreenSize {
            width: 375,
            height: 667,
        },
        passcode_keypad: PasscodeKeypadLayout {
            column_x: [103, 191, 275],
            row_y: [220, 347, 425, 506],
        },
        tiktok: TikTokCoordinates {
            profile_tab: Point { x: 338, y: 656 },
            home_tab: Point { x: 38, y: 653 },
            account_switcher: Point { x: 185, y: 158 },
            create: Point { x: 187, y: 640 },
            upload: Point { x: 30, y: 635 },
            select_multiple: Point { x: 24, y: 618 },
            use_layout: Point { x: 24, y: 489 },
            picker: PickerCoordinates {
                circle_x: 106,
                column_step: 126,
                first_y: 482,
                tray_y: 360,
                row_step: 125,
                cell_x: 62,
                cell_step: 125,
                cell_y: 526,
            },
            picker_next: Point { x: 277, y: 617 },
            editor_next: Point { x: 277, y: 637 },
            caption: Point { x: 120, y: 236 },
            keyboard_back: Point { x: 22, y: 42 },
            draft: Point { x: 98, y: 630 },
            finish: Point { x: 277, y: 630 },
            like: Point { x: 345, y: 313 },
            save: Point { x: 345, y: 444 },
            swipe: SwipeCoordinates {
                x: 187,
                start_y: 550,
                end_y: 150,
                duration_ms: 450,
            },
        },
    }
}

pub fn iphone13_profile() -> DeviceCoordinates {
    DeviceCoordinates {
        name: "iphone13".into(),
        display_name: "iPhone 12 / 13 / 14 (390×844)".into(),
        product_types: vec![
            "iPhone13,2".into(),
            "iPhone14,5".into(),
            "iPhone14,7".into(),
        ],
        screen_size: ScreenSize {
            width: 390,
            height: 844,
        },
        passcode_keypad: PasscodeKeypadLayout {
            column_x: [107, 195, 283],
            row_y: [310, 420, 520, 620],
        },
        tiktok: TikTokCoordinates {
            profile_tab: Point { x: 352, y: 808 },
            home_tab: Point { x: 40, y: 808 },
            account_switcher: Point { x: 195, y: 110 },
            create: Point { x: 195, y: 804 },
            upload: Point { x: 320, y: 740 },
            select_multiple: Point { x: 28, y: 760 },
            use_layout: Point { x: 28, y: 620 },
            picker: PickerCoordinates {
                circle_x: 110,
                column_step: 130,
                first_y: 560,
                tray_y: 430,
                row_step: 130,
                cell_x: 65,
                cell_step: 130,
                cell_y: 610,
            },
            picker_next: Point { x: 295, y: 760 },
            editor_next: Point { x: 295, y: 785 },
            caption: Point { x: 125, y: 260 },
            keyboard_back: Point { x: 24, y: 60 },
            draft: Point { x: 102, y: 775 },
            finish: Point { x: 288, y: 775 },
            like: Point { x: 356, y: 440 },
            save: Point { x: 356, y: 580 },
            swipe: SwipeCoordinates {
                x: 195,
                start_y: 680,
                end_y: 200,
                duration_ms: 450,
            },
        },
    }
}

pub fn all_profiles() -> Vec<DeviceCoordinates> {
    vec![iphone8_profile(), iphone13_profile()]
}

pub fn coordinate_profiles() -> Vec<CoordinateProfileSummary> {
    all_profiles()
        .into_iter()
        .map(|p| CoordinateProfileSummary {
            name: p.name,
            display_name: p.display_name,
            product_types: p.product_types,
            screen_size: p.screen_size,
        })
        .collect()
}

pub fn profile_for_product_type(product_type: Option<&str>) -> Option<String> {
    let pt = product_type?;
    all_profiles()
        .into_iter()
        .find(|p| p.product_types.iter().any(|t| t == pt))
        .map(|p| p.name)
}

pub fn coordinates_for_profile(profile: Option<&str>) -> Result<DeviceCoordinates> {
    let key = profile.unwrap_or(DEFAULT_COORDINATE_PROFILE);
    all_profiles()
        .into_iter()
        .find(|p| p.name == key)
        .ok_or_else(|| anyhow!("Không tìm thấy cấu hình tọa độ '{}'", key))
}

impl TikTokCoordinates {
    pub fn get_point(&self, name: &str) -> Option<Point> {
        match name {
            "profileTab" => Some(self.profile_tab),
            "homeTab" => Some(self.home_tab),
            "accountSwitcher" => Some(self.account_switcher),
            "create" => Some(self.create),
            "upload" => Some(self.upload),
            "selectMultiple" => Some(self.select_multiple),
            "useLayout" => Some(self.use_layout),
            "pickerNext" => Some(self.picker_next),
            "editorNext" => Some(self.editor_next),
            "caption" => Some(self.caption),
            "keyboardBack" => Some(self.keyboard_back),
            "draft" => Some(self.draft),
            "finish" => Some(self.finish),
            "like" => Some(self.like),
            "save" => Some(self.save),
            _ => None,
        }
    }

    pub fn set_point(&mut self, name: &str, point: Point) -> bool {
        match name {
            "profileTab" => self.profile_tab = point,
            "homeTab" => self.home_tab = point,
            "accountSwitcher" => self.account_switcher = point,
            "create" => self.create = point,
            "upload" => self.upload = point,
            "selectMultiple" => self.select_multiple = point,
            "useLayout" => self.use_layout = point,
            "pickerNext" => self.picker_next = point,
            "editorNext" => self.editor_next = point,
            "caption" => self.caption = point,
            "keyboardBack" => self.keyboard_back = point,
            "draft" => self.draft = point,
            "finish" => self.finish = point,
            "like" => self.like = point,
            "save" => self.save = point,
            _ => return false,
        }
        true
    }
}

pub fn resolve_device_coordinates(
    profile: Option<&str>,
    overrides: Option<&HashMap<String, Point>>,
) -> Result<DeviceCoordinates> {
    let mut base = coordinates_for_profile(profile)?;
    if let Some(map) = overrides {
        for &name in CALIBRATABLE_POINTS {
            if let Some(&pt) = map.get(name) {
                base.tiktok.set_point(name, pt);
            }
        }
    }
    Ok(base)
}

pub fn validate_coordinate_overrides(
    overrides: &HashMap<String, Point>,
    profile: Option<&str>,
) -> Result<HashMap<String, Point>> {
    let base = coordinates_for_profile(profile)?;
    let ScreenSize { width, height } = base.screen_size;
    let mut clean = HashMap::new();
    for (key, pt) in overrides {
        if !CALIBRATABLE_POINTS.contains(&key.as_str()) {
            return Err(anyhow!("Điểm chạm '{}' không hợp lệ", key));
        }
        if pt.x < 0 || pt.y < 0 || pt.x > width || pt.y > height {
            return Err(anyhow!(
                "Tọa độ {} ({}, {}) nằm ngoài màn hình {}×{}",
                key,
                pt.x,
                pt.y,
                width,
                height
            ));
        }
        clean.insert(key.clone(), *pt);
    }
    Ok(clean)
}

/// Tọa độ phím số trên màn hình khóa iOS (1-9 dạng lưới 3×3, 0 ở giữa hàng dưới).
pub fn passcode_digit_point(digit: u8, layout: &PasscodeKeypadLayout) -> Point {
    if digit == 0 {
        return Point {
            x: layout.column_x[1],
            y: layout.row_y[3],
        };
    }
    let idx = (digit - 1) as usize;
    Point {
        x: layout.column_x[idx % 3],
        y: layout.row_y[idx / 3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passcode_digit_positions_match_ios_keypad() {
        let layout = iphone8_profile().passcode_keypad;
        assert_eq!(passcode_digit_point(1, &layout), Point { x: 103, y: 220 });
        assert_eq!(passcode_digit_point(5, &layout), Point { x: 191, y: 347 });
        assert_eq!(passcode_digit_point(9, &layout), Point { x: 275, y: 425 });
        assert_eq!(passcode_digit_point(0, &layout), Point { x: 191, y: 506 });
    }

    #[test]
    fn validates_coordinate_overrides_bounds() {
        let mut ok = HashMap::new();
        ok.insert("like".into(), Point { x: 340, y: 300 });
        assert!(validate_coordinate_overrides(&ok, Some("iphone8")).is_ok());

        let mut bad = HashMap::new();
        bad.insert("like".into(), Point { x: 999, y: 300 });
        assert!(validate_coordinate_overrides(&bad, Some("iphone8")).is_err());

        let mut unknown = HashMap::new();
        unknown.insert("bogus".into(), Point { x: 10, y: 10 });
        assert!(validate_coordinate_overrides(&unknown, Some("iphone8")).is_err());
    }
}
