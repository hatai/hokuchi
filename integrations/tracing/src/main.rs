//! One log for hokuchi, the handlers and sqlx, with [tracing](https://docs.rs/tracing). Each record names the
//! request that it belongs to.
//!
//! Run it with `cargo run` in this folder, and open `http://localhost:3000/books/1`.

use hokuchi::{
    App, AppOptions, Context, LogBridge, LogLevel, LogRecord, Next, logger, request_id, serve,
};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use std::error::Error;
use tracing::Instrument;
use tracing_subscriber::EnvFilter;

struct State {
    tokio: tokio::runtime::Handle,
    pool: SqlitePool,
}

/// `tracing` needs the target and the names of the fields when the program is compiled. The crate `log` does
/// not, and `tracing-subscriber` also gets the records of `log`.
struct Tracing;

impl LogBridge for Tracing {
    fn allows(&self, level: LogLevel, target: &str) -> bool {
        log::log_enabled!(target: target, level_of(level))
    }

    fn write(&self, record: &LogRecord) {
        log::log!(target: record.target, level_of(record.level), "{record}");
    }
}

fn level_of(level: LogLevel) -> log::Level {
    match level {
        LogLevel::Trace => log::Level::Trace,
        LogLevel::Debug => log::Level::Debug,
        LogLevel::Info => log::Level::Info,
        LogLevel::Warn => log::Level::Warn,
        LogLevel::Error => log::Level::Error,
    }
}

/// Opens a span around the handler. It needs the middleware `request_id` before it.
async fn request_span(c: Context<State>, next: Next<State>) -> hokuchi::Result {
    let id = c.request().headers.get("x-request-id").unwrap_or_default();
    let span = tracing::info_span!("request", id = %String::from_utf8_lossy(id));
    Ok(next.run(c).instrument(span).await)
}

fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("info,sqlx=debug"))
        .with_writer(std::io::stderr)
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let pool = runtime.block_on(SqlitePoolOptions::new().connect("sqlite::memory:"))?;
    let state = State {
        tokio: runtime.handle().clone(),
        pool,
    };

    let mut app: App<State> = App::with_state(state, AppOptions::default());
    app.log_with(Tracing);
    app.middleware("*", request_id);
    app.middleware("*", request_span);
    app.middleware("*", logger);
    app.get("/books/:id", async |c| {
        c.log(LogLevel::Info, "books", "from hokuchi", &[]);
        tracing::info!(shelf = 3, "from the handler");
        let pool = c.state().pool.clone();
        let query = async move {
            sqlx::query_scalar::<_, String>("SELECT 'Kokoro'")
                .fetch_one(&pool)
                .await
        };
        // The thread of Tokio does not know the span, so the query takes it along.
        let title = c.state().tokio.spawn(query.in_current_span()).await??;
        c.text(title)
    });
    serve(app, "127.0.0.1:3000")?;
    Ok(())
}
