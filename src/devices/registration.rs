use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::process::Command;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::devices::coordinates::{
    coordinate_profiles, profile_for_product_type, CoordinateProfileSummary,
    DEFAULT_COORDINATE_PROFILE,
};
use crate::devices::discovery::discover_connected_devices;
use crate::devices::registry::DeviceRegistry;
use crate::devices::wda_remote::WdaRemoteClient;
use crate::types::{DeviceIdentity, RegisteredDevice};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationCheck {
    pub id: String,
    pub label: String,
    pub status: String, // "passed" | "pending" | "failed" | "warning"
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationDraft {
    pub id: String,
    pub udid: String,
    pub name: String,
    pub os_version: Option<String>,
    pub product_type: Option<String>,
    pub coordinate_profile: String,
    pub accounts: Vec<String>,
    pub has_passcode: bool,
    #[serde(skip_serializing)]
    pub passcode: Option<String>,
    pub wda_local_port: u16,
    pub mjpeg_local_port: u16,
    pub checks: Vec<RegistrationCheck>,
    pub logs: Vec<String>,
    pub profiles: Vec<CoordinateProfileSummary>,
    pub ready_to_finalize: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationUpdate {
    pub name: Option<String>,
    pub coordinate_profile: Option<String>,
    pub accounts: Option<Vec<String>>,
    pub passcode: Option<String>,
}

/// Quản lý quy trình thêm thiết bị mới từng bước (Guided Device Registration).
#[derive(Clone)]
pub struct DeviceRegistrationManager {
    registry: DeviceRegistry,
    remote: WdaRemoteClient,
    drafts: Arc<RwLock<HashMap<String, RegistrationDraft>>>,
}

impl DeviceRegistrationManager {
    pub fn new(registry: DeviceRegistry, remote: WdaRemoteClient) -> Self {
        Self {
            registry,
            remote,
            drafts: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn candidates(&self) -> Result<Vec<DeviceIdentity>> {
        let registered = self.registry.load().await?;
        let connected = discover_connected_devices().await;
        Ok(connected
            .into_iter()
            .filter(|c| !registered.iter().any(|r| r.udid == c.udid))
            .collect())
    }

    pub async fn create(&self, udid: String) -> Result<RegistrationDraft> {
        let registered = self.registry.load().await?;
        if registered.iter().any(|d| d.udid == udid) {
            return Err(anyhow!("Thiết bị {} đã được đăng ký trước đó", udid));
        }
        let connected = discover_connected_devices().await;
        let found = connected.into_iter().find(|d| d.udid == udid);
        let (wda_port, mjpeg_port) = DeviceRegistry::next_free_ports(&registered);

        let profile = found
            .as_ref()
            .and_then(|d| profile_for_product_type(d.product_type.as_deref()))
            .unwrap_or_else(|| DEFAULT_COORDINATE_PROFILE.to_string());

        let mut draft = RegistrationDraft {
            id: Uuid::new_v4().to_string(),
            udid: udid.clone(),
            name: found
                .as_ref()
                .map(|d| d.name.clone())
                .unwrap_or_else(|| format!("iPhone {}", &udid[..udid.len().min(6)])),
            os_version: found.as_ref().and_then(|d| d.os_version.clone()),
            product_type: found.as_ref().and_then(|d| d.product_type.clone()),
            coordinate_profile: profile,
            accounts: Vec::new(),
            has_passcode: false,
            passcode: None,
            wda_local_port: wda_port,
            mjpeg_local_port: mjpeg_port,
            checks: Vec::new(),
            logs: vec![format!("[{}] Đã tạo phiên đăng ký cho thiết bị {}", Utc::now().format("%H:%M:%S"), udid)],
            profiles: coordinate_profiles(),
            ready_to_finalize: false,
            updated_at: Utc::now(),
        };
        self.evaluate_checks(&mut draft).await;
        let id = draft.id.clone();
        self.drafts.write().await.insert(id, draft.clone());
        Ok(draft)
    }

    pub async fn get(&self, id: &str) -> Option<RegistrationDraft> {
        self.drafts.read().await.get(id).cloned()
    }

    pub async fn update(&self, id: &str, patch: RegistrationUpdate) -> Result<RegistrationDraft> {
        let mut drafts = self.drafts.write().await;
        let draft = drafts
            .get_mut(id)
            .ok_or_else(|| anyhow!("Không tìm thấy phiên đăng ký {}", id))?;

        if let Some(name) = patch.name {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                draft.name = trimmed.to_string();
            }
        }
        if let Some(profile) = patch.coordinate_profile {
            if !profile.trim().is_empty() {
                draft.coordinate_profile = profile;
            }
        }
        if let Some(accounts) = patch.accounts {
            draft.accounts = accounts
                .into_iter()
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .map(|a| if a.starts_with('@') { a } else { format!("@{}", a) })
                .collect();
        }
        if let Some(passcode) = patch.passcode {
            if passcode.is_empty() {
                draft.passcode = None;
                draft.has_passcode = false;
            } else if !DeviceRegistry::is_valid_passcode(&passcode) {
                return Err(anyhow!("Mã khóa màn hình phải gồm ít nhất 4 chữ số"));
            } else {
                draft.passcode = Some(passcode);
                draft.has_passcode = true;
            }
        }
        draft.updated_at = Utc::now();
        draft.logs.push(format!(
            "[{}] Đã cập nhật thông tin thiết bị '{}'",
            Utc::now().format("%H:%M:%S"),
            draft.name
        ));
        Ok(draft.clone())
    }

    pub async fn run_action(
        &self,
        id: &str,
        action: &str,
        authorize_team: bool,
    ) -> Result<RegistrationDraft> {
        let mut draft = self
            .get(id)
            .await
            .ok_or_else(|| anyhow!("Không tìm thấy phiên đăng ký {}", id))?;

        match action {
            "refresh" => {
                draft.logs.push(format!(
                    "[{}] Đang kiểm tra lại trạng thái kết nối và WDA...",
                    Utc::now().format("%H:%M:%S")
                ));
                self.evaluate_checks(&mut draft).await;
            }
            "prepare" => {
                if !authorize_team {
                    return Err(anyhow!(
                        "Vui lòng tích vào ô xác nhận cho phép Xcode đăng ký UDID này với Apple Developer Team"
                    ));
                }
                draft.logs.push(format!(
                    "[{}] Đang kiểm tra công cụ Xcode / ký WebDriverAgent...",
                    Utc::now().format("%H:%M:%S")
                ));
                let xcode_ok = Command::new("xcodebuild").arg("-version").output().await.is_ok();
                if xcode_ok {
                    draft.logs.push("Đã phát hiện Xcode. Sẵn sàng build/ký WebDriverAgent bằng lệnh `farm-ios wda-prepare`.".into());
                } else {
                    draft.logs.push("Không tìm thấy xcodebuild trên máy này (bình thường nếu chạy trên Linux hoặc chưa cài Xcode). Bạn vẫn có thể hoàn tất đăng ký để quản lý thiết bị.".into());
                }
                self.evaluate_checks(&mut draft).await;
            }
            "verify" => {
                draft.logs.push(format!(
                    "[{}] Đang kiểm tra kết nối WDA tại cổng {} và MJPEG tại cổng {}...",
                    Utc::now().format("%H:%M:%S"),
                    draft.wda_local_port,
                    draft.mjpeg_local_port
                ));
                self.evaluate_checks(&mut draft).await;
            }
            "finalize" => {
                let mut plugin_data = HashMap::new();
                if !draft.accounts.is_empty() {
                    let mut map = serde_json::Map::new();
                    map.insert("accounts".into(), json!(draft.accounts));
                    plugin_data.insert("com.git-agni.tiktok".into(), map);
                }
                let new_device = RegisteredDevice {
                    udid: draft.udid.clone(),
                    name: draft.name.clone(),
                    os_version: draft.os_version.clone(),
                    product_type: draft.product_type.clone(),
                    wda_local_port: Some(draft.wda_local_port),
                    mjpeg_local_port: Some(draft.mjpeg_local_port),
                    coordinate_profile: Some(draft.coordinate_profile.clone()),
                    passcode: draft.passcode.clone(),
                    coordinates: None,
                    disabled: false,
                    plugin_data,
                };
                self.registry
                    .mutate(|list| {
                        if list.iter().any(|d| d.udid == new_device.udid) {
                            return Err(anyhow!("Thiết bị đã tồn tại trong danh sách"));
                        }
                        list.push(new_device);
                        Ok(())
                    })
                    .await?;
                self.drafts.write().await.remove(id);
                draft.logs.push(format!(
                    "[{}] Hoàn tất đăng ký thiết bị '{}'!",
                    Utc::now().format("%H:%M:%S"),
                    draft.name
                ));
                return Ok(draft);
            }
            _ => return Err(anyhow!("Hành động '{}' không được hỗ trợ", action)),
        }

        draft.updated_at = Utc::now();
        self.drafts.write().await.insert(id.to_string(), draft.clone());
        Ok(draft)
    }

    pub async fn cancel(&self, id: &str) {
        self.drafts.write().await.remove(id);
    }

    async fn evaluate_checks(&self, draft: &mut RegistrationDraft) {
        let xcode_ok = Command::new("xcodebuild")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        let connected = discover_connected_devices().await;
        let usb_ok = connected.iter().any(|d| d.udid == draft.udid);

        let probe_device = RegisteredDevice {
            udid: draft.udid.clone(),
            name: draft.name.clone(),
            os_version: draft.os_version.clone(),
            product_type: draft.product_type.clone(),
            wda_local_port: Some(draft.wda_local_port),
            mjpeg_local_port: Some(draft.mjpeg_local_port),
            coordinate_profile: Some(draft.coordinate_profile.clone()),
            passcode: None,
            coordinates: None,
            disabled: false,
            plugin_data: HashMap::new(),
        };
        let wda_ok = self.remote.status_ok(&probe_device).await;

        draft.checks = vec![
            RegistrationCheck {
                id: "host".into(),
                label: "1. Máy chủ & Xcode".into(),
                status: if xcode_ok { "passed" } else { "warning" }.into(),
                message: if xcode_ok {
                    "Đã tìm thấy Xcode sẵn sàng ký WebDriverAgent".into()
                } else {
                    "Chưa phát hiện Xcode (nếu dùng Linux hoặc chạy WDA từ xa thì có thể bỏ qua)".into()
                },
            },
            RegistrationCheck {
                id: "connection".into(),
                label: "2. Kết nối cáp USB".into(),
                status: if usb_ok { "passed" } else { "warning" }.into(),
                message: if usb_ok {
                    "Đã nhận diện iPhone qua cổng USB".into()
                } else {
                    "Chưa thấy thiết bị qua USB — hãy cắm cáp và chọn Tin cậy máy tính này".into()
                },
            },
            RegistrationCheck {
                id: "signing".into(),
                label: "3. Cấu hình tọa độ & cổng".into(),
                status: "passed".into(),
                message: format!(
                    "Cấu hình '{}' · WDA :{} · MJPEG :{}",
                    draft.coordinate_profile, draft.wda_local_port, draft.mjpeg_local_port
                ),
            },
            RegistrationCheck {
                id: "wda".into(),
                label: "4. Trạng thái WebDriverAgent".into(),
                status: if wda_ok { "passed" } else { "pending" }.into(),
                message: if wda_ok {
                    format!("WDA đang phản hồi tốt tại cổng {}", draft.wda_local_port)
                } else {
                    format!(
                        "WDA chưa phản hồi tại cổng {} (có thể khởi động sau khi lưu thiết bị)",
                        draft.wda_local_port
                    )
                },
            },
        ];

        // Cho phép hoàn tất đăng ký ngay cả khi người dùng cấu hình trước (offline/remote WDA)
        draft.ready_to_finalize = !draft.name.trim().is_empty() && !draft.udid.trim().is_empty();
    }
}

/// Tiện ích giúp tạo thiết bị mẫu nhanh từ API hoặc CLI nếu cần kiểm thử.
pub fn normalize_tiktok_handles(handles: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for raw in handles {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let formatted = if trimmed.starts_with('@') {
            trimmed.to_string()
        } else {
            format!("@{}", trimmed)
        };
        let body = &formatted[1..];
        if body.is_empty()
            || body.len() > 64
            || !body
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        {
            return Err(anyhow!(
                "Tên tài khoản TikTok '{}' không hợp lệ (chỉ gồm chữ cái, số, dấu chấm và gạch dưới)",
                formatted
            ));
        }
        if !out.contains(&formatted) {
            out.push(formatted);
        }
    }
    Ok(out)
}

pub fn set_device_tiktok_accounts(
    device: &mut RegisteredDevice,
    accounts: Vec<String>,
) -> Value {
    let entry = device
        .plugin_data
        .entry("com.git-agni.tiktok".into())
        .or_default();
    let val = json!(accounts);
    entry.insert("accounts".into(), val.clone());
    val
}
