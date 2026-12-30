//! Humanizer — mô phỏng thao tác giống người dùng thật:
//! - Trễ ngẫu nhiên phân phối chuẩn (70%–130% thời gian gốc)
//! - Điểm chạm lệch ngẫu nhiên nhẹ (≤ 6px) và thời gian giữ 60–160ms
//! - Vuốt theo đường cong Bezier bậc 2 có gia tốc tự nhiên (400–550ms)
//! - Gõ mô tả (caption) theo từng cụm 1–6 ký tự kèm nhịp nghỉ ngẫu nhiên
//!
//! Tắt bằng biến môi trường: `HUMANIZER=off`

use std::f64::consts::PI;

use crate::types::Point;

#[derive(Debug, Clone)]
pub struct HumanizerConfig {
    pub enabled: bool,
    pub delay_max_multiplier: f64,
    pub delay_jitter_std_dev: f64,
    pub delay_min_floor_multiplier: f64,
    pub tap_max_offset_px: f64,
    pub tap_duration_min_ms: u64,
    pub tap_duration_max_ms: u64,
    pub swipe_start_jitter_max_px: f64,
    pub swipe_end_jitter_max_px: f64,
    pub swipe_control_max_dev_px: f64,
    pub swipe_duration_min_ms: u64,
    pub swipe_duration_max_ms: u64,
    pub swipe_steps: usize,
    pub typing_delay_min_ms: u64,
    pub typing_delay_max_ms: u64,
    pub typing_pause_chance: f64,
    pub typing_pause_min_ms: u64,
    pub typing_pause_max_ms: u64,
}

impl Default for HumanizerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            delay_max_multiplier: 1.3,
            delay_jitter_std_dev: 0.15,
            delay_min_floor_multiplier: 0.7,
            tap_max_offset_px: 6.0,
            tap_duration_min_ms: 60,
            tap_duration_max_ms: 160,
            swipe_start_jitter_max_px: 4.0,
            swipe_end_jitter_max_px: 6.0,
            swipe_control_max_dev_px: 8.0,
            swipe_duration_min_ms: 400,
            swipe_duration_max_ms: 550,
            swipe_steps: 8,
            typing_delay_min_ms: 40,
            typing_delay_max_ms: 120,
            typing_pause_chance: 0.08,
            typing_pause_min_ms: 300,
            typing_pause_max_ms: 800,
        }
    }
}

impl HumanizerConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(val) = std::env::var("HUMANIZER") {
            if val.eq_ignore_ascii_case("off") || val == "0" || val.eq_ignore_ascii_case("false") {
                cfg.enabled = false;
            }
        }
        cfg
    }
}

/// Bộ sinh số giả ngẫu nhiên LCG đồng bộ với bản gốc để kiểm thử xác định (deterministic).
pub struct SeededRng {
    state: u32,
}

impl SeededRng {
    pub fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    pub fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.state as f64) / 4_294_967_296.0
    }
}

fn gaussian_random<F: FnMut() -> f64>(rng: &mut F, mean: f64, stddev: f64) -> f64 {
    let u1 = rng().max(1e-12);
    let u2 = rng();
    let mag = (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos();
    mean + stddev * mag
}

pub fn human_delay<F: FnMut() -> f64>(cfg: &HumanizerConfig, base_ms: u64, rng: &mut F) -> u64 {
    if !cfg.enabled {
        return base_ms;
    }
    let base = base_ms as f64;
    let std_dev = base * cfg.delay_jitter_std_dev;
    let min_allowed = base * cfg.delay_min_floor_multiplier;
    let max_allowed = base * cfg.delay_max_multiplier;
    let mut jittered = gaussian_random(rng, base, std_dev).max(min_allowed);
    if jittered > max_allowed {
        jittered = min_allowed + rng() * (max_allowed - min_allowed);
    }
    jittered.round().max(0.0) as u64
}

pub fn jitter_tap_point<F: FnMut() -> f64>(
    cfg: &HumanizerConfig,
    target_x: i32,
    target_y: i32,
    screen_width: i32,
    screen_height: i32,
    rng: &mut F,
) -> Point {
    if !cfg.enabled {
        return Point {
            x: target_x.clamp(0, screen_width),
            y: target_y.clamp(0, screen_height),
        };
    }
    let max_off = cfg.tap_max_offset_px;
    let dx = gaussian_random(rng, 0.0, max_off / 2.0).clamp(-max_off, max_off);
    let dy = gaussian_random(rng, 0.0, max_off / 2.0).clamp(-max_off, max_off);
    Point {
        x: ((target_x as f64 + dx).round() as i32).clamp(0, screen_width),
        y: ((target_y as f64 + dy).round() as i32).clamp(0, screen_height),
    }
}

pub fn press_duration<F: FnMut() -> f64>(cfg: &HumanizerConfig, rng: &mut F) -> u64 {
    if !cfg.enabled {
        return 100;
    }
    let span = (cfg.tap_duration_max_ms - cfg.tap_duration_min_ms) as f64;
    cfg.tap_duration_min_ms + (rng() * span).round() as u64
}

/// Sinh quỹ đạo vuốt theo đường cong Bezier bậc 2 trả về danh sách `(x, y, duration_ms)`.
pub fn bezier_swipe_sequence<F: FnMut() -> f64>(
    cfg: &HumanizerConfig,
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
    screen_width: i32,
    screen_height: i32,
    fallback_duration_ms: u64,
    rng: &mut F,
) -> Vec<(i32, i32, u64)> {
    if !cfg.enabled {
        return vec![
            (start_x, start_y, 0),
            (end_x, end_y, fallback_duration_ms),
        ];
    }

    let sj = cfg.swipe_start_jitter_max_px;
    let ej = cfg.swipe_end_jitter_max_px;
    let p0x = (start_x as f64 + (rng() * 2.0 - 1.0) * sj).clamp(0.0, screen_width as f64);
    let p0y = (start_y as f64 + (rng() * 2.0 - 1.0) * sj).clamp(0.0, screen_height as f64);
    let p2x = (end_x as f64 + (rng() * 2.0 - 1.0) * ej).clamp(0.0, screen_width as f64);
    let p2y = (end_y as f64 + (rng() * 2.0 - 1.0) * ej).clamp(0.0, screen_height as f64);

    let mid_x = (p0x + p2x) / 2.0;
    let mid_y = (p0y + p2y) / 2.0;
    let dev = cfg.swipe_control_max_dev_px;
    let p1x = (mid_x + (rng() * 2.0 - 1.0) * dev).clamp(0.0, screen_width as f64);
    let p1y = (mid_y + (rng() * 2.0 - 1.0) * dev).clamp(0.0, screen_height as f64);

    let steps = cfg.swipe_steps.max(2);
    let total_dur = cfg.swipe_duration_min_ms
        + (rng() * (cfg.swipe_duration_max_ms - cfg.swipe_duration_min_ms) as f64).round() as u64;
    let step_dur = (total_dur / steps as u64).max(16);

    let mut out = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        // Easing smoothstep nhẹ để tốc độ đầu/cuối tự nhiên hơn
        let u = t * t * (3.0 - 2.0 * t);
        let one_minus = 1.0 - u;
        let x = one_minus * one_minus * p0x + 2.0 * one_minus * u * p1x + u * u * p2x;
        let y = one_minus * one_minus * p0y + 2.0 * one_minus * u * p1y + u * u * p2y;
        out.push((
            (x.round() as i32).clamp(0, screen_width),
            (y.round() as i32).clamp(0, screen_height),
            if i == 0 { 0 } else { step_dur },
        ));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypingChunk {
    pub text: String,
    pub delay_ms: u64,
}

/// Chia caption thành các cụm 1–6 ký tự (tách riêng dấu cách) với độ trễ tự nhiên.
pub fn typing_plan<F: FnMut() -> f64>(
    cfg: &HumanizerConfig,
    text: &str,
    rng: &mut F,
) -> Vec<TypingChunk> {
    if !cfg.enabled || text.is_empty() {
        return vec![TypingChunk {
            text: text.to_string(),
            delay_ms: 0,
        }];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut chunks = Vec::new();
    let mut idx = 0;
    while idx < chars.len() {
        let chunk_str = if chars[idx].is_whitespace() {
            let s = chars[idx].to_string();
            idx += 1;
            s
        } else {
            let len = (1 + (rng() * 6.0).floor() as usize).clamp(1, 6);
            let mut end = (idx + len).min(chars.len());
            for j in idx..end {
                if chars[j].is_whitespace() {
                    end = j;
                    break;
                }
            }
            if end == idx {
                end = idx + 1;
            }
            let s: String = chars[idx..end].iter().collect();
            idx = end;
            s
        };

        let mut delay = cfg.typing_delay_min_ms
            + (rng() * (cfg.typing_delay_max_ms - cfg.typing_delay_min_ms) as f64).round() as u64;
        if rng() < cfg.typing_pause_chance {
            delay += cfg.typing_pause_min_ms
                + (rng() * (cfg.typing_pause_max_ms - cfg.typing_pause_min_ms) as f64).round()
                    as u64;
        }
        chunks.push(TypingChunk {
            text: chunk_str,
            delay_ms: delay,
        });
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_humanizer_returns_exact_values() {
        let mut cfg = HumanizerConfig::default();
        cfg.enabled = false;
        let mut rng = SeededRng::new(42);
        assert_eq!(human_delay(&cfg, 1000, &mut || rng.next_f64()), 1000);
        assert_eq!(
            jitter_tap_point(&cfg, 120, 240, 375, 667, &mut || rng.next_f64()),
            Point { x: 120, y: 240 }
        );
        assert_eq!(press_duration(&cfg, &mut || rng.next_f64()), 100);
    }

    #[test]
    fn enabled_humanizer_respects_bounds_and_preserves_caption() {
        let cfg = HumanizerConfig::default();
        let mut rng = SeededRng::new(1337);
        for _ in 0..50 {
            let d = human_delay(&cfg, 1000, &mut || rng.next_f64());
            assert!((700..=1300).contains(&d));
            let pt = jitter_tap_point(&cfg, 180, 300, 375, 667, &mut || rng.next_f64());
            assert!((pt.x - 180).abs() <= 6 && (pt.y - 300).abs() <= 6);
        }
        let caption = "Xin chào TikTok Farm Rust! #automation";
        let plan = typing_plan(&cfg, caption, &mut || rng.next_f64());
        let rebuilt: String = plan.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(rebuilt, caption);
        assert!(plan.len() > 3);
    }
}
