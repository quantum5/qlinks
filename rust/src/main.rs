use std::{fs, net::SocketAddr, num::NonZeroU32, path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Context, Result};
use axum::http::HeaderValue;
use clap::Parser;
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode};
use tokio::{
    net::{TcpListener, UnixListener},
    signal::unix::{SignalKind, signal},
};

mod email;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(
        short,
        long,
        env = "QLINKS_BIND_ADDR",
        conflicts_with = "socket",
        value_name = "IP:PORT"
    )]
    bind: Option<SocketAddr>,

    #[arg(
        short,
        long,
        env = "QLINKS_SOCKET",
        default_value = "/run/qlinks-edge/http.sock"
    )]
    socket: PathBuf,

    #[arg(
        long,
        env = "QLINKS_DB_SOCKET",
        default_value = "/run/mysqld/mysqld.sock"
    )]
    db_socket: PathBuf,

    #[arg(long, env = "QLINKS_DB_NAME", default_value = "qlinks")]
    db_name: String,

    #[arg(long, env = "QLINKS_DB_USER", default_value = "qlinks-edge")]
    db_user: String,

    #[arg(long, env = "QLINKS_DB_PASSWORD_FILE")]
    db_password_file: Option<PathBuf>,

    #[arg(long, env = "QLINKS_DB_POOL_SIZE", default_value = "16")]
    db_pool_size: NonZeroU32,

    #[arg(long, env = "QLINKS_POWERED_BY", default_value = qlinks_edge::POWERED_BY)]
    powered_by: HeaderValue,

    #[command(flatten)]
    email: email::EmailArgs,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Cli::parse();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();

    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Cli) -> Result<()> {
    let mut options = MySqlConnectOptions::new()
        .socket(args.db_socket)
        .ssl_mode(MySqlSslMode::Disabled)
        .database(&args.db_name)
        .username(&args.db_user);

    if let Some(path) = args.db_password_file {
        let password = fs::read_to_string(&path)
            .with_context(|| format!("cannot read QLINKS_DB_PASSWORD_FILE '{}'", path.display()))?;
        options = options.password(password.trim_end_matches(['\r', '\n']));
    }

    let pool = MySqlPoolOptions::new()
        .max_connections(args.db_pool_size.get())
        .acquire_timeout(Duration::from_secs(1))
        .connect_lazy_with(options);
    let app = qlinks_edge::router(pool.clone(), args.powered_by, args.email.start()?);

    let mut terminate =
        signal(SignalKind::terminate()).context("cannot register SIGTERM handler")?;
    let mut interrupt =
        signal(SignalKind::interrupt()).context("cannot register SIGINT handler")?;
    let shutdown = async move {
        tokio::select! {
            _ = terminate.recv() => (),
            _ = interrupt.recv() => (),
        }
    };

    let result = if let Some(addr) = args.bind {
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("cannot bind HTTP listener at {addr} (QLINKS_BIND_ADDR)"))?;
        let addr = listener
            .local_addr()
            .context("cannot determine HTTP listener address")?;
        tracing::info!(%addr, max_connections = %args.db_pool_size, "serving QLinks");
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown)
            .await
    } else {
        let listener = UnixListener::bind(&args.socket).with_context(|| {
            format!(
                "cannot bind HTTP Unix socket '{}' (QLINKS_SOCKET)",
                args.socket.display()
            )
        })?;
        tracing::info!(socket = %args.socket.display(), max_connections = %args.db_pool_size, "serving QLinks");
        let result = axum::serve(listener, app)
            .with_graceful_shutdown(shutdown)
            .await;
        fs::remove_file(&args.socket).with_context(|| {
            format!("cannot remove HTTP Unix socket '{}'", args.socket.display())
        })?;
        result
    };

    pool.close().await;
    result.context("HTTP server failed")
}
