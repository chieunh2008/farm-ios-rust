use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::RwLock;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::devices::discovery::discover_connected_devices;
use crate::devices::registry::DeviceRegistry;
use crate::devices::wda_remote::WdaRemoteClient;
use crate::types::DeviceConnectionStatus;

/// Giám sát trạng thái kết nối USB / WebDriverAgent / Appium của từng thiết bị iOS.
#[derive(Clone)]
pub struct WdaSupervisor {
    registry: DeviceRegistry,
    remote: WdaRemoteClient,
    appium_url: String,
    states: Arc<RwLock<HashMap<String, DeviceConnectionStatus>>>,
}

impl WdaSupervisor {
    pub fn new(registry: DeviceRegistry, remote: WdaRemoteClient, appium_url: String) -> Self {
        Self {
            registry,
            remote,
            appium_url,
            states: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn status_for(&self, udid: &str) -> Option<DeviceConnectionStatus> {
        self.states.read().await.get(udid).cloned()
    }

    pub async fn all_statuses(&self) -> Vec<DeviceConnectionStatus> {
        self.states.read().await.values().cloned().collect()
    }

    /// Chạy vòng lặp giám sát sức khỏe thiết bị định kỳ (mỗi 5 giây).
    pub async fn run_loop(&self, cancel: CancellationToken) {
        info!("Khởi động trình giám sát WebDriverAgent (WDA Supervisor)");
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap_or_default();

        loop {
            self.poll_once(&http).await;
            tokio::select! {
                _ = cancel.cancelled() => {
                    info!("Đang dừng trình giám sát WDA...");
                    break;
                }
                _ = sleep(Duration::from_secs(5)) => {}
            }
        }
    }

    pub async fn poll_once(&self, http: &reqwest::Client) {
        let registered = match self.registry.load().await {
            Ok(list) => list,
            Err(_) => return,
        };
        let connected = discover_connected_devices().await;
        let appium_ok = http
            .get(format!("{}/status", self.appium_url))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false);

        let mut next = HashMap::new();
        for device in registered {
            if device.disabled {
                next.insert(
                    device.udid.clone(),
                    DeviceConnectionStatus {
                        udid: device.udid,
                        physical: "disabled".into(),
                        wda: "disabled".into(),
                        appium: if appium_ok { "ready" } else { "unavailable" }.into(),
                        managed: false,
                        message: "Thiết bị đang tạm ngắt kết nối".into(),
                        retry_count: 0,
                        updated_at: Utc::now(),
                    },
                );
                continue;
            }
            let is_usb = connected.iter().any(|c| c.udid == device.udid);
            let is_wda = self.remote.status_ok(&device).await;
            let message = if is_wda {
                "WDA đã sẵn sàng".into()
            } else if is_usb {
                "Đã nhận USB — đang chờ WebDriverAgent khởi động".into()
            } else {
                "Chưa thấy cáp USB — vui lòng kiểm tra kết nối iPhone".into()
            };
            next.insert(
                device.udid.clone(),
                DeviceConnectionStatus {
                    udid: device.udid,
                    physical: if is_usb { "connected" } else { "disconnected" }.into(),
                    wda: if is_wda {
                        "ready"
                    } else if is_usb {
                        "connecting"
                    } else {
                        "disconnected"
                    }
                    .into(),
                    appium: if appium_ok { "ready" } else { "unavailable" }.into(),
                    managed: true,
                    message,
                    retry_count: 0,
                    updated_at: Utc::now(),
                },
            );
        }

        let mut guard = self.states.write().await;
        *guard = next;
    }
}
