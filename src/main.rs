use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use sqlx::sqlite::SqlitePoolOptions;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::info;
use tracing_subscriber::EnvFilter;

use farm_ios_rust::api::server::{build_router, AppState};
use farm_ios_rust::config::AppConfig;
use farm_ios_rust::devices::registration::DeviceRegistrationManager;
use farm_ios_rust::devices::registry::DeviceRegistry;
use farm_ios_rust::devices::wda_remote::WdaRemoteClient;
use farm_ios_rust::devices::wda_service::WdaSupervisor;
use farm_ios_rust::plugin::PluginRegistry;
use farm_ios_rust::scheduler::repository::SchedulerRepository;
use farm_ios_rust::scheduler::worker::SchedulerWorker;

#[derive(Parser)]
#[command(
    name = "farm-ios",
    version,
    about = "Hệ thống quản lý iPhone Farm & Tự động hóa TikTok bằng Rust (giao diện Tiếng Việt)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Chạy toàn bộ hệ thống (Giao diện Web + Worker lập lịch + Giám sát WDA) — Mặc định
    All,
    /// Chỉ chạy máy chủ Giao diện Web & REST API
    Web,
    /// Chỉ chạy Worker thực thi lịch trình nền
    Worker,
    /// Chỉ chạy trình giám sát WebDriverAgent (WDA)
    WdaService,
    /// Chỉ khởi tạo / nâng cấp cơ sở dữ liệu SQLite
    Migrate,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let config = Arc::new(AppConfig::from_env());

    tokio::fs::create_dir_all(&config.scheduler_data_dir).await?;
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect(&config.database_url)
        .await?;

    let plugins = PluginRegistry::new();
    let scheduler = SchedulerRepository::new(
        pool,
        plugins.clone(),
        config.scheduler_data_dir.clone(),
    );
    scheduler.migrate().await?;

    let registry = DeviceRegistry::new(&config.devices_file);
    let remote = WdaRemoteClient::new(registry.clone());
    let appium_url = format!("http://{}:{}", config.appium_host, config.appium_port);
    let supervisor = WdaSupervisor::new(registry.clone(), remote.clone(), appium_url);
    let registrations = DeviceRegistrationManager::new(registry.clone(), remote.clone());
    let worker = SchedulerWorker::new(
        scheduler.clone(),
        registry.clone(),
        remote.clone(),
        plugins.clone(),
        config.tiktok_bundle_id.clone(),
    );

    let shutdown = CancellationToken::new();
    let shutdown_sig = shutdown.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        info!("Nhận tín hiệu Ctrl+C — đang dừng hệ thống an toàn...");
        shutdown_sig.cancel();
    });

    match cli.command.unwrap_or(Commands::All) {
        Commands::Migrate => {
            info!("Đã khởi tạo cơ sở dữ liệu thành công tại {}", config.database_url);
        }
        Commands::Worker => {
            worker.run_loop(shutdown).await;
        }
        Commands::WdaService => {
            supervisor.run_loop(shutdown).await;
        }
        Commands::Web => {
            config.assert_safe_bind()?;
            serve_web(
                AppState {
                    config: config.clone(),
                    registry,
                    remote,
                    supervisor,
                    registrations,
                    scheduler,
                    worker,
                    plugins,
                },
                shutdown,
            )
            .await?;
        }
        Commands::All => {
            config.assert_safe_bind()?;
            let sup = supervisor.clone();
            let sup_cancel = shutdown.clone();
            tokio::spawn(async move { sup.run_loop(sup_cancel).await });

            let wk = worker.clone();
            let wk_cancel = shutdown.clone();
            tokio::spawn(async move { wk.run_loop(wk_cancel).await });

            serve_web(
                AppState {
                    config: config.clone(),
                    registry,
                    remote,
                    supervisor,
                    registrations,
                    scheduler,
                    worker,
                    plugins,
                },
                shutdown,
            )
            .await?;
        }
    }

    Ok(())
}

async fn serve_web(state: AppState, shutdown: CancellationToken) -> Result<()> {
    let addr = format!("{}:{}", state.config.web_host, state.config.web_port);
    let listener = TcpListener::bind(&addr).await?;
    info!(
        "🚀 Farm iOS Rust đã sẵn sàng tại http://{} (Hướng dẫn sử dụng: http://{}/guide)",
        addr, addr
    );
    let router = build_router(state);
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
        })
        .await?;
    Ok(())
}
