use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::tiktok::doomscroll_profile::Personality;
use crate::types::{ScheduleTiming, TaskEnvelope, TaskRetryPolicy};

pub const TIKTOK_PLUGIN_ID: &str = "com.git-agni.tiktok";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub tasks: Vec<TaskMetadata>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskMetadata {
    pub r#type: String,
    pub version: i32,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoomscrollPayload {
    pub duration_minutes: u32,
    pub personality: Personality,
    pub like_enabled: bool,
    pub save_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostMediaItem {
    pub asset_id: String,
    pub name: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostPayload {
    pub media: Vec<PostMediaItem>,
    pub destination: String, // "draft" | "publish"
    pub account: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music_url: Option<String>,
    #[serde(default)]
    pub recurring_publish_confirmed: bool,
}

/// Quản lý plugin và xác thực hợp đồng phiên bản (taskVersion) của từng tác vụ.
#[derive(Clone, Default)]
pub struct PluginRegistry;

impl PluginRegistry {
    pub fn new() -> Self {
        Self
    }

    pub fn list(&self) -> Vec<PluginInfo> {
        vec![PluginInfo {
            id: TIKTOK_PLUGIN_ID.into(),
            version: "0.1.0".into(),
            display_name: "Tự động hóa TikTok".into(),
            tasks: vec![
                TaskMetadata {
                    r#type: "doomscroll".into(),
                    version: 1,
                    display_name: "Lướt TikTok tự động (Doomscroll)".into(),
                },
                TaskMetadata {
                    r#type: "post".into(),
                    version: 1,
                    display_name: "Đăng bài TikTok (Video / Ảnh)".into(),
                },
            ],
        }]
    }

    /// Xác thực và chuẩn hóa payload của tác vụ trước khi lưu lịch trình.
    pub fn validate_task(&self, envelope: &TaskEnvelope, timing: &ScheduleTiming) -> Result<Value> {
        if envelope.plugin_id != TIKTOK_PLUGIN_ID {
            return Err(anyhow!("Plugin '{}' chưa được cài đặt", envelope.plugin_id));
        }
        match (envelope.task_type.as_str(), envelope.task_version) {
            ("doomscroll", 1) => {
                let mut payload: DoomscrollPayload = serde_json::from_value(envelope.payload.clone())
                    .map_err(|e| anyhow!("Dữ liệu cấu hình lướt TikTok không hợp lệ: {}", e))?;
                if payload.duration_minutes < 1 || payload.duration_minutes > 180 {
                    return Err(anyhow!("Thời lượng lướt phải từ 1 đến 180 phút"));
                }
                if let Some(acc) = &payload.account {
                    let trimmed = acc.trim();
                    payload.account = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                }
                Ok(serde_json::to_value(payload)?)
            }
            ("post", 1) => {
                let payload: PostPayload = serde_json::from_value(envelope.payload.clone())
                    .map_err(|e| anyhow!("Dữ liệu đăng bài TikTok không hợp lệ: {}", e))?;
                if payload.media.is_empty() || payload.media.len() > 3 {
                    return Err(anyhow!("Vui lòng chọn từ 1 đến 3 tệp video hoặc ảnh"));
                }
                if payload.destination != "draft" && payload.destination != "publish" {
                    return Err(anyhow!("Chế độ đăng phải là 'draft' (Lưu nháp) hoặc 'publish' (Đăng công khai)"));
                }
                if payload.account.trim().is_empty() {
                    return Err(anyhow!("Vui lòng chọn tài khoản TikTok để đăng bài"));
                }
                if let Some(cap) = &payload.caption {
                    if cap.chars().count() > 2200 {
                        return Err(anyhow!("Mô tả (caption) không được vượt quá 2.200 ký tự"));
                    }
                }
                if let Some(music) = &payload.music_url {
                    if !music.trim().is_empty() {
                        let parsed = Url::parse(music)
                            .map_err(|_| anyhow!("Liên kết nhạc TikTok không hợp lệ"))?;
                        let host = parsed.host_str().unwrap_or("");
                        if parsed.scheme() != "https"
                            || !(host.eq_ignore_ascii_case("tiktok.com")
                                || host.to_ascii_lowercase().ends_with(".tiktok.com"))
                        {
                            return Err(anyhow!("Liên kết nhạc phải là URL HTTPS thuộc tiktok.com"));
                        }
                    }
                }
                let is_recurring = matches!(
                    timing,
                    ScheduleTiming::Daily { .. } | ScheduleTiming::Weekly { .. }
                );
                if is_recurring
                    && payload.destination == "publish"
                    && !payload.recurring_publish_confirmed
                {
                    return Err(anyhow!(
                        "Đăng bài công khai lặp lại yêu cầu xác nhận rõ ràng trước khi lưu"
                    ));
                }
                Ok(json!(payload))
            }
            _ => Err(anyhow!(
                "Không hỗ trợ tác vụ {}/{}@v{}",
                envelope.plugin_id,
                envelope.task_type,
                envelope.task_version
            )),
        }
    }

    pub fn summarize_vi(&self, plugin_id: &str, task_type: &str, task_version: i32, payload: &Value) -> String {
        if plugin_id == TIKTOK_PLUGIN_ID && task_version == 1 {
            if task_type == "doomscroll" {
                if let Ok(p) = serde_json::from_value::<DoomscrollPayload>(payload.clone()) {
                    return format!(
                        "Lướt TikTok · {} · {} phút",
                        p.personality.label_vi(),
                        p.duration_minutes
                    );
                }
            } else if task_type == "post" {
                if let Ok(p) = serde_json::from_value::<PostPayload>(payload.clone()) {
                    let dest = if p.destination == "publish" {
                        "Đăng công khai"
                    } else {
                        "Lưu nháp"
                    };
                    return format!("Đăng bài · {} · {} tệp · {}", dest, p.media.len(), p.account);
                }
            }
        }
        format!("{}/{}@v{}", plugin_id, task_type, task_version)
    }

    pub fn supports_stop(&self, task_type: &str) -> bool {
        task_type == "doomscroll"
    }

    pub fn retry_policy(&self, task_type: &str) -> TaskRetryPolicy {
        if task_type == "doomscroll" {
            TaskRetryPolicy {
                retry_limit: 2,
                retry_delay_seconds: 60,
                retry_backoff: true,
            }
        } else {
            // Đăng bài không tự chạy lại để tránh đăng trùng lặp!
            TaskRetryPolicy {
                retry_limit: 0,
                retry_delay_seconds: 0,
                retry_backoff: false,
            }
        }
    }
}
