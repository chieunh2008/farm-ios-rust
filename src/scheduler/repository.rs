use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::plugin::PluginRegistry;
use crate::scheduler::recurrence::{initial_run_at, latest_due_occurrence, validate_timing};
use crate::types::{
    CreateTaskInput, ExecutionAttemptRow, ExecutionDetail, ExecutionRow, ScheduleRow,
    ScheduleTiming, StoredAsset,
};

pub struct NewAssetInput {
    pub relative_path: String,
    pub original_name: String,
    pub mime_type: String,
    pub size: i64,
    pub sha256: String,
}

/// Kho lưu trữ bền vững trên SQLite cho lịch trình, lượt chạy, log và tệp media.
#[derive(Clone)]
pub struct SchedulerRepository {
    pool: SqlitePool,
    plugins: PluginRegistry,
    data_dir: PathBuf,
}

impl SchedulerRepository {
    pub fn new(pool: SqlitePool, plugins: PluginRegistry, data_dir: PathBuf) -> Self {
        Self {
            pool,
            plugins,
            data_dir,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub async fn migrate(&self) -> Result<()> {
        let sql = include_str!("../../migrations/001_init.sql");
        for stmt in sql.split(';') {
            let trimmed = stmt.trim();
            if trimmed.is_empty() {
                continue;
            }
            sqlx::query(trimmed)
                .execute(&self.pool)
                .await
                .with_context(|| format!("Lỗi chạy migration SQL: {}", trimmed))?;
        }
        Ok(())
    }

    pub async fn create_task(&self, input: CreateTaskInput) -> Result<ScheduleRow> {
        let now = Utc::now();
        validate_timing(&input.timing, now)?;
        let validated_payload = self.plugins.validate_task(&input.task, &input.timing)?;
        let run_window = input.run_window_minutes.unwrap_or(30).clamp(1, 1440);
        let next_run = initial_run_at(&input.timing, now)?;
        let id = Uuid::new_v4().to_string();

        let payload_json = serde_json::to_string(&validated_payload)?;
        let timing_json = serde_json::to_string(&input.timing)?;
        let now_str = now.to_rfc3339();
        let next_str = next_run.to_rfc3339();

        sqlx::query(
            "INSERT INTO schedules
             (id, device_udid, plugin_id, task_type, task_version, payload_json, timing_json, status, run_window_minutes, next_run_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8, ?9, ?10, ?11)",
        )
        .bind(&id)
        .bind(&input.device_udid)
        .bind(&input.task.plugin_id)
        .bind(&input.task.task_type)
        .bind(input.task.task_version)
        .bind(&payload_json)
        .bind(&timing_json)
        .bind(run_window)
        .bind(&next_str)
        .bind(&now_str)
        .bind(&now_str)
        .execute(&self.pool)
        .await?;

        for asset_id in &input.asset_ids {
            sqlx::query("UPDATE assets SET schedule_id = ?1 WHERE id = ?2")
                .bind(&id)
                .bind(asset_id)
                .execute(&self.pool)
                .await?;
        }

        // Nếu là chạy ngay (`now`), tạo execution ngay lập tức để UI hiển thị liền
        if matches!(input.timing, ScheduleTiming::Now) {
            let _ = self.materialize_due(now).await;
        }

        self.schedule(&id)
            .await?
            .ok_or_else(|| anyhow!("Không đọc lại được lịch trình vừa tạo"))
    }

    pub async fn schedule(&self, id: &str) -> Result<Option<ScheduleRow>> {
        let row = sqlx::query("SELECT * FROM schedules WHERE id = ?1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(row_to_schedule).transpose()
    }

    pub async fn list_schedules(
        &self,
        limit: i64,
        device_udid: Option<&str>,
    ) -> Result<Vec<ScheduleRow>> {
        let rows = if let Some(udid) = device_udid {
            sqlx::query(
                "SELECT * FROM schedules WHERE device_udid = ?1 ORDER BY created_at DESC LIMIT ?2",
            )
            .bind(udid)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query("SELECT * FROM schedules ORDER BY created_at DESC LIMIT ?1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
        };
        rows.into_iter().map(row_to_schedule).collect()
    }

    pub async fn set_schedule_status(&self, id: &str, status: &str) -> Result<Option<ScheduleRow>> {
        let Some(current) = self.schedule(id).await? else {
            return Ok(None);
        };
        if matches!(current.status.as_str(), "completed" | "cancelled") && status != current.status {
            return Err(anyhow!(
                "Không thể thay đổi trạng thái của lịch trình đã hoàn thành hoặc đã hủy"
            ));
        }
        let now = Utc::now();
        let next_run_at = if status == "active" {
            Some(initial_run_at(&current.timing, now)?.to_rfc3339())
        } else if status == "cancelled" {
            None
        } else {
            current.next_run_at.map(|d| d.to_rfc3339())
        };

        sqlx::query(
            "UPDATE schedules SET status = ?1, next_run_at = ?2, updated_at = ?3 WHERE id = ?4",
        )
        .bind(status)
        .bind(next_run_at)
        .bind(now.to_rfc3339())
        .bind(id)
        .execute(&self.pool)
        .await?;

        self.schedule(id).await
    }

    pub async fn materialize_due(&self, now: DateTime<Utc>) -> Result<Vec<ExecutionRow>> {
        let rows = sqlx::query(
            "SELECT * FROM schedules WHERE status = 'active' AND next_run_at IS NOT NULL AND next_run_at <= ?1",
        )
        .bind(now.to_rfc3339())
        .fetch_all(&self.pool)
        .await?;

        let mut created = Vec::new();
        for row in rows {
            let sched = row_to_schedule(row)?;
            let Some(stored_next) = sched.next_run_at else {
                continue;
            };
            let Some((scheduled_for, next_after)) =
                latest_due_occurrence(&sched.timing, stored_next, now)?
            else {
                continue;
            };

            let exec_id = Uuid::new_v4().to_string();
            let deadline_at = scheduled_for + Duration::minutes(sched.run_window_minutes as i64);
            let now_str = now.to_rfc3339();
            let payload_json = serde_json::to_string(&sched.payload)?;

            let inserted = sqlx::query(
                "INSERT OR IGNORE INTO executions
                 (id, schedule_id, device_udid, plugin_id, task_type, task_version, payload_json, scheduled_for, deadline_at, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'queued', ?10, ?11)",
            )
            .bind(&exec_id)
            .bind(&sched.id)
            .bind(&sched.device_udid)
            .bind(&sched.plugin_id)
            .bind(&sched.task_type)
            .bind(sched.task_version)
            .bind(&payload_json)
            .bind(scheduled_for.to_rfc3339())
            .bind(deadline_at.to_rfc3339())
            .bind(&now_str)
            .bind(&now_str)
            .execute(&self.pool)
            .await?;

            if inserted.rows_affected() > 0 {
                sqlx::query("UPDATE assets SET execution_id = ?1 WHERE schedule_id = ?2")
                    .bind(&exec_id)
                    .bind(&sched.id)
                    .execute(&self.pool)
                    .await?;
                if let Some(exec) = self.execution_row(&exec_id).await? {
                    created.push(exec);
                }
            }

            let next_status = if next_after.is_some() {
                "active"
            } else {
                "completed"
            };
            sqlx::query(
                "UPDATE schedules SET status = ?1, next_run_at = ?2, updated_at = ?3 WHERE id = ?4",
            )
            .bind(next_status)
            .bind(next_after.map(|d| d.to_rfc3339()))
            .bind(&now_str)
            .bind(&sched.id)
            .execute(&self.pool)
            .await?;
        }

        Ok(created)
    }

    pub async fn list_executions(
        &self,
        limit: i64,
        device_udid: Option<&str>,
    ) -> Result<Vec<ExecutionRow>> {
        let rows = if let Some(udid) = device_udid {
            sqlx::query(
                "SELECT * FROM executions WHERE device_udid = ?1 ORDER BY created_at DESC LIMIT ?2",
            )
            .bind(udid)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query("SELECT * FROM executions ORDER BY created_at DESC LIMIT ?1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
        };
        rows.into_iter().map(row_to_execution).collect()
    }

    pub async fn execution_row(&self, id: &str) -> Result<Option<ExecutionRow>> {
        let row = sqlx::query("SELECT * FROM executions WHERE id = ?1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(row_to_execution).transpose()
    }

    pub async fn execution_detail(&self, id: &str) -> Result<Option<ExecutionDetail>> {
        let Some(execution) = self.execution_row(id).await? else {
            return Ok(None);
        };
        let log_rows = sqlx::query(
            "SELECT line FROM execution_logs WHERE execution_id = ?1 ORDER BY id ASC LIMIT 500",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let logs = log_rows
            .into_iter()
            .map(|r| r.get::<String, _>("line"))
            .collect();

        let attempt_rows = sqlx::query(
            "SELECT * FROM execution_attempts WHERE execution_id = ?1 ORDER BY attempt ASC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let attempts = attempt_rows
            .into_iter()
            .map(|r| ExecutionAttemptRow {
                execution_id: r.get("execution_id"),
                attempt: r.get("attempt"),
                started_at: parse_dt(r.get("started_at")),
                finished_at: r.get::<Option<String>, _>("finished_at").map(parse_dt),
                exit_code: r.get("exit_code"),
                error: r.get("error"),
            })
            .collect();

        Ok(Some(ExecutionDetail {
            execution,
            logs,
            attempts,
        }))
    }

    pub async fn active_execution(&self, device_udid: &str) -> Result<Option<ExecutionRow>> {
        let row = sqlx::query(
            "SELECT * FROM executions WHERE device_udid = ?1 AND status = 'running' LIMIT 1",
        )
        .bind(device_udid)
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_execution).transpose()
    }

    pub async fn next_queued_for_device(&self, device_udid: &str) -> Result<Option<ExecutionRow>> {
        let row = sqlx::query(
            "SELECT * FROM executions WHERE device_udid = ?1 AND status = 'queued' ORDER BY scheduled_for ASC LIMIT 1",
        )
        .bind(device_udid)
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_execution).transpose()
    }

    pub async fn mark_execution_running(&self, id: &str, attempt: i32) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE executions SET status = 'running', started_at = COALESCE(started_at, ?1), updated_at = ?1 WHERE id = ?2",
        )
        .bind(&now)
        .bind(id)
        .execute(&self.pool)
        .await?;

        sqlx::query(
            "INSERT OR REPLACE INTO execution_attempts (execution_id, attempt, started_at) VALUES (?1, ?2, ?3)",
        )
        .bind(id)
        .bind(attempt)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn finish_execution(
        &self,
        id: &str,
        attempt: i32,
        status: &str,
        exit_code: Option<i32>,
        error: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE executions SET status = ?1, finished_at = ?2, exit_code = ?3, error = ?4, updated_at = ?2 WHERE id = ?5",
        )
        .bind(status)
        .bind(&now)
        .bind(exit_code)
        .bind(error)
        .bind(id)
        .execute(&self.pool)
        .await?;

        if attempt > 0 {
            sqlx::query(
                "UPDATE execution_attempts SET finished_at = ?1, exit_code = ?2, error = ?3 WHERE execution_id = ?4 AND attempt = ?5",
            )
            .bind(&now)
            .bind(exit_code)
            .bind(error)
            .bind(id)
            .bind(attempt)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    pub async fn append_log(&self, execution_id: &str, attempt: i32, line: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO execution_logs (execution_id, attempt, line, created_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(execution_id)
        .bind(attempt)
        .bind(line)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn request_stop(&self, id: &str) -> Result<&'static str> {
        let Some(exec) = self.execution_row(id).await? else {
            return Ok("not-found");
        };
        let now = Utc::now().to_rfc3339();
        match exec.status.as_str() {
            "queued" => {
                sqlx::query(
                    "UPDATE executions SET status = 'cancelled', stop_requested_at = ?1, finished_at = ?1, updated_at = ?1 WHERE id = ?2",
                )
                .bind(&now)
                .bind(id)
                .execute(&self.pool)
                .await?;
                Ok("cancelled")
            }
            "running" => {
                sqlx::query(
                    "UPDATE executions SET stop_requested_at = ?1, updated_at = ?1 WHERE id = ?2",
                )
                .bind(&now)
                .bind(id)
                .execute(&self.pool)
                .await?;
                Ok("stop-requested")
            }
            _ => Ok("already-finished"),
        }
    }

    pub async fn retry_execution(&self, id: &str) -> Result<Option<ExecutionRow>> {
        let Some(exec) = self.execution_row(id).await? else {
            return Ok(None);
        };
        if !matches!(exec.status.as_str(), "failed" | "stopped" | "skipped") {
            return Ok(None);
        }
        let now = Utc::now();
        let new_id = Uuid::new_v4().to_string();
        let deadline = now + Duration::minutes(30);
        let now_str = now.to_rfc3339();
        let payload_json = serde_json::to_string(&exec.payload)?;

        sqlx::query(
            "INSERT INTO executions
             (id, schedule_id, device_udid, plugin_id, task_type, task_version, payload_json, scheduled_for, deadline_at, status, created_at, updated_at)
             VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'queued', ?9, ?9)",
        )
        .bind(&new_id)
        .bind(&exec.device_udid)
        .bind(&exec.plugin_id)
        .bind(&exec.task_type)
        .bind(exec.task_version)
        .bind(&payload_json)
        .bind(&now_str)
        .bind(deadline.to_rfc3339())
        .bind(&now_str)
        .execute(&self.pool)
        .await?;

        self.execution_row(&new_id).await
    }

    pub async fn register_assets(&self, items: Vec<NewAssetInput>) -> Result<Vec<StoredAsset>> {
        let now = Utc::now().to_rfc3339();
        let mut stored = Vec::with_capacity(items.len());
        for item in items {
            let id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO assets (id, relative_path, original_name, mime_type, size, sha256, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .bind(&id)
            .bind(&item.relative_path)
            .bind(&item.original_name)
            .bind(&item.mime_type)
            .bind(item.size)
            .bind(&item.sha256)
            .bind(&now)
            .execute(&self.pool)
            .await?;

            stored.push(StoredAsset {
                id,
                path: self.data_dir.join(&item.relative_path).to_string_lossy().to_string(),
                name: item.original_name,
                mime_type: item.mime_type,
                size: item.size,
                sha256: item.sha256,
            });
        }
        Ok(stored)
    }

    pub async fn assets_for_ids(&self, ids: &[String]) -> Result<Vec<StoredAsset>> {
        let mut out = Vec::new();
        for id in ids {
            if let Some(row) = sqlx::query("SELECT * FROM assets WHERE id = ?1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
            {
                let rel: String = row.get("relative_path");
                out.push(StoredAsset {
                    id: row.get("id"),
                    path: self.data_dir.join(rel).to_string_lossy().to_string(),
                    name: row.get("original_name"),
                    mime_type: row.get("mime_type"),
                    size: row.get("size"),
                    sha256: row.get("sha256"),
                });
            }
        }
        Ok(out)
    }

    pub async fn delete_assets(&self, ids: &[String]) -> Result<()> {
        for id in ids {
            if let Some(row) = sqlx::query("SELECT relative_path FROM assets WHERE id = ?1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
            {
                let rel: String = row.get("relative_path");
                let _ = tokio::fs::remove_file(self.data_dir.join(rel)).await;
            }
            sqlx::query("DELETE FROM assets WHERE id = ?1")
                .bind(id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }
}

fn parse_dt(s: String) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(&s)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn row_to_schedule(r: sqlx::sqlite::SqliteRow) -> Result<ScheduleRow> {
    let payload_str: String = r.get("payload_json");
    let timing_str: String = r.get("timing_json");
    Ok(ScheduleRow {
        id: r.get("id"),
        device_udid: r.get("device_udid"),
        plugin_id: r.get("plugin_id"),
        task_type: r.get("task_type"),
        task_version: r.get("task_version"),
        payload: serde_json::from_str(&payload_str).unwrap_or(Value::Null),
        timing: serde_json::from_str(&timing_str)?,
        status: r.get("status"),
        run_window_minutes: r.get("run_window_minutes"),
        next_run_at: r.get::<Option<String>, _>("next_run_at").map(parse_dt),
        created_at: parse_dt(r.get("created_at")),
        updated_at: parse_dt(r.get("updated_at")),
    })
}

fn row_to_execution(r: sqlx::sqlite::SqliteRow) -> Result<ExecutionRow> {
    let payload_str: String = r.get("payload_json");
    Ok(ExecutionRow {
        id: r.get("id"),
        schedule_id: r.get("schedule_id"),
        device_udid: r.get("device_udid"),
        plugin_id: r.get("plugin_id"),
        task_type: r.get("task_type"),
        task_version: r.get("task_version"),
        payload: serde_json::from_str(&payload_str).unwrap_or(Value::Null),
        scheduled_for: parse_dt(r.get("scheduled_for")),
        deadline_at: parse_dt(r.get("deadline_at")),
        status: r.get("status"),
        started_at: r.get::<Option<String>, _>("started_at").map(parse_dt),
        finished_at: r.get::<Option<String>, _>("finished_at").map(parse_dt),
        exit_code: r.get("exit_code"),
        error: r.get("error"),
        stop_requested_at: r.get::<Option<String>, _>("stop_requested_at").map(parse_dt),
        created_at: parse_dt(r.get("created_at")),
        updated_at: parse_dt(r.get("updated_at")),
    })
}
