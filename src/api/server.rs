use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::devices::coordinates::{
    coordinates_for_profile, point_label_vi, resolve_device_coordinates,
    validate_coordinate_overrides, CALIBRATABLE_POINTS,
};
use crate::devices::discovery::discover_connected_devices;
use crate::devices::registration::{
    normalize_tiktok_handles, set_device_tiktok_accounts, DeviceRegistrationManager,
    RegistrationUpdate,
};
use crate::devices::registry::DeviceRegistry;
use crate::devices::wda_remote::WdaRemoteClient;
use crate::devices::wda_service::WdaSupervisor;
use crate::plugin::{PluginRegistry, TIKTOK_PLUGIN_ID};
use crate::scheduler::repository::{NewAssetInput, SchedulerRepository};
use crate::scheduler::worker::SchedulerWorker;
use crate::types::{
    CreateTaskInput, DeviceConnectionStatus, Point, RegisteredDevice, RemoteAction, ScheduleTiming,
    TaskEnvelope,
};

const STYLES_CSS: &str = include_str!("../../static/styles.css");
const INDEX_HTML: &str = include_str!("../../static/index.html");
const DEVICE_HTML: &str = include_str!("../../static/device.html");
const TASKS_HTML: &str = include_str!("../../static/tasks.html");
const REGISTER_HTML: &str = include_str!("../../static/register.html");
const GUIDE_HTML: &str = include_str!("../../static/guide.html");

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub registry: DeviceRegistry,
    pub remote: WdaRemoteClient,
    pub supervisor: WdaSupervisor,
    pub registrations: DeviceRegistrationManager,
    pub scheduler: SchedulerRepository,
    pub worker: SchedulerWorker,
    pub plugins: PluginRegistry,
}

pub fn build_router(state: AppState) -> Router {
    let app = Router::new()
        // Giao diện Web Tiếng Việt
        .route("/", get(page_index))
        .route("/devices/register", get(page_register))
        .route("/devices/{udid}", get(page_device))
        .route("/tasks", get(page_tasks))
        .route("/guide", get(page_guide))
        .route("/assets/styles.css", get(asset_styles))
        // Sức khỏe & Plugin
        .route("/health", get(api_health))
        .route("/api/plugins", get(api_plugins))
        // Thiết bị
        .route("/api/devices", get(api_list_devices).post(api_create_device))
        .route("/api/devices/discovered", get(api_discovered_devices))
        .route(
            "/api/devices/{udid}",
            patch(api_patch_device).delete(api_delete_device),
        )
        .route("/api/devices/{udid}/coordinates", get(api_device_coordinates))
        .route("/api/devices/{udid}/connection", get(api_device_connection))
        .route("/api/devices/{udid}/reconnect", post(api_device_reconnect))
        .route("/api/devices/{udid}/accounts", patch(api_device_accounts))
        // Điều khiển từ xa WDA
        .route("/api/devices/{udid}/remote/info", get(api_remote_info))
        .route(
            "/api/devices/{udid}/remote/screenshot",
            get(api_remote_screenshot),
        )
        .route("/api/devices/{udid}/remote/stream", get(api_remote_stream))
        .route("/api/devices/{udid}/remote/action", post(api_remote_action))
        // Đăng bài TikTok trực tiếp (multipart)
        .route("/api/devices/{udid}/posts", post(api_create_tiktok_post))
        .route(
            "/api/devices/{udid}/posts/current",
            get(api_current_tiktok_post),
        )
        // Quy trình đăng ký thiết bị mới
        .route(
            "/api/device-registrations/candidates",
            get(api_reg_candidates),
        )
        .route("/api/device-registrations", post(api_reg_create))
        .route(
            "/api/device-registrations/{id}",
            get(api_reg_get).patch(api_reg_update).delete(api_reg_cancel),
        )
        .route(
            "/api/device-registrations/{id}/actions/{action}",
            post(api_reg_action),
        )
        // Lịch trình & Lượt thực thi
        .route(
            "/api/schedules",
            get(api_list_schedules).post(api_create_schedule),
        )
        .route("/api/schedules/{id}/status", post(api_schedule_status))
        .route("/api/schedules/{id}/pause", post(api_schedule_pause))
        .route("/api/schedules/{id}/resume", post(api_schedule_resume))
        .route("/api/schedules/{id}/cancel", post(api_schedule_cancel))
        .route("/api/executions", get(api_list_executions))
        .route("/api/executions/{id}", get(api_get_execution))
        .route("/api/executions/{id}/stop", post(api_stop_execution))
        .route("/api/executions/{id}/retry", post(api_retry_execution))
        // Media assets
        .route("/api/assets", post(api_upload_assets).delete(api_delete_assets))
        .layer(DefaultBodyLimit::max(400 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .with_state(state);

    app
}

/// Middleware bảo vệ CSRF (chặn ghi cross-origin) và xác thực Bearer Token nếu có cấu hình.
async fn security_middleware(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let headers = req.headers();
    let path = req.uri().path();

    // Xác thực Bearer token nếu người dùng bật PHONE_FARM_API_TOKEN (trừ /health)
    if let Some(expected) = &state.config.api_token {
        if path != "/health" && path.starts_with("/api/") {
            let provided = headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "));
            if provided != Some(expected.as_str()) {
                return json_error(
                    StatusCode::UNAUTHORIZED,
                    "Yêu cầu xác thực Authorization: Bearer <token>",
                );
            }
        }
    }

    // Bảo vệ CSRF cho mọi phương thức ghi (POST, PATCH, PUT, DELETE)
    if !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS) {
        let has_bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("Bearer "));

        if !has_bearer {
            if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
                let clean_origin = origin.trim_end_matches('/');
                if !state.config.trusted_origins.is_empty() {
                    if !state
                        .config
                        .trusted_origins
                        .iter()
                        .any(|o| o == clean_origin)
                    {
                        return json_error(
                            StatusCode::FORBIDDEN,
                            "Yêu cầu ghi khác nguồn (CSRF) bị chặn. Hãy thêm nguồn vào PHONE_FARM_TRUSTED_ORIGINS.",
                        );
                    }
                } else if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
                    let origin_host = url::Url::parse(clean_origin)
                        .ok()
                        .and_then(|u| {
                            u.host_str().map(|h| match u.port() {
                                Some(p) => format!("{}:{}", h, p),
                                None => h.to_string(),
                            })
                        });
                    if origin_host.as_deref() != Some(host) {
                        return json_error(
                            StatusCode::FORBIDDEN,
                            "Yêu cầu ghi khác nguồn (CSRF) bị chặn.",
                        );
                    }
                }
            }
        }
    }

    next.run(req).await
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn html_no_cache(body: String) -> Response {
    (
        [(header::CACHE_CONTROL, "no-cache")],
        Html(body),
    )
        .into_response()
}

// --- Các trang HTML Tiếng Việt ---

async fn page_index() -> Response {
    html_no_cache(INDEX_HTML.to_string())
}

async fn page_register() -> Response {
    html_no_cache(REGISTER_HTML.to_string())
}

async fn page_tasks() -> Response {
    html_no_cache(TASKS_HTML.to_string())
}

async fn page_guide() -> Response {
    html_no_cache(GUIDE_HTML.to_string())
}

async fn page_device(Path(udid): Path<String>) -> Response {
    let escaped = udid
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    html_no_cache(DEVICE_HTML.replace("__DEVICE_UDID__", &escaped))
}

async fn asset_styles() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        STYLES_CSS,
    )
        .into_response()
}

// --- Health & Plugins ---

async fn api_health(State(state): State<AppState>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "engine": "farm-ios-rust",
        "version": env!("CARGO_PKG_VERSION"),
        "plugins": state.plugins.list().into_iter().map(|p| json!({ "id": p.id, "version": p.version })).collect::<Vec<_>>()
    }))
}

async fn api_plugins(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.plugins.list())
}

// --- Devices API ---

async fn api_list_devices(State(state): State<AppState>) -> Response {
    let registered = match state.registry.load().await {
        Ok(list) => list,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let connected = discover_connected_devices().await;
    let out: Vec<_> = registered
        .into_iter()
        .map(|d| {
            let conn = connected.iter().find(|c| c.udid == d.udid).cloned();
            d.redact(conn)
        })
        .collect();
    Json(out).into_response()
}

async fn api_discovered_devices() -> impl IntoResponse {
    Json(discover_connected_devices().await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateDeviceBody {
    udid: String,
    name: Option<String>,
    wda_local_port: Option<u16>,
    mjpeg_local_port: Option<u16>,
    passcode: Option<String>,
    coordinate_profile: Option<String>,
    plugin_data: Option<HashMap<String, serde_json::Map<String, Value>>>,
}

async fn api_create_device(
    State(state): State<AppState>,
    Json(body): Json<CreateDeviceBody>,
) -> Response {
    let udid = body.udid.trim().to_string();
    if udid.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "Vui lòng nhập UDID thiết bị");
    }
    if let Some(code) = &body.passcode {
        if !DeviceRegistry::is_valid_passcode(code) {
            return json_error(
                StatusCode::BAD_REQUEST,
                "Mã khóa màn hình phải gồm ít nhất 4 chữ số",
            );
        }
    }
    let res = state
        .registry
        .mutate(|list| {
            if list.iter().any(|d| d.udid == udid) {
                anyhow::bail!("UDID này đã được đăng ký trước đó");
            }
            let (def_wda, def_mjpeg) = DeviceRegistry::next_free_ports(list);
            let dev = RegisteredDevice {
                udid: udid.clone(),
                name: body.name.unwrap_or_else(|| udid.clone()),
                os_version: None,
                product_type: None,
                wda_local_port: Some(body.wda_local_port.unwrap_or(def_wda)),
                mjpeg_local_port: Some(body.mjpeg_local_port.unwrap_or(def_mjpeg)),
                coordinate_profile: body.coordinate_profile,
                passcode: body.passcode,
                coordinates: None,
                disabled: false,
                plugin_data: body.plugin_data.unwrap_or_default(),
            };
            list.push(dev.clone());
            Ok(dev)
        })
        .await;

    match res {
        Ok(created) => (StatusCode::CREATED, Json(created.redact(None))).into_response(),
        Err(e) => json_error(StatusCode::CONFLICT, e.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchDeviceBody {
    name: Option<String>,
    wda_local_port: Option<u16>,
    mjpeg_local_port: Option<u16>,
    passcode: Option<String>,
    coordinate_profile: Option<String>,
    coordinates: Option<HashMap<String, Point>>,
    disabled: Option<bool>,
}

async fn api_patch_device(
    State(state): State<AppState>,
    Path(udid): Path<String>,
    Json(body): Json<PatchDeviceBody>,
) -> Response {
    if let Some(code) = &body.passcode {
        if !code.is_empty() && !DeviceRegistry::is_valid_passcode(code) {
            return json_error(
                StatusCode::BAD_REQUEST,
                "Mã khóa màn hình phải gồm ít nhất 4 chữ số",
            );
        }
    }
    if body.disabled == Some(true) {
        if let Ok(Some(_)) = state.scheduler.active_execution(&udid).await {
            return json_error(
                StatusCode::CONFLICT,
                "Vui lòng dừng tác vụ đang chạy trước khi ngắt kết nối thiết bị",
            );
        }
    }

    let res = state
        .registry
        .mutate(|list| {
            let dev = list
                .iter_mut()
                .find(|d| d.udid == udid)
                .ok_or_else(|| anyhow::anyhow!("Không tìm thấy thiết bị"))?;
            if let Some(name) = body.name {
                dev.name = name;
            }
            if let Some(p) = body.wda_local_port {
                dev.wda_local_port = Some(p);
            }
            if let Some(p) = body.mjpeg_local_port {
                dev.mjpeg_local_port = Some(p);
            }
            if let Some(prof) = body.coordinate_profile {
                dev.coordinate_profile = Some(prof);
            }
            if let Some(dis) = body.disabled {
                dev.disabled = dis;
            }
            if let Some(code) = body.passcode {
                dev.passcode = if code.is_empty() { None } else { Some(code) };
            }
            if let Some(coords) = body.coordinates {
                let valid =
                    validate_coordinate_overrides(&coords, dev.coordinate_profile.as_deref())?;
                dev.coordinates = if valid.is_empty() { None } else { Some(valid) };
            }
            Ok(dev.clone())
        })
        .await;

    match res {
        Ok(updated) => Json(updated.redact(None)).into_response(),
        Err(e) => json_error(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_delete_device(
    State(state): State<AppState>,
    Path(udid): Path<String>,
) -> Response {
    if let Ok(Some(_)) = state.scheduler.active_execution(&udid).await {
        return json_error(
            StatusCode::CONFLICT,
            "Vui lòng dừng tác vụ đang chạy trước khi xóa thiết bị",
        );
    }
    if let Ok(schedules) = state.scheduler.list_schedules(500, Some(&udid)).await {
        for s in schedules {
            if !matches!(s.status.as_str(), "cancelled" | "completed") {
                let _ = state.scheduler.set_schedule_status(&s.id, "cancelled").await;
            }
        }
    }
    let removed = state
        .registry
        .mutate(|list| {
            let before = list.len();
            list.retain(|d| d.udid != udid);
            Ok(list.len() < before)
        })
        .await;

    match removed {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => json_error(StatusCode::NOT_FOUND, "Không tìm thấy thiết bị"),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_device_coordinates(
    State(state): State<AppState>,
    Path(udid): Path<String>,
) -> Response {
    let dev = match state.registry.find(&udid).await {
        Ok(Some(d)) => d,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "Không tìm thấy thiết bị"),
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let base = match coordinates_for_profile(dev.coordinate_profile.as_deref()) {
        Ok(c) => c,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let effective = match resolve_device_coordinates(
        dev.coordinate_profile.as_deref(),
        dev.coordinates.as_ref(),
    ) {
        Ok(c) => c,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let points: Vec<Value> = CALIBRATABLE_POINTS
        .iter()
        .filter_map(|&name| {
            let def_pt = base.tiktok.get_point(name)?;
            let cur_pt = effective.tiktok.get_point(name)?;
            let overridden = dev
                .coordinates
                .as_ref()
                .is_some_and(|m| m.contains_key(name));
            Some(json!({
                "name": name,
                "label": point_label_vi(name),
                "default": def_pt,
                "current": cur_pt,
                "overridden": overridden
            }))
        })
        .collect();
    Json(json!({
        "profile": dev.coordinate_profile.unwrap_or_else(|| "iphone8".into()),
        "screenSize": base.screen_size,
        "points": points
    }))
    .into_response()
}

async fn api_device_connection(
    State(state): State<AppState>,
    Path(udid): Path<String>,
) -> Response {
    let Some(dev) = state.registry.find(&udid).await.ok().flatten() else {
        return json_error(StatusCode::NOT_FOUND, "Thiết bị chưa được đăng ký");
    };
    if let Some(status) = state.supervisor.status_for(&udid).await {
        return Json(status).into_response();
    }
    let wda_ok = state.remote.status_ok(&dev).await;
    let fallback = DeviceConnectionStatus {
        udid: dev.udid,
        physical: if wda_ok { "connected" } else { "disconnected" }.into(),
        wda: if wda_ok { "ready" } else { "disconnected" }.into(),
        appium: "unavailable".into(),
        managed: false,
        message: if wda_ok {
            "WDA đã sẵn sàng".into()
        } else {
            "Chưa kết nối WDA — hãy kiểm tra cáp USB".into()
        },
        retry_count: 0,
        updated_at: Utc::now(),
    };
    Json(fallback).into_response()
}

async fn api_device_reconnect(
    State(state): State<AppState>,
    Path(udid): Path<String>,
) -> Response {
    if let Ok(Some(_)) = state.scheduler.active_execution(&udid).await {
        return json_error(
            StatusCode::CONFLICT,
            "Không thể kết nối lại khi đang chạy tự động hóa",
        );
    }
    (
        StatusCode::ACCEPTED,
        Json(json!({ "ok": true, "message": "Trình giám sát WDA sẽ tự động kết nối lại" })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct AccountsBody {
    accounts: Vec<String>,
}

async fn api_device_accounts(
    State(state): State<AppState>,
    Path(udid): Path<String>,
    Json(body): Json<AccountsBody>,
) -> Response {
    let normalized = match normalize_tiktok_handles(&body.accounts) {
        Ok(a) => a,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let res = state
        .registry
        .mutate(|list| {
            let dev = list
                .iter_mut()
                .find(|d| d.udid == udid)
                .ok_or_else(|| anyhow::anyhow!("Thiết bị chưa được đăng ký"))?;
            set_device_tiktok_accounts(dev, normalized.clone());
            Ok(())
        })
        .await;
    match res {
        Ok(()) => Json(json!({ "accounts": normalized })).into_response(),
        Err(e) => json_error(StatusCode::NOT_FOUND, e.to_string()),
    }
}

// --- Remote WDA Endpoints ---

async fn api_remote_info(State(state): State<AppState>, Path(udid): Path<String>) -> Response {
    match state.remote.get_screen_info(&udid).await {
        Ok(screen) => Json(json!({ "udid": udid, "screen": screen })).into_response(),
        Err(e) => json_error(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    }
}

async fn api_remote_screenshot(
    State(state): State<AppState>,
    Path(udid): Path<String>,
) -> Response {
    match state.remote.get_screenshot(&udid).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CACHE_CONTROL, "no-store")],
        )
            .into_response(),
    }
}

async fn api_remote_stream(State(state): State<AppState>, Path(udid): Path<String>) -> Response {
    match state.remote.get_mjpeg_stream(&udid).await {
        Ok(upstream) => {
            let ct = upstream
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("multipart/x-mixed-replace; boundary=--BoundaryString")
                .to_string();
            let stream = upstream.bytes_stream();
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, ct)
                .header(header::CACHE_CONTROL, "no-store, no-cache, must-revalidate")
                .body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(e) => json_error(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    }
}

async fn api_remote_action(
    State(state): State<AppState>,
    Path(udid): Path<String>,
    Json(action): Json<RemoteAction>,
) -> Response {
    if let Ok(Some(_)) = state.scheduler.active_execution(&udid).await {
        return json_error(
            StatusCode::CONFLICT,
            "Điều khiển tay tạm khóa khi tác vụ tự động đang chạy",
        );
    }
    match state.remote.perform_action(&udid, &action).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => json_error(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    }
}

// --- TikTok Post Multipart Upload ---

async fn api_current_tiktok_post(
    State(state): State<AppState>,
    Path(udid): Path<String>,
) -> Response {
    let list = state
        .scheduler
        .list_executions(25, Some(&udid))
        .await
        .unwrap_or_default();
    if let Some(latest) = list
        .into_iter()
        .find(|e| e.plugin_id == TIKTOK_PLUGIN_ID && e.task_type == "post")
    {
        if let Ok(Some(detail)) = state.scheduler.execution_detail(&latest.id).await {
            return Json(detail).into_response();
        }
    }
    Json(json!({ "status": "idle", "logs": [] })).into_response()
}

async fn api_create_tiktok_post(
    State(state): State<AppState>,
    Path(udid): Path<String>,
    mut multipart: Multipart,
) -> Response {
    let Some(device) = state.registry.find(&udid).await.ok().flatten() else {
        return json_error(StatusCode::NOT_FOUND, "Thiết bị chưa được đăng ký");
    };
    if device.disabled {
        return json_error(
            StatusCode::CONFLICT,
            "Thiết bị đang tạm ngắt — hãy kết nối lại trước khi đăng bài",
        );
    }

    let upload_dir = state.scheduler.data_dir().join("assets");
    if let Err(e) = tokio::fs::create_dir_all(&upload_dir).await {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }

    let mut fields: HashMap<String, String> = HashMap::new();
    let mut new_assets: Vec<NewAssetInput> = Vec::new();

    while let Ok(Some(mut field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "media" {
            let orig_name = field
                .file_name()
                .unwrap_or("upload.bin")
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect::<String>();
            let mime = field
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_string();
            let id = Uuid::new_v4().to_string();
            let rel_path = format!("assets/{}-{}", id, orig_name);
            let full_path = state.scheduler.data_dir().join(&rel_path);

            let mut file = match tokio::fs::File::create(&full_path).await {
                Ok(f) => f,
                Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            };
            let mut hasher = Sha256::new();
            let mut size = 0i64;
            while let Ok(Some(chunk)) = field.chunk().await {
                size += chunk.len() as i64;
                hasher.update(&chunk);
                if let Err(e) = file.write_all(&chunk).await {
                    return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
                }
            }
            let sha256 = format!("{:x}", hasher.finalize());
            new_assets.push(NewAssetInput {
                relative_path: rel_path,
                original_name: orig_name,
                mime_type: mime,
                size,
                sha256,
            });
        } else if let Ok(text) = field.text().await {
            fields.insert(name, text);
        }
    }

    if new_assets.is_empty() || new_assets.len() > 3 {
        return json_error(StatusCode::BAD_REQUEST, "Vui lòng chọn từ 1 đến 3 tệp media");
    }

    let videos = new_assets
        .iter()
        .filter(|a| a.mime_type.starts_with("video/"))
        .count();
    let images = new_assets
        .iter()
        .filter(|a| a.mime_type.starts_with("image/"))
        .count();
    if !((videos == 1 && new_assets.len() == 1) || images == new_assets.len()) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Chỉ được tải lên đúng 1 video HOẶC 1 đến 3 ảnh slideshow",
        );
    }

    let stored = match state.scheduler.register_assets(new_assets).await {
        Ok(s) => s,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let asset_ids: Vec<String> = stored.iter().map(|a| a.id.clone()).collect();

    let destination = fields
        .get("destination")
        .cloned()
        .unwrap_or_else(|| "draft".into());
    let account = fields.get("account").cloned().unwrap_or_default();
    let caption = fields
        .get("caption")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let music_url = fields
        .get("musicUrl")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let recurring_confirmed = fields
        .get("recurringPublishConfirmed")
        .is_some_and(|v| v == "true");
    let timing: ScheduleTiming = fields
        .get("timing")
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(ScheduleTiming::Now);

    let payload = json!({
        "media": stored.iter().map(|a| json!({
            "assetId": a.id, "name": a.name, "mimeType": a.mime_type
        })).collect::<Vec<_>>(),
        "destination": destination,
        "account": account,
        "caption": caption,
        "musicUrl": music_url,
        "recurringPublishConfirmed": recurring_confirmed,
    });

    match state
        .scheduler
        .create_task(CreateTaskInput {
            device_udid: udid,
            task: TaskEnvelope {
                plugin_id: TIKTOK_PLUGIN_ID.into(),
                task_type: "post".into(),
                task_version: 1,
                payload,
            },
            timing,
            run_window_minutes: None,
            asset_ids: asset_ids.clone(),
        })
        .await
    {
        Ok(sched) => (StatusCode::ACCEPTED, Json(sched)).into_response(),
        Err(e) => {
            let _ = state.scheduler.delete_assets(&asset_ids).await;
            json_error(StatusCode::BAD_REQUEST, e.to_string())
        }
    }
}

// --- Registration Wizard API ---

async fn api_reg_candidates(State(state): State<AppState>) -> Response {
    match state.registrations.candidates().await {
        Ok(devices) => Json(json!({ "devices": devices })).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RegCreateBody {
    udid: String,
}

async fn api_reg_create(
    State(state): State<AppState>,
    Json(body): Json<RegCreateBody>,
) -> Response {
    if body.udid.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "Vui lòng nhập UDID thiết bị");
    }
    match state.registrations.create(body.udid.trim().to_string()).await {
        Ok(draft) => (StatusCode::CREATED, Json(draft)).into_response(),
        Err(e) => json_error(StatusCode::CONFLICT, e.to_string()),
    }
}

async fn api_reg_get(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.registrations.get(&id).await {
        Some(draft) => Json(draft).into_response(),
        None => json_error(StatusCode::NOT_FOUND, "Không tìm thấy phiên đăng ký"),
    }
}

async fn api_reg_update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RegistrationUpdate>,
) -> Response {
    match state.registrations.update(&id, body).await {
        Ok(draft) => Json(draft).into_response(),
        Err(e) => json_error(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RegActionBody {
    #[serde(default)]
    authorize_team_registration: bool,
}

async fn api_reg_action(
    State(state): State<AppState>,
    Path((id, action)): Path<(String, String)>,
    body: Option<Json<RegActionBody>>,
) -> Response {
    let auth = body.map(|b| b.authorize_team_registration).unwrap_or(false);
    match state.registrations.run_action(&id, &action, auth).await {
        Ok(draft) => Json(draft).into_response(),
        Err(e) => json_error(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_reg_cancel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    state.registrations.cancel(&id).await;
    StatusCode::NO_CONTENT.into_response()
}

// --- Schedules & Executions API ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceFilterQuery {
    device_udid: Option<String>,
}

async fn api_list_schedules(
    State(state): State<AppState>,
    Query(q): Query<DeviceFilterQuery>,
) -> Response {
    match state
        .scheduler
        .list_schedules(200, q.device_udid.as_deref())
        .await
    {
        Ok(schedules) => Json(json!({ "schedules": schedules })).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_create_schedule(
    State(state): State<AppState>,
    Json(body): Json<CreateTaskInput>,
) -> Response {
    let Some(device) = state.registry.find(&body.device_udid).await.ok().flatten() else {
        return json_error(StatusCode::NOT_FOUND, "Thiết bị chưa được đăng ký");
    };
    if device.disabled {
        return json_error(
            StatusCode::CONFLICT,
            "Thiết bị đang tạm ngắt — hãy kết nối lại trước khi lên lịch",
        );
    }
    match state.scheduler.create_task(body).await {
        Ok(sched) => (StatusCode::CREATED, Json(sched)).into_response(),
        Err(e) => json_error(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct StatusBody {
    status: String,
}

async fn change_schedule_status(state: &AppState, id: &str, status: &str) -> Response {
    match state.scheduler.set_schedule_status(id, status).await {
        Ok(Some(sched)) => Json(sched).into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, "Không tìm thấy lịch trình"),
        Err(e) => json_error(StatusCode::CONFLICT, e.to_string()),
    }
}

async fn api_schedule_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<StatusBody>,
) -> Response {
    change_schedule_status(&state, &id, &body.status).await
}

async fn api_schedule_pause(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    change_schedule_status(&state, &id, "paused").await
}

async fn api_schedule_resume(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    change_schedule_status(&state, &id, "active").await
}

async fn api_schedule_cancel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    change_schedule_status(&state, &id, "cancelled").await
}

async fn api_list_executions(
    State(state): State<AppState>,
    Query(q): Query<DeviceFilterQuery>,
) -> Response {
    match state
        .scheduler
        .list_executions(200, q.device_udid.as_deref())
        .await
    {
        Ok(executions) => Json(json!({ "executions": executions })).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_get_execution(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.scheduler.execution_detail(&id).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, "Không tìm thấy lượt thực thi"),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_stop_execution(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    state.worker.signal_stop(&id).await;
    match state.scheduler.request_stop(&id).await {
        Ok("not-found") => json_error(StatusCode::NOT_FOUND, "Không tìm thấy lượt thực thi"),
        Ok(result) => Json(json!({ "result": result })).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_retry_execution(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.scheduler.retry_execution(&id).await {
        Ok(Some(exec)) => Json(exec).into_response(),
        Ok(None) => json_error(
            StatusCode::CONFLICT,
            "Lượt thực thi này không thể chạy lại",
        ),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// --- Assets API ---

async fn api_upload_assets(State(state): State<AppState>, mut multipart: Multipart) -> Response {
    let upload_dir = state.scheduler.data_dir().join("uploads");
    if let Err(e) = tokio::fs::create_dir_all(&upload_dir).await {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    let mut created = Vec::new();
    while let Ok(Some(mut field)) = multipart.next_field().await {
        let orig_name = field.file_name().unwrap_or("file.bin").to_string();
        let mime = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_string();
        let id = Uuid::new_v4().to_string();
        let rel_path = format!("uploads/{}", id);
        let full_path = state.scheduler.data_dir().join(&rel_path);
        let mut file = match tokio::fs::File::create(&full_path).await {
            Ok(f) => f,
            Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
        let mut hasher = Sha256::new();
        let mut size = 0i64;
        while let Ok(Some(chunk)) = field.chunk().await {
            size += chunk.len() as i64;
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk).await {
                return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
            }
        }
        created.push(NewAssetInput {
            relative_path: rel_path,
            original_name: orig_name,
            mime_type: mime,
            size,
            sha256: format!("{:x}", hasher.finalize()),
        });
    }
    match state.scheduler.register_assets(created).await {
        Ok(stored) => (StatusCode::CREATED, Json(stored)).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteAssetsBody {
    asset_ids: Vec<String>,
}

async fn api_delete_assets(
    State(state): State<AppState>,
    Json(body): Json<DeleteAssetsBody>,
) -> Response {
    let _ = state.scheduler.delete_assets(&body.asset_ids).await;
    StatusCode::NO_CONTENT.into_response()
}
