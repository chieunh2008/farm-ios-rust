use std::path::PathBuf;

/// Cấu hình toàn cục cho ứng dụng Farm iOS Rust.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub web_host: String,
    pub web_port: u16,
    pub database_url: String,
    pub scheduler_data_dir: PathBuf,
    pub devices_file: PathBuf,
    pub wda_socket_path: PathBuf,
    pub appium_host: String,
    pub appium_port: u16,
    pub tiktok_bundle_id: String,
    pub api_token: Option<String>,
    pub trusted_origins: Vec<String>,
    pub xcode_org_id: Option<String>,
    pub xcode_signing_id: String,
    pub wda_bundle_id: Option<String>,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();
        let _ = dotenvy::from_filename(".env.devices");

        let scheduler_data_dir = PathBuf::from(
            std::env::var("SCHEDULER_DATA_DIR").unwrap_or_else(|_| ".scheduler-data".into()),
        );
        let default_db = format!(
            "sqlite://{}/farm.db?mode=rwc",
            scheduler_data_dir.display()
        );

        let trusted_origins = [
            std::env::var("PUBLIC_ORIGIN").ok(),
            std::env::var("PHONE_FARM_TRUSTED_ORIGINS").ok(),
        ]
        .into_iter()
        .flatten()
        .flat_map(|v| {
            v.split(',')
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .collect();

        Self {
            web_host: std::env::var("WEB_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            web_port: std::env::var("WEB_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3000),
            database_url: std::env::var("DATABASE_URL").unwrap_or(default_db),
            scheduler_data_dir,
            devices_file: PathBuf::from(
                std::env::var("DEVICES_FILE").unwrap_or_else(|_| "devices.json".into()),
            ),
            wda_socket_path: PathBuf::from(
                std::env::var("WDA_SOCKET_PATH")
                    .unwrap_or_else(|_| ".wda/wda-service.sock".into()),
            ),
            appium_host: std::env::var("APPIUM_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            appium_port: std::env::var("APPIUM_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4725),
            tiktok_bundle_id: std::env::var("TIKTOK_BUNDLE_ID")
                .unwrap_or_else(|_| "com.zhiliaoapp.musically".into()),
            api_token: std::env::var("PHONE_FARM_API_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            trusted_origins,
            xcode_org_id: std::env::var("XCODE_ORG_ID")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            xcode_signing_id: std::env::var("XCODE_SIGNING_ID")
                .unwrap_or_else(|_| "Apple Development".into()),
            wda_bundle_id: std::env::var("WDA_BUNDLE_ID")
                .ok()
                .filter(|s| !s.trim().is_empty()),
        }
    }

    /// Kiểm tra an toàn trước khi lắng nghe ngoài loopback (127.0.0.1 / ::1 / localhost).
    pub fn assert_safe_bind(&self) -> anyhow::Result<()> {
        let host = self.web_host.trim().to_ascii_lowercase();
        let is_loopback = matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost");
        if !is_loopback && self.api_token.is_none() {
            anyhow::bail!(
                "Từ chối mở máy chủ ra địa chỉ '{}' khi chưa cấu hình PHONE_FARM_API_TOKEN. \
                 Hãy đặt WEB_HOST=127.0.0.1 hoặc thêm PHONE_FARM_API_TOKEN vào file .env.",
                self.web_host
            );
        }
        Ok(())
    }
}
