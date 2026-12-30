use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::fs;
use tokio::sync::Mutex;

use crate::types::RegisteredDevice;

/// Quản lý tập tin `devices.json` an toàn luồng với quyền truy cập 0600.
#[derive(Clone)]
pub struct DeviceRegistry {
    path: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl DeviceRegistry {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_valid_passcode(passcode: &str) -> bool {
        passcode.len() >= 4 && passcode.bytes().all(|b| b.is_ascii_digit())
    }

    pub async fn load(&self) -> Result<Vec<RegisteredDevice>> {
        let _guard = self.lock.lock().await;
        self.load_unlocked().await
    }

    pub async fn find(&self, udid: &str) -> Result<Option<RegisteredDevice>> {
        let list = self.load().await?;
        Ok(list.into_iter().find(|d| d.udid == udid))
    }

    pub async fn mutate<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Vec<RegisteredDevice>) -> Result<T>,
    {
        let _guard = self.lock.lock().await;
        let mut devices = self.load_unlocked().await?;
        let out = f(&mut devices)?;
        self.save_unlocked(&devices).await?;
        Ok(out)
    }

    pub fn next_free_ports(devices: &[RegisteredDevice]) -> (u16, u16) {
        let mut wda = 8100u16;
        while devices.iter().any(|d| d.wda_local_port == Some(wda)) {
            wda = wda.saturating_add(1);
        }
        let mut mjpeg = 9100u16;
        while devices.iter().any(|d| d.mjpeg_local_port == Some(mjpeg)) {
            mjpeg = mjpeg.saturating_add(1);
        }
        (wda, mjpeg)
    }

    async fn load_unlocked(&self) -> Result<Vec<RegisteredDevice>> {
        match fs::read_to_string(&self.path).await {
            Ok(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Ok(Vec::new());
                }
                let list: Vec<RegisteredDevice> = serde_json::from_str(trimmed)
                    .with_context(|| format!("Không đọc được JSON trong {:?}", self.path))?;
                Ok(list)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(err.into()),
        }
    }

    async fn save_unlocked(&self, devices: &[RegisteredDevice]) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).await?;
            }
        }
        let json = serde_json::to_string_pretty(devices)?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes()).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await;
        }
        fs::rename(&tmp, &self.path).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::tempdir;

    #[tokio::test]
    async fn registry_roundtrip_and_redaction() {
        let dir = tempdir().unwrap();
        let reg = DeviceRegistry::new(dir.path().join("devices.json"));
        assert!(reg.load().await.unwrap().is_empty());

        reg.mutate(|list| {
            list.push(RegisteredDevice {
                udid: "00008030-TEST".into(),
                name: "iPhone Test".into(),
                os_version: Some("17.4".into()),
                product_type: Some("iPhone10,1".into()),
                wda_local_port: Some(8100),
                mjpeg_local_port: Some(9100),
                coordinate_profile: Some("iphone8".into()),
                passcode: Some("123456".into()),
                coordinates: None,
                disabled: false,
                plugin_data: HashMap::new(),
            });
            Ok(())
        })
        .await
        .unwrap();

        let loaded = reg.load().await.unwrap();
        assert_eq!(loaded.len(), 1);
        let redacted = loaded[0].redact(None);
        assert!(redacted.has_passcode);
        assert_eq!(DeviceRegistry::next_free_ports(&loaded), (8101, 9101));
    }

    #[test]
    fn passcode_validation() {
        assert!(DeviceRegistry::is_valid_passcode("1234"));
        assert!(DeviceRegistry::is_valid_passcode("001234"));
        assert!(!DeviceRegistry::is_valid_passcode("123"));
        assert!(!DeviceRegistry::is_valid_passcode("12ab"));
    }
}
