-- Khởi tạo cơ sở dữ liệu lịch trình & tác vụ cho Farm iOS Rust (SQLite)

CREATE TABLE IF NOT EXISTS schedules (
    id TEXT PRIMARY KEY NOT NULL,
    device_udid TEXT NOT NULL,
    plugin_id TEXT NOT NULL,
    task_type TEXT NOT NULL,
    task_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    timing_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused', 'completed', 'cancelled')),
    run_window_minutes INTEGER NOT NULL DEFAULT 30,
    next_run_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS schedules_due_idx ON schedules(status, next_run_at);
CREATE INDEX IF NOT EXISTS schedules_device_idx ON schedules(device_udid, created_at);
CREATE INDEX IF NOT EXISTS schedules_plugin_idx ON schedules(plugin_id, task_type, task_version);

CREATE TABLE IF NOT EXISTS executions (
    id TEXT PRIMARY KEY NOT NULL,
    schedule_id TEXT REFERENCES schedules(id) ON DELETE SET NULL,
    device_udid TEXT NOT NULL,
    plugin_id TEXT NOT NULL,
    task_type TEXT NOT NULL,
    task_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    scheduled_for TEXT NOT NULL,
    deadline_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled', 'skipped', 'stopped')),
    started_at TEXT,
    finished_at TEXT,
    exit_code INTEGER,
    error TEXT,
    stop_requested_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS executions_schedule_occurrence_idx
    ON executions(schedule_id, scheduled_for) WHERE schedule_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS executions_device_status_idx ON executions(device_udid, status);
CREATE INDEX IF NOT EXISTS executions_plugin_idx ON executions(plugin_id, task_type, task_version);

CREATE TABLE IF NOT EXISTS execution_attempts (
    execution_id TEXT NOT NULL REFERENCES executions(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    exit_code INTEGER,
    error TEXT,
    PRIMARY KEY (execution_id, attempt)
);

CREATE TABLE IF NOT EXISTS execution_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    execution_id TEXT NOT NULL REFERENCES executions(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    line TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS execution_logs_execution_idx ON execution_logs(execution_id, id);

CREATE TABLE IF NOT EXISTS assets (
    id TEXT PRIMARY KEY NOT NULL,
    schedule_id TEXT REFERENCES schedules(id) ON DELETE CASCADE,
    execution_id TEXT REFERENCES executions(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL UNIQUE,
    original_name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS assets_schedule_idx ON assets(schedule_id);
CREATE INDEX IF NOT EXISTS assets_execution_idx ON assets(execution_id);
