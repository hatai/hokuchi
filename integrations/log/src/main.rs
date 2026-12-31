//! One log for hokuchi, the handlers and other libraries, with [log](https://docs.rs/log) and
//! [env_logger](https://docs.rs/env_logger).
//!
//! Run it with `cargo run` in this folder, and open `http://localhost:3000/orders/7`.

use hokuchi::{App, LogBridge, LogLevel, LogRecord, logger, request_id, serve};

struct LogCrate;

impl LogBridge for LogCrate {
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

fn main() -> std::io::Result<()> {
    env_logger::Builder::new()
        .parse_filters("info,orders=debug")
        .init();

    let mut app = App::new();
    app.log_with(LogCrate);
    app.middleware("*", logger);
    app.middleware("*", request_id);
    app.get("/orders/:id", async |c| {
        let id = c.param("id").unwrap_or_default();
        c.log(
            LogLevel::Debug,
            "orders",
            "order found",
            &[("id", id.as_ref().into())],
        );
        c.log(LogLevel::Debug, "prices", "not kept", &[]);
        log::info!("a record without hokuchi");
        c.text(format!("order {id}"))
    });
    serve(app, "127.0.0.1:3000")
}
