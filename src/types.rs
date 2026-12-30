use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenSize {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenInfo {
    pub screen_size: ScreenSize,
    pub scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_bar_size: Option<ScreenSize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceIdentity {
    pub udid: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredDevice {
    pub udid: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wda_local_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mjpeg_local_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinate_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passcode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinates: Option<HashMap<String, Point>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(default)]
    pub plugin_data: HashMap<String, serde_json::Map<String, Value>>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Phiên bản ẩn mật khẩu (passcode) của thiết bị để trả về qua API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactedDevice {
    pub udid: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wda_local_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mjpeg_local_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinate_profile: Option<String>,
    pub has_passcode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinates: Option<HashMap<String, Point>>,
    pub disabled: bool,
    pub plugin_data: HashMap<String, serde_json::Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connected: Option<DeviceIdentity>,
}

impl RegisteredDevice {
    pub fn redact(&self, connected: Option<DeviceIdentity>) -> RedactedDevice {
        RedactedDevice {
            udid: self.udid.clone(),
            name: self.name.clone(),
            os_version: self.os_version.clone(),
            product_type: self.product_type.clone(),
            wda_local_port: self.wda_local_port,
            mjpeg_local_port: self.mjpeg_local_port,
            coordinate_profile: self.coordinate_profile.clone(),
            has_passcode: self.passcode.as_ref().is_some_and(|p| !p.is_empty()),
            coordinates: self.coordinates.clone(),
            disabled: self.disabled,
            plugin_data: self.plugin_data.clone(),
            connected: if self.disabled { None } else { connected },
        }
    }

    pub fn tiktok_accounts(&self) -> Vec<String> {
        self.plugin_data
            .get("com.git-agni.tiktok")
            .and_then(|obj| obj.get("accounts"))
            .and_then(|val| val.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScheduleTiming {
    Now,
    Once {
        #[serde(rename = "runAt")]
        run_at: String,
    },
    Daily {
        #[serde(rename = "localTime")]
        local_time: String,
        timezone: String,
    },
    Weekly {
        #[serde(rename = "localTime")]
        local_time: String,
        timezone: String,
        weekdays: Vec<u8>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEnvelope {
    pub plugin_id: String,
    pub task_type: String,
    pub task_version: i32,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskInput {
    pub device_udid: String,
    pub task: TaskEnvelope,
    pub timing: ScheduleTiming,
    #[serde(default)]
    pub run_window_minutes: Option<i32>,
    #[serde(default)]
    pub asset_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRow {
    pub id: String,
    pub device_udid: String,
    pub plugin_id: String,
    pub task_type: String,
    pub task_version: i32,
    pub payload: Value,
    pub timing: ScheduleTiming,
    pub status: String,
    pub run_window_minutes: i32,
    pub next_run_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionRow {
    pub id: String,
    pub schedule_id: Option<String>,
    pub device_udid: String,
    pub plugin_id: String,
    pub task_type: String,
    pub task_version: i32,
    pub payload: Value,
    pub scheduled_for: DateTime<Utc>,
    pub deadline_at: DateTime<Utc>,
    pub status: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub stop_requested_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionDetail {
    #[serde(flatten)]
    pub execution: ExecutionRow,
    pub logs: Vec<String>,
    pub attempts: Vec<ExecutionAttemptRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionAttemptRow {
    pub execution_id: String,
    pub attempt: i32,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAsset {
    pub id: String,
    pub path: String,
    pub name: String,
    pub mime_type: String,
    pub size: i64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RemoteAction {
    Tap {
        x: i32,
        y: i32,
    },
    Home,
    Lock,
    Wake,
    Unlock,
    VolumeUp,
    VolumeDown,
    Swipe {
        #[serde(rename = "startX")]
        start_x: i32,
        #[serde(rename = "startY")]
        start_y: i32,
        #[serde(rename = "endX")]
        end_x: i32,
        #[serde(rename = "endY")]
        end_y: i32,
        #[serde(rename = "durationMs")]
        duration_ms: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceConnectionStatus {
    pub udid: String,
    pub physical: String,
    pub wda: String,
    pub appium: String,
    pub managed: bool,
    pub message: String,
    pub retry_count: u32,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRetryPolicy {
    pub retry_limit: i32,
    pub retry_delay_seconds: u64,
    pub retry_backoff: bool,
}
