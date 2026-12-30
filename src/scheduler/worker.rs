use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::Mutex;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use crate::devices::registry::DeviceRegistry;
use crate::devices::wda_remote::WdaRemoteClient;
use crate::plugin::{DoomscrollPayload, PluginRegistry, PostPayload, TIKTOK_PLUGIN_ID};
use crate::scheduler::repository::SchedulerRepository;
use crate::tiktok::automation::{run_doomscroll, run_post};
use crate::types::ExecutionRow;

/// Worker nền tự động biến lịch trình đến hạn thành tác vụ và thực thi tuần tự trên từng iPhone.
#[derive(Clone)]
pub struct SchedulerWorker {
    repo: SchedulerRepository,
    registry: DeviceRegistry,
    remote: WdaRemoteClient,
    plugins: PluginRegistry,
    tiktok_bundle_id: String,
    running_tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl SchedulerWorker {
    pub fn new(
        repo: SchedulerRepository,
        registry: DeviceRegistry,
        remote: WdaRemoteClient,
        plugins: PluginRegistry,
        tiktok_bundle_id: String,
    ) -> Self {
        Self {
            repo,
            registry,
            remote,
            plugins,
            tiktok_bundle_id,
            running_tokens: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn signal_stop(&self, execution_id: &str) {
        if let Some(tok) = self.running_tokens.lock().await.get(execution_id) {
            tok.cancel();
        }
    }

    pub async fn run_loop(&self, shutdown: CancellationToken) {
        info!("Khởi động Worker xử lý lịch trình tự động (kiểm tra mỗi 5 giây)");
        loop {
            if let Err(err) = self.tick(&shutdown).await {
                error!("Lỗi vòng lặp worker: {:#}", err);
            }
            tokio::select! {
                _ = shutdown.cancelled() => {
                    info!("Đang dừng Scheduler Worker...");
                    break;
                }
                _ = sleep(Duration::from_secs(5)) => {}
            }
        }
    }

    async fn tick(&self, shutdown: &CancellationToken) -> anyhow::Result<()> {
        let now = Utc::now();
        let _ = self.repo.materialize_due(now).await?;

        // Kiểm tra các execution đang chạy nhưng có yêu cầu dừng trong DB
        let devices = self.registry.load().await?;
        for device in devices {
            if device.disabled {
                continue;
            }
            if let Some(active) = self.repo.active_execution(&device.udid).await? {
                if active.stop_requested_at.is_some() {
                    self.signal_stop(&active.id).await;
                }
                continue;
            }

            if let Some(next_job) = self.repo.next_queued_for_device(&device.udid).await? {
                if Utc::now() > next_job.deadline_at {
                    let _ = self
                        .repo
                        .finish_execution(
                            &next_job.id,
                            0,
                            "skipped",
                            None,
                            Some("Quá thời gian chờ cho phép (run window đã hết hạn)"),
                        )
                        .await;
                    continue;
                }

                let worker = self.clone();
                let exec_token = shutdown.child_token();
                {
                    let mut guard = self.running_tokens.lock().await;
                    if guard.contains_key(&next_job.id) {
                        continue;
                    }
                    guard.insert(next_job.id.clone(), exec_token.clone());
                }

                tokio::spawn(async move {
                    worker.execute_job(next_job, exec_token).await;
                });
            }
        }
        Ok(())
    }

    async fn execute_job(&self, exec: ExecutionRow, cancel: CancellationToken) {
        let policy = self.plugins.retry_policy(&exec.task_type);
        let max_attempts = (policy.retry_limit + 1).max(1);
        let mut final_err: Option<String> = None;

        for attempt in 1..=max_attempts {
            if cancel.is_cancelled() {
                let _ = self
                    .repo
                    .finish_execution(&exec.id, attempt, "stopped", None, Some("Đã dừng theo yêu cầu"))
                    .await;
                self.running_tokens.lock().await.remove(&exec.id);
                return;
            }

            if let Err(err) = self.repo.mark_execution_running(&exec.id, attempt).await {
                error!("Không thể đánh dấu running cho {}: {}", exec.id, err);
                break;
            }

            let device = match self.registry.find(&exec.device_udid).await {
                Ok(Some(d)) if !d.disabled => d,
                _ => {
                    let msg = "Thiết bị không tồn tại hoặc đã bị ngắt kết nối";
                    let _ = self
                        .repo
                        .append_log(&exec.id, attempt, msg)
                        .await;
                    let _ = self
                        .repo
                        .finish_execution(&exec.id, attempt, "failed", Some(1), Some(msg))
                        .await;
                    self.running_tokens.lock().await.remove(&exec.id);
                    return;
                }
            };

            let repo_for_log = self.repo.clone();
            let exec_id_for_log = exec.id.clone();
            let log_cb = move |line: String| {
                let repo = repo_for_log.clone();
                let eid = exec_id_for_log.clone();
                async move {
                    let stamped = format!("[{}] {}", Utc::now().format("%H:%M:%S"), line);
                    let _ = repo.append_log(&eid, attempt, &stamped).await;
                }
            };

            let result = if exec.plugin_id == TIKTOK_PLUGIN_ID && exec.task_type == "doomscroll" {
                match serde_json::from_value::<DoomscrollPayload>(exec.payload.clone()) {
                    Ok(payload) => {
                        run_doomscroll(
                            &device,
                            &payload,
                            &self.tiktok_bundle_id,
                            &self.remote,
                            cancel.clone(),
                            log_cb,
                        )
                        .await
                    }
                    Err(e) => Err(anyhow::anyhow!("Payload doomscroll lỗi: {}", e)),
                }
            } else if exec.plugin_id == TIKTOK_PLUGIN_ID && exec.task_type == "post" {
                match serde_json::from_value::<PostPayload>(exec.payload.clone()) {
                    Ok(payload) => {
                        let asset_ids: Vec<String> =
                            payload.media.iter().map(|m| m.asset_id.clone()).collect();
                        match self.repo.assets_for_ids(&asset_ids).await {
                            Ok(assets) => {
                                run_post(
                                    &device,
                                    &payload,
                                    &assets,
                                    &self.tiktok_bundle_id,
                                    &self.remote,
                                    log_cb,
                                )
                                .await
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(anyhow::anyhow!("Payload post lỗi: {}", e)),
                }
            } else {
                Err(anyhow::anyhow!(
                    "Không hỗ trợ tác vụ {}/{}@v{}",
                    exec.plugin_id,
                    exec.task_type,
                    exec.task_version
                ))
            };

            match result {
                Ok(()) => {
                    let status = if cancel.is_cancelled() {
                        "stopped"
                    } else {
                        "succeeded"
                    };
                    let _ = self
                        .repo
                        .finish_execution(&exec.id, attempt, status, Some(0), None)
                        .await;
                    self.running_tokens.lock().await.remove(&exec.id);
                    return;
                }
                Err(err) => {
                    let msg = err.to_string();
                    let _ = self
                        .repo
                        .append_log(
                            &exec.id,
                            attempt,
                            &format!("[{}] LỖI (lần thử {}/{}): {}", Utc::now().format("%H:%M:%S"), attempt, max_attempts, msg),
                        )
                        .await;
                    final_err = Some(msg);
                    if attempt < max_attempts && !cancel.is_cancelled() {
                        let delay_secs = if policy.retry_backoff {
                            policy.retry_delay_seconds * attempt as u64
                        } else {
                            policy.retry_delay_seconds
                        };
                        let _ = self
                            .repo
                            .append_log(
                                &exec.id,
                                attempt,
                                &format!("Chờ {} giây trước khi thử lại...", delay_secs),
                            )
                            .await;
                        tokio::select! {
                            _ = cancel.cancelled() => break,
                            _ = sleep(Duration::from_secs(delay_secs)) => {}
                        }
                    }
                }
            }
        }

        let _ = self
            .repo
            .finish_execution(
                &exec.id,
                max_attempts,
                "failed",
                Some(1),
                final_err.as_deref(),
            )
            .await;
        self.running_tokens.lock().await.remove(&exec.id);
    }
}
