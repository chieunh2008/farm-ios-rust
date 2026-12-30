use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use rand::Rng;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use crate::devices::coordinates::resolve_device_coordinates;
use crate::devices::wda_remote::WdaRemoteClient;
use crate::plugin::{DoomscrollPayload, PostPayload};
use crate::tiktok::doomscroll_profile::{
    decide_like, decide_linger, decide_save, pick_watch_duration_ms,
};
use crate::tiktok::humanizer::{
    bezier_swipe_sequence, human_delay, jitter_tap_point, press_duration, typing_plan,
    HumanizerConfig,
};
use crate::tiktok::pixel::is_red_checkbox_checked;
use crate::tiktok::post_layout::recent_picker_targets;
use crate::types::{Point, RegisteredDevice, StoredAsset};

async fn cancellable_sleep(ms: u64, cancel: &CancellationToken) -> bool {
    if ms == 0 {
        return !cancel.is_cancelled();
    }
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = sleep(Duration::from_millis(ms)) => true,
    }
}

/// Thực thi phiên Lướt TikTok tự động (Doomscroll) trực tiếp qua WebDriverAgent.
pub async fn run_doomscroll<F, Fut>(
    device: &RegisteredDevice,
    payload: &DoomscrollPayload,
    tiktok_bundle_id: &str,
    remote: &WdaRemoteClient,
    cancel: CancellationToken,
    mut log: F,
) -> Result<()>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let humanizer = HumanizerConfig::from_env();
    let coords = resolve_device_coordinates(
        device.coordinate_profile.as_deref(),
        device.coordinates.as_ref(),
    )?;
    let wda_base = WdaRemoteClient::wda_base_url(device);
    let profile = payload.personality.config();

    log(format!(
        "Bắt đầu lướt TikTok · Chế độ: {} · Thời lượng: {} phút · Humanizer: {}",
        payload.personality.label_vi(),
        payload.duration_minutes,
        if humanizer.enabled { "BẬT" } else { "TẮT" }
    ))
    .await;

    if let Some(account) = &payload.account {
        let allowed = device.tiktok_accounts();
        if !allowed.is_empty() && !allowed.iter().any(|a| a == account) {
            return Err(anyhow!(
                "Tài khoản '{}' chưa được khai báo cho thiết bị {}",
                account,
                device.name
            ));
        }
        log(format!("Tài khoản mục tiêu: {}", account)).await;
    }

    if !remote.status_ok(device).await {
        return Err(anyhow!(
            "WebDriverAgent trên {} ({}) chưa sẵn sàng. Hãy kiểm tra cáp USB và chạy WDA trước.",
            device.name,
            wda_base
        ));
    }

    log("Kiểm tra khóa màn hình và mở khóa nếu cần...".into()).await;
    remote.unlock_device(device).await?;

    log(format!("Mở ứng dụng TikTok ({})...", tiktok_bundle_id)).await;
    remote.activate_app(&wda_base, tiktok_bundle_id).await?;
    if !cancellable_sleep(2500, &cancel).await {
        log("Đã dừng theo yêu cầu người dùng.".into()).await;
        return Ok(());
    }

    let deadline = Instant::now() + Duration::from_secs(payload.duration_minutes as u64 * 60);
    let mut videos_watched = 0u32;
    let mut likes = 0u32;
    let mut saves = 0u32;

    while Instant::now() < deadline && !cancel.is_cancelled() {
        let mut rng_fn = || rand::thread_rng().gen::<f64>();
        let watch_ms = pick_watch_duration_ms(&profile, &mut rng_fn);
        let (linger, extra_ms) = decide_linger(&profile, &mut rng_fn);
        let remaining_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u64;
        let total_wait = (watch_ms + extra_ms).min(remaining_ms);

        videos_watched += 1;
        log(format!(
            "Video #{}: xem {:.1} giây{}",
            videos_watched,
            total_wait as f64 / 1000.0,
            if linger { " (xem kỹ)" } else { "" }
        ))
        .await;

        if !cancellable_sleep(total_wait, &cancel).await {
            break;
        }

        if payload.like_enabled && decide_like(&profile, &mut rng_fn) {
            let pt = jitter_tap_point(
                &humanizer,
                coords.tiktok.like.x,
                coords.tiktok.like.y,
                coords.screen_size.width,
                coords.screen_size.height,
                &mut rng_fn,
            );
            let hold = press_duration(&humanizer, &mut rng_fn);
            remote.send_tap(&wda_base, pt.x, pt.y, hold).await?;
            likes += 1;
            log(format!("  ♥ Đã thả tim tại ({}, {})", pt.x, pt.y)).await;
            let pause = human_delay(&humanizer, 350, &mut rng_fn);
            if !cancellable_sleep(pause, &cancel).await {
                break;
            }
        }

        if payload.save_enabled && decide_save(&profile, &mut rng_fn) {
            let pt = jitter_tap_point(
                &humanizer,
                coords.tiktok.save.x,
                coords.tiktok.save.y,
                coords.screen_size.width,
                coords.screen_size.height,
                &mut rng_fn,
            );
            let hold = press_duration(&humanizer, &mut rng_fn);
            remote.send_tap(&wda_base, pt.x, pt.y, hold).await?;
            saves += 1;
            log(format!("  🔖 Đã bấm Lưu tại ({}, {})", pt.x, pt.y)).await;
            let pause = human_delay(&humanizer, 350, &mut rng_fn);
            if !cancellable_sleep(pause, &cancel).await {
                break;
            }
        }

        if Instant::now() >= deadline || cancel.is_cancelled() {
            break;
        }

        let swipe_path = bezier_swipe_sequence(
            &humanizer,
            coords.tiktok.swipe.x,
            coords.tiktok.swipe.start_y,
            coords.tiktok.swipe.x,
            coords.tiktok.swipe.end_y,
            coords.screen_size.width,
            coords.screen_size.height,
            coords.tiktok.swipe.duration_ms,
            &mut rng_fn,
        );
        remote.send_bezier_swipe(&wda_base, &swipe_path).await?;
    }

    log(format!(
        "Hoàn tất phiên lướt TikTok! Đã xem {} video, thả tim {}, lưu {}.",
        videos_watched, likes, saves
    ))
    .await;
    Ok(())
}

/// Thực thi tác vụ Đăng bài TikTok (1 video hoặc 1–3 ảnh slideshow, Lưu nháp hoặc Đăng công khai).
pub async fn run_post<F, Fut>(
    device: &RegisteredDevice,
    payload: &PostPayload,
    assets: &[StoredAsset],
    tiktok_bundle_id: &str,
    remote: &WdaRemoteClient,
    mut log: F,
) -> Result<()>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let humanizer = HumanizerConfig::from_env();
    let coords = resolve_device_coordinates(
        device.coordinate_profile.as_deref(),
        device.coordinates.as_ref(),
    )?;
    let wda_base = WdaRemoteClient::wda_base_url(device);

    log(format!(
        "Bắt đầu đăng bài TikTok · Tài khoản: {} · Chế độ: {} · Số tệp: {}",
        payload.account,
        if payload.destination == "publish" {
            "Đăng công khai"
        } else {
            "Lưu nháp"
        },
        payload.media.len()
    ))
    .await;

    if !remote.status_ok(device).await {
        return Err(anyhow!(
            "WebDriverAgent trên {} ({}) chưa sẵn sàng.",
            device.name,
            wda_base
        ));
    }

    // 1. Nhập media vào Photos trên iPhone theo thứ tự đảo ngược để mục mới nhất nằm đúng thứ tự
    let mut asset_count = 0usize;
    for (idx, item) in payload.media.iter().rev().enumerate() {
        let stored = assets
            .iter()
            .find(|a| a.id == item.asset_id)
            .ok_or_else(|| anyhow!("Thiếu tệp media {}", item.asset_id))?;
        let data = tokio::fs::read(&stored.path).await?;
        log(format!(
            "Đang chuyển tệp {}/{} sang iPhone: {} ({:.1} MB)",
            idx + 1,
            payload.media.len(),
            item.name,
            data.len() as f64 / 1_048_576.0
        ))
        .await;
        asset_count = remote
            .import_media(&wda_base, &item.name, &item.mime_type, &data)
            .await?;
    }

    let mut rng_fn = || rand::thread_rng().gen::<f64>();

    log("Mở khóa iPhone và khởi chạy TikTok...".into()).await;
    remote.unlock_device(device).await?;
    remote.activate_app(&wda_base, tiktok_bundle_id).await?;
    sleep(Duration::from_millis(human_delay(&humanizer, 2500, &mut rng_fn))).await;

    // 2. Mở giao diện tạo bài (+) và Tải lên (Upload)
    tap_human(remote, &wda_base, &humanizer, coords.tiktok.create, &coords, &mut rng_fn).await?;
    sleep(Duration::from_millis(human_delay(&humanizer, 2500, &mut rng_fn))).await;
    tap_human(remote, &wda_base, &humanizer, coords.tiktok.upload, &coords, &mut rng_fn).await?;
    sleep(Duration::from_millis(human_delay(&humanizer, 2500, &mut rng_fn))).await;

    // 3. Chọn ảnh/video từ thư viện Photos Recents
    let count = payload.media.len();
    if count > 1 {
        ensure_checkbox(
            remote,
            &wda_base,
            &device.udid,
            coords.tiktok.select_multiple,
            "Chọn nhiều ảnh",
            true,
            &mut log,
        )
        .await?;
        let targets = recent_picker_targets(asset_count, count, &coords.tiktok.picker);
        for (i, pt) in targets.into_iter().enumerate() {
            tap_human(remote, &wda_base, &humanizer, pt, &coords, &mut rng_fn).await?;
            log(format!("Đã chọn ảnh {}/{}", i + 1, count)).await;
            sleep(Duration::from_millis(human_delay(&humanizer, 600, &mut rng_fn))).await;
        }
        ensure_checkbox(
            remote,
            &wda_base,
            &device.udid,
            coords.tiktok.use_layout,
            "Dùng bố cục (Layout)",
            false,
            &mut log,
        )
        .await?;
    } else {
        let latest_idx = asset_count.saturating_sub(1);
        let col = (latest_idx % 3) as i32;
        let pt = Point {
            x: coords.tiktok.picker.cell_x + col * coords.tiktok.picker.cell_step,
            y: coords.tiktok.picker.cell_y,
        };
        tap_human(remote, &wda_base, &humanizer, pt, &coords, &mut rng_fn).await?;
        sleep(Duration::from_millis(human_delay(&humanizer, 1000, &mut rng_fn))).await;
    }

    tap_human(remote, &wda_base, &humanizer, coords.tiktok.picker_next, &coords, &mut rng_fn).await?;
    sleep(Duration::from_millis(human_delay(&humanizer, 3000, &mut rng_fn))).await;
    tap_human(remote, &wda_base, &humanizer, coords.tiktok.editor_next, &coords, &mut rng_fn).await?;
    sleep(Duration::from_millis(human_delay(&humanizer, 3000, &mut rng_fn))).await;

    // 4. Nhập mô tả (Caption) nếu có
    if let Some(caption) = &payload.caption {
        if !caption.trim().is_empty() {
            log("Đang nhập mô tả (caption)...".into()).await;
            tap_human(remote, &wda_base, &humanizer, coords.tiktok.caption, &coords, &mut rng_fn).await?;
            sleep(Duration::from_millis(human_delay(&humanizer, 600, &mut rng_fn))).await;
            let plan = typing_plan(&humanizer, caption, &mut rng_fn);
            for (i, chunk) in plan.into_iter().enumerate() {
                if i > 0 && chunk.delay_ms > 0 {
                    sleep(Duration::from_millis(chunk.delay_ms)).await;
                }
                remote.send_keys(&wda_base, &chunk.text).await?;
            }
            sleep(Duration::from_millis(human_delay(&humanizer, 500, &mut rng_fn))).await;
            tap_human(
                remote,
                &wda_base,
                &humanizer,
                coords.tiktok.keyboard_back,
                &coords,
                &mut rng_fn,
            )
            .await?;
            sleep(Duration::from_millis(human_delay(&humanizer, 800, &mut rng_fn))).await;
        }
    }

    // 5. Lưu nháp hoặc Đăng công khai
    let final_pt = if payload.destination == "publish" {
        log("Bấm nút Đăng công khai (Post)...".into()).await;
        coords.tiktok.finish
    } else {
        log("Bấm nút Lưu vào Bản nháp (Drafts)...".into()).await;
        coords.tiktok.draft
    };
    tap_human(remote, &wda_base, &humanizer, final_pt, &coords, &mut rng_fn).await?;

    // Giữ nguyên nguyên tắc an toàn tối thiểu 60s chờ tải lên khi đăng công khai
    let settle_ms = if payload.destination == "publish" {
        60_000
    } else {
        5_000
    };
    log(format!(
        "Đang chờ {} giây để TikTok hoàn tất xử lý bài đăng...",
        settle_ms / 1000
    ))
    .await;
    sleep(Duration::from_millis(settle_ms)).await;
    log("Hoàn tất tác vụ đăng bài TikTok!".into()).await;
    Ok(())
}

async fn tap_human<F: FnMut() -> f64>(
    remote: &WdaRemoteClient,
    wda_base: &str,
    humanizer: &HumanizerConfig,
    target: Point,
    coords: &crate::devices::coordinates::DeviceCoordinates,
    rng: &mut F,
) -> Result<()> {
    let pt = jitter_tap_point(
        humanizer,
        target.x,
        target.y,
        coords.screen_size.width,
        coords.screen_size.height,
        rng,
    );
    let hold = press_duration(humanizer, rng);
    remote.send_tap(wda_base, pt.x, pt.y, hold).await
}

async fn ensure_checkbox<F, Fut>(
    remote: &WdaRemoteClient,
    wda_base: &str,
    udid: &str,
    point: Point,
    label: &str,
    desired: bool,
    log: &mut F,
) -> Result<()>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let screen = remote.get_screen_info(udid).await?;
    for attempt in 1..=3 {
        let shot = remote.get_screenshot(udid).await?;
        let checked = is_red_checkbox_checked(&shot, point, screen.scale)?;
        if checked == desired {
            log(format!(
                "Xác nhận '{}' đang ở trạng thái {}",
                label,
                if desired { "BẬT" } else { "TẮT" }
            ))
            .await;
            return Ok(());
        }
        remote.send_tap(wda_base, point.x, point.y, 90).await?;
        log(format!("Chạm '{}' (lần thử {})", label, attempt)).await;
        sleep(Duration::from_millis(900)).await;
    }
    Err(anyhow!(
        "Không thể chuyển '{}' sang trạng thái {} sau 3 lần thử",
        label,
        if desired { "BẬT" } else { "TẮT" }
    ))
}
