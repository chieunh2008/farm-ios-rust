use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Personality {
    Skimmer,
    Casual,
    Engaged,
}

impl Personality {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "skimmer" => Some(Self::Skimmer),
            "casual" => Some(Self::Casual),
            "engaged" => Some(Self::Engaged),
            _ => None,
        }
    }

    pub fn label_vi(&self) -> &'static str {
        match self {
            Self::Skimmer => "Lướt nhanh (Skimmer)",
            Self::Casual => "Tự nhiên (Casual)",
            Self::Engaged => "Tương tác cao (Engaged)",
        }
    }

    pub fn config(&self) -> ProfileConfig {
        match self {
            Self::Skimmer => ProfileConfig {
                watch_min_ms: 1500,
                watch_max_ms: 4000,
                like_chance: 0.08,
                save_chance: 0.02,
                linger_chance: 0.05,
                linger_min_ms: 4000,
                linger_max_ms: 8000,
            },
            Self::Casual => ProfileConfig {
                watch_min_ms: 4000,
                watch_max_ms: 9000,
                like_chance: 0.18,
                save_chance: 0.06,
                linger_chance: 0.10,
                linger_min_ms: 8000,
                linger_max_ms: 15000,
            },
            Self::Engaged => ProfileConfig {
                watch_min_ms: 8000,
                watch_max_ms: 18000,
                like_chance: 0.35,
                save_chance: 0.15,
                linger_chance: 0.20,
                linger_min_ms: 15000,
                linger_max_ms: 30000,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ProfileConfig {
    pub watch_min_ms: u64,
    pub watch_max_ms: u64,
    pub like_chance: f64,
    pub save_chance: f64,
    pub linger_chance: f64,
    pub linger_min_ms: u64,
    pub linger_max_ms: u64,
}

fn between<F: FnMut() -> f64>(min: u64, max: u64, rng: &mut F) -> u64 {
    min + ((max - min) as f64 * rng()).round() as u64
}

pub fn pick_watch_duration_ms<F: FnMut() -> f64>(profile: &ProfileConfig, rng: &mut F) -> u64 {
    between(profile.watch_min_ms, profile.watch_max_ms, rng)
}

pub fn decide_linger<F: FnMut() -> f64>(profile: &ProfileConfig, rng: &mut F) -> (bool, u64) {
    if rng() < profile.linger_chance {
        (true, between(profile.linger_min_ms, profile.linger_max_ms, rng))
    } else {
        (false, 0)
    }
}

pub fn decide_like<F: FnMut() -> f64>(profile: &ProfileConfig, rng: &mut F) -> bool {
    rng() < profile.like_chance
}

pub fn decide_save<F: FnMut() -> f64>(profile: &ProfileConfig, rng: &mut F) -> bool {
    rng() < profile.save_chance
}
