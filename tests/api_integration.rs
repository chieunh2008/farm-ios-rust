use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use tempfile::tempdir;
use tower::ServiceExt;

use farm_ios_rust::api::server::{build_router, AppState};
use farm_ios_rust::config::AppConfig;
use farm_ios_rust::devices::registration::DeviceRegistrationManager;
use farm_ios_rust::devices::registry::DeviceRegistry;
use farm_ios_rust::devices::wda_remote::WdaRemoteClient;
use farm_ios_rust::devices::wda_service::WdaSupervisor;
use farm_ios_rust::plugin::PluginRegistry;
use farm_ios_rust::scheduler::repository::SchedulerRepository;
use farm_ios_rust::scheduler::worker::SchedulerWorker;

async fn test_app() -> (axum::Router, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("test.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect(&db_url)
        .await
        .unwrap();

    let plugins = PluginRegistry::new();
    let scheduler = SchedulerRepository::new(pool, plugins.clone(), dir.path().to_path_buf());
    scheduler.migrate().await.unwrap();

    let registry = DeviceRegistry::new(dir.path().join("devices.json"));
    let remote = WdaRemoteClient::new(registry.clone());
    let supervisor = WdaSupervisor::new(
        registry.clone(),
        remote.clone(),
        "http://127.0.0.1:4725".into(),
    );
    let registrations = DeviceRegistrationManager::new(registry.clone(), remote.clone());
    let worker = SchedulerWorker::new(
        scheduler.clone(),
        registry.clone(),
        remote.clone(),
        plugins.clone(),
        "com.zhiliaoapp.musically".into(),
    );

    let config = Arc::new(AppConfig {
        web_host: "127.0.0.1".into(),
        web_port: 3000,
        database_url: db_url,
        scheduler_data_dir: dir.path().to_path_buf(),
        devices_file: dir.path().join("devices.json"),
        wda_socket_path: dir.path().join("wda.sock"),
        appium_host: "127.0.0.1".into(),
        appium_port: 4725,
        tiktok_bundle_id: "com.zhiliaoapp.musically".into(),
        api_token: None,
        trusted_origins: vec![],
        xcode_org_id: None,
        xcode_signing_id: "Apple Development".into(),
        wda_bundle_id: None,
    });

    let router = build_router(AppState {
        config,
        registry,
        remote,
        supervisor,
        registrations,
        scheduler,
        worker,
        plugins,
    });
    (router, dir)
}

async fn read_json(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn vietnamese_pages_and_health_endpoint_work() {
    let (app, _dir) = test_app().await;

    for path in ["/", "/tasks", "/guide", "/devices/register", "/devices/TEST-UDID"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "path {} should return 200", path);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8_lossy(&bytes);
        assert!(html.contains("lang=\"vi\""), "page {} must be Vietnamese", path);
    }

    let resp = app
        .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_json(resp).await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["engine"], "farm-ios-rust");
}

#[tokio::test]
async fn device_lifecycle_accounts_schedules_and_csrf_guard() {
    let (app, _dir) = test_app().await;

    // 1. CSRF chặn request cross-origin
    let csrf_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/devices")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "https://evil.example.com")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"udid":"U1"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(csrf_resp.status(), StatusCode::FORBIDDEN);

    // 2. Đăng ký thiết bị mới
    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/devices")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "udid": "00008020-TEST01",
                        "name": "iPhone 8 Farm 01",
                        "passcode": "123456"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let dev = read_json(create_resp).await;
    assert_eq!(dev["hasPasscode"], true);
    assert!(dev.get("passcode").is_none());

    // 3. Cập nhật tài khoản TikTok
    let acc_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri("/api/devices/00008020-TEST01/accounts")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"accounts":["kenh_demo","@kenh_hai"]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(acc_resp.status(), StatusCode::OK);
    let acc_json = read_json(acc_resp).await;
    assert_eq!(acc_json["accounts"], json!(["@kenh_demo", "@kenh_hai"]));

    // 4. Tạo lịch trình Lướt TikTok hàng ngày
    let sched_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/schedules")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "deviceUdid": "00008020-TEST01",
                        "task": {
                            "pluginId": "com.git-agni.tiktok",
                            "taskType": "doomscroll",
                            "taskVersion": 1,
                            "payload": {
                                "durationMinutes": 10,
                                "personality": "casual",
                                "likeEnabled": true,
                                "saveEnabled": false,
                                "account": "@kenh_demo"
                            }
                        },
                        "timing": {
                            "kind": "daily",
                            "localTime": "09:00",
                            "timezone": "Asia/Ho_Chi_Minh"
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sched_resp.status(), StatusCode::CREATED);
    let sched = read_json(sched_resp).await;
    let sched_id = sched["id"].as_str().unwrap().to_string();

    // 5. Tạm dừng -> Tiếp tục -> Hủy lịch trình
    for (act, expected) in [
        ("pause", "paused"),
        ("resume", "active"),
        ("cancel", "cancelled"),
    ] {
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/schedules/{}/{}", sched_id, act))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let j = read_json(r).await;
        assert_eq!(j["status"], expected);
    }

    // 6. Xóa thiết bị
    let del_resp = app
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/devices/00008020-TEST01")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);
}
