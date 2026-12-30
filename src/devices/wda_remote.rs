use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::sleep;

use crate::devices::coordinates::{coordinates_for_profile, passcode_digit_point, PasscodeKeypadLayout};
use crate::devices::registry::DeviceRegistry;
use crate::types::{RegisteredDevice, RemoteAction, ScreenInfo};

#[derive(Debug, Deserialize)]
struct WdaValue<T> {
    value: T,
}

/// Client điều khiển trực tiếp WebDriverAgent (WDA) trên iPhone qua HTTP/MJPEG.
#[derive(Clone)]
pub struct WdaRemoteClient {
    http: Client,
    stream_http: Client,
    registry: DeviceRegistry,
}

impl WdaRemoteClient {
    pub fn new(registry: DeviceRegistry) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .expect("reqwest client");
        let stream_http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("reqwest stream client");
        Self {
            http,
            stream_http,
            registry,
        }
    }

    pub fn wda_base_url(device: &RegisteredDevice) -> String {
        format!("http://127.0.0.1:{}", device.wda_local_port.unwrap_or(8100))
    }

    pub fn mjpeg_base_url(device: &RegisteredDevice) -> String {
        format!("http://127.0.0.1:{}", device.mjpeg_local_port.unwrap_or(9100))
    }

    async fn resolve_device(&self, udid: &str) -> Result<RegisteredDevice> {
        self.registry
            .find(udid)
            .await?
            .ok_or_else(|| anyhow!("Thiết bị {} chưa được đăng ký", udid))
    }

    pub async fn status_ok(&self, device: &RegisteredDevice) -> bool {
        let url = format!("{}/status", Self::wda_base_url(device));
        self.http
            .get(&url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }

    pub async fn get_screen_info(&self, udid: &str) -> Result<ScreenInfo> {
        let device = self.resolve_device(udid).await?;
        let url = format!("{}/wda/screen", Self::wda_base_url(&device));
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .context("Không kết nối được WebDriverAgent")?;
        if !resp.status().is_success() {
            return Err(anyhow!("WDA trả về mã lỗi {}", resp.status()));
        }
        let payload: WdaValue<ScreenInfo> = resp.json().await?;
        Ok(payload.value)
    }

    pub async fn get_screenshot(&self, udid: &str) -> Result<Vec<u8>> {
        let device = self.resolve_device(udid).await?;
        let url = format!("{}/screenshot", Self::wda_base_url(&device));
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .context("Không chụp được màn hình từ WDA")?;
        if !resp.status().is_success() {
            return Err(anyhow!("WDA /screenshot trả về lỗi {}", resp.status()));
        }
        let payload: WdaValue<String> = resp.json().await?;
        let png = base64::engine::general_purpose::STANDARD
            .decode(payload.value.trim())
            .context("Dữ liệu ảnh base64 từ WDA không hợp lệ")?;
        Ok(png)
    }

    pub async fn get_mjpeg_stream(&self, udid: &str) -> Result<reqwest::Response> {
        let device = self.resolve_device(udid).await?;
        let url = format!("{}/", Self::mjpeg_base_url(&device));
        let resp = self
            .stream_http
            .get(&url)
            .send()
            .await
            .context("Không kết nối được luồng video MJPEG từ WDA")?;
        if !resp.status().is_success() {
            return Err(anyhow!("Luồng MJPEG trả về lỗi {}", resp.status()));
        }
        Ok(resp)
    }

    pub async fn is_locked(&self, udid: &str) -> Result<bool> {
        let device = self.resolve_device(udid).await?;
        let url = format!("{}/wda/locked", Self::wda_base_url(&device));
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("WDA /wda/locked trả về lỗi {}", resp.status()));
        }
        let payload: WdaValue<bool> = resp.json().await?;
        Ok(payload.value)
    }

    pub async fn perform_action(&self, udid: &str, action: &RemoteAction) -> Result<()> {
        let device = self.resolve_device(udid).await?;
        let base = Self::wda_base_url(&device);
        match action {
            RemoteAction::Tap { x, y } => self.send_tap(&base, *x, *y, 100).await,
            RemoteAction::Swipe {
                start_x,
                start_y,
                end_x,
                end_y,
                duration_ms,
            } => {
                self.send_swipe(&base, *start_x, *start_y, *end_x, *end_y, *duration_ms)
                    .await
            }
            RemoteAction::Home => self.press_button(&base, "home").await,
            RemoteAction::VolumeUp => self.press_button(&base, "volumeUp").await,
            RemoteAction::VolumeDown => self.press_button(&base, "volumeDown").await,
            RemoteAction::Lock => {
                self.post_json(&format!("{}/wda/lock", base), json!({}))
                    .await
            }
            RemoteAction::Wake => {
                let _ = self
                    .post_json(&format!("{}/wda/unlock", base), json!({}))
                    .await;
                Ok(())
            }
            RemoteAction::Unlock => self.unlock_device(&device).await,
        }
    }

    pub async fn unlock_device(&self, device: &RegisteredDevice) -> Result<()> {
        if !self.is_locked(&device.udid).await.unwrap_or(false) {
            return Ok(());
        }
        let passcode = device.passcode.as_deref().ok_or_else(|| {
            anyhow!("Chưa cài đặt mã khóa màn hình (Passcode) cho thiết bị này")
        })?;
        let base = Self::wda_base_url(device);
        let layout: PasscodeKeypadLayout =
            coordinates_for_profile(device.coordinate_profile.as_deref())?.passcode_keypad;

        // Gọi /wda/unlock để đánh thức màn hình và hiện bàn phím nhập mã khóa
        let _ = self
            .post_json(&format!("{}/wda/unlock", base), json!({}))
            .await;
        sleep(Duration::from_millis(600)).await;

        for ch in passcode.chars() {
            if let Some(digit) = ch.to_digit(10) {
                let pt = passcode_digit_point(digit as u8, &layout);
                self.send_tap(&base, pt.x, pt.y, 80).await?;
                sleep(Duration::from_millis(180)).await;
            }
        }
        sleep(Duration::from_millis(800)).await;
        Ok(())
    }

    pub async fn send_tap(&self, wda_base: &str, x: i32, y: i32, hold_ms: u64) -> Result<()> {
        let body = json!({
            "actions": [{
                "type": "pointer",
                "id": "finger1",
                "parameters": { "pointerType": "touch" },
                "actions": [
                    { "type": "pointerMove", "duration": 50, "x": x, "y": y, "origin": "viewport" },
                    { "type": "pointerDown", "button": 0 },
                    { "type": "pause", "duration": hold_ms },
                    { "type": "pointerUp", "button": 0 }
                ]
            }]
        });
        self.post_json(&format!("{}/actions", wda_base), body).await
    }

    pub async fn send_swipe(
        &self,
        wda_base: &str,
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        duration_ms: u64,
    ) -> Result<()> {
        let body = json!({
            "actions": [{
                "type": "pointer",
                "id": "finger1",
                "parameters": { "pointerType": "touch" },
                "actions": [
                    { "type": "pointerMove", "duration": 0, "x": start_x, "y": start_y, "origin": "viewport" },
                    { "type": "pointerDown", "button": 0 },
                    { "type": "pointerMove", "duration": duration_ms, "x": end_x, "y": end_y, "origin": "viewport" },
                    { "type": "pointerUp", "button": 0 }
                ]
            }]
        });
        self.post_json(&format!("{}/actions", wda_base), body).await
    }

    pub async fn send_bezier_swipe(
        &self,
        wda_base: &str,
        segments: &[(i32, i32, u64)],
    ) -> Result<()> {
        if segments.is_empty() {
            return Ok(());
        }
        let mut actions = Vec::with_capacity(segments.len() + 3);
        let (sx, sy, _) = segments[0];
        actions.push(json!({
            "type": "pointerMove", "duration": 0, "x": sx, "y": sy, "origin": "viewport"
        }));
        actions.push(json!({ "type": "pointerDown", "button": 0 }));
        for &(x, y, dur) in &segments[1..] {
            actions.push(json!({
                "type": "pointerMove", "duration": dur, "x": x, "y": y, "origin": "viewport"
            }));
        }
        actions.push(json!({ "type": "pointerUp", "button": 0 }));

        let body = json!({
            "actions": [{
                "type": "pointer",
                "id": "finger1",
                "parameters": { "pointerType": "touch" },
                "actions": actions
            }]
        });
        self.post_json(&format!("{}/actions", wda_base), body).await
    }

    pub async fn import_media(
        &self,
        wda_base: &str,
        name: &str,
        mime_type: &str,
        bytes: &[u8],
    ) -> Result<usize> {
        if bytes.len() > 350 * 1024 * 1024 {
            return Err(anyhow!(
                "Tệp {} vượt quá giới hạn 350 MB của WDA",
                name
            ));
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        let url = format!("{}/wda/import-media", wda_base);
        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(120))
            .json(&json!({
                "name": name,
                "mimeType": mime_type,
                "data": encoded
            }))
            .send()
            .await
            .context("Không gửi được media sang WDA")?;
        if !resp.status().is_success() {
            return Err(anyhow!("WDA import-media lỗi {}", resp.status()));
        }
        let body: Value = resp.json().await?;
        let count = body
            .pointer("/value/assetCount")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| anyhow!("WDA không trả về assetCount: {}", body))?;
        Ok(count as usize)
    }

    pub async fn activate_app(&self, wda_base: &str, bundle_id: &str) -> Result<()> {
        self.post_json(
            &format!("{}/wda/apps/activate", wda_base),
            json!({ "bundleId": bundle_id }),
        )
        .await
    }

    pub async fn send_keys(&self, wda_base: &str, text: &str) -> Result<()> {
        let chars: Vec<String> = text.chars().map(|c| c.to_string()).collect();
        self.post_json(&format!("{}/wda/keys", wda_base), json!({ "value": chars }))
            .await
    }

    async fn press_button(&self, wda_base: &str, name: &str) -> Result<()> {
        self.post_json(
            &format!("{}/wda/pressButton", wda_base),
            json!({ "name": name }),
        )
        .await
    }

    async fn post_json(&self, url: &str, body: Value) -> Result<()> {
        let resp = self
            .http
            .post(url)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("Lỗi gọi WDA {}", url))?;
        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("WDA trả về lỗi: {}", text));
        }
        Ok(())
    }
}
