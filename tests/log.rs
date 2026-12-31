//! Runs `cases/log_lines.tsv` and `cases/log_levels.tsv`, which the Blood tests also run.

mod common;

use common::{KeptLog, block_on, columns, escape, random_inputs, unescape, write_lines};
use hokuchi::{
    App, AppOptions, Error, LogBridge, LogFormat, LogLevel, LogLevels, LogOutput, LogRecord,
    LogValue, Method, Request, StderrLog, logger, request_id,
};
use std::{
    process::Command,
    time::{Duration, SystemTime},
};

const LEVELS: [LogLevel; 5] = [
    LogLevel::Trace,
    LogLevel::Debug,
    LogLevel::Info,
    LogLevel::Warn,
    LogLevel::Error,
];

fn level(name: &str) -> LogLevel {
    let mut levels = LEVELS.into_iter();
    levels.find(|level| level.as_str() == name).expect(name)
}

/// The names in a record live as long as the program.
fn name(text: &str) -> &'static str {
    String::leak(unescaped(text))
}

fn unescaped(text: &str) -> String {
    String::from_utf8(unescape(text)).expect("UTF-8")
}

/// Reads the type, the name and the value of a field, such as `int:count=-3`.
fn field(text: &str) -> (&'static str, LogValue<'static>) {
    let (kind, text) = text.split_once(':').expect(text);
    let (key, value) = text.split_once('=').expect(text);
    let value = match kind {
        "str" => unescaped(value).into(),
        "int" => value.parse::<i64>().expect(value).into(),
        "uint" => value.parse::<u64>().expect(value).into(),
        "float" => value.parse::<f64>().expect(value).into(),
        _ => value.parse::<bool>().expect(value).into(),
    };
    (name(key), value)
}

fn line(format: &str, millis: &str, level_name: &str, texts: [&str; 2], fields: &str) -> String {
    let fields = fields.split('|').filter(|field| *field != "-");
    let time = millis.parse::<i64>().expect(millis);
    let duration = Duration::from_millis(time.unsigned_abs());
    let time = if time < 0 {
        SystemTime::UNIX_EPOCH - duration
    } else {
        SystemTime::UNIX_EPOCH + duration
    };
    let record = LogRecord {
        time,
        level: level(level_name),
        target: name(texts[0]),
        message: unescaped(texts[1]),
        fields: fields.map(field).collect(),
    };
    let format = match format {
        "text" => LogFormat::Text,
        _ => LogFormat::Json,
    };
    let line = format.line(&record);
    line.strip_suffix('\n').expect("a line break").to_owned()
}

/// Each line has the format, the milliseconds since 1970, the level, the target, the message, the fields
/// with `|` between them or `-`, and the line.
const LINES: &str = include_str!("../cases/log_lines.tsv");

#[test]
fn shared_log_line_cases() {
    for case in LINES.lines() {
        let [format, millis, level, target, message, fields, expected] = columns(case);
        let line = line(format, millis, level, [target, message], fields);
        assert_eq!(line, unescaped(expected), "{case}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_log_line_cases() {
    const PARTS: [&[u8]; 12] = [
        b"\n",
        b"\r",
        b"\x1b[",
        b"\x7f",
        b"\"",
        b"\\",
        b"=",
        b" ",
        b"a",
        "\u{85}".as_bytes(),
        "\u{2028}".as_bytes(),
        "é".as_bytes(),
    ];
    let inputs = LINES.lines().map(|line| unescape(columns::<7>(line)[4]));
    let inputs: Vec<_> = inputs.collect();
    let mut text = String::new();
    for value in random_inputs(&inputs, &PARTS) {
        let Ok(value) = String::from_utf8(value) else {
            continue;
        };
        let value = escape(value.as_bytes());
        // `escape` leaves these as they are, but they separate the fields and the columns.
        if value.contains(['|', '\t']) {
            continue;
        }
        for format in ["text", "json"] {
            let fields = format!("str:a={value}");
            let line = line(format, "0", "info", ["app", &value], &fields);
            assert!(!line.contains(|c: char| c.is_control()), "{line}");
            let line = escape(line.as_bytes());
            text += &format!("{format}\t0\tinfo\tapp\t{value}\t{fields}\t{line}\n");
        }
    }
    write_lines("log_lines.tsv", &text);
}

#[test]
fn shared_log_level_cases() {
    let levels = LogLevels::new(LogLevel::Info)
        .part("loud", LogLevel::Debug)
        .part("quiet", LogLevel::Error)
        .part("loud", LogLevel::Trace);
    // Each line has the target, and the levels that the app keeps.
    for line in include_str!("../cases/log_levels.tsv").lines() {
        let [target, expected] = columns(line);
        let kept = LEVELS
            .into_iter()
            .filter(|level| levels.allows(*level, target));
        let kept: Vec<_> = kept.map(LogLevel::as_str).collect();
        assert_eq!(kept.join(" "), expected, "{line}");
    }
}

#[test]
fn a_record_displays_its_message_and_its_fields() {
    let mut record = LogRecord {
        time: SystemTime::UNIX_EPOCH,
        level: LogLevel::Info,
        target: "orders",
        message: "created\na=b".into(),
        fields: vec![("id", 7.into()), ("user", "Mio K".into())],
    };
    assert_eq!(record.to_string(), r#""created\na=b" id=7 user="Mio K""#);
    record.message = "created".into();
    record.fields.clear();
    assert_eq!(record.to_string(), "created");
}

#[test]
fn values_convert_into_fields() {
    let text = String::from("a");
    assert_eq!(LogValue::from(&text), LogValue::from("a"));
    assert_eq!(LogValue::from(7usize), LogValue::Uint(7));
    assert_eq!(LogValue::from(-7i8), LogValue::Int(-7));
    assert_eq!(LogValue::from(0.5f32), LogValue::Float(0.5));
}

fn get(app: &App, path: &str) {
    let mut request = Request::new(Method::Get, path).expect("a valid target");
    request.headers.set("x-request-id", "a-1").expect("valid");
    block_on(app.request(request));
}

#[test]
fn a_handler_logs_with_the_request_id() {
    let log = KeptLog::default();
    let mut app = App::with_options(AppOptions {
        log_levels: LogLevels::new(LogLevel::Warn).part("orders", LogLevel::Debug),
        ..AppOptions::default()
    });
    app.log_to(log.clone());
    app.middleware("/id/*", request_id);
    for path in ["/id/order", "/order"] {
        app.get(path, async |c| {
            let fields = [("id", 7.into()), ("ok", true.into())];
            c.log(LogLevel::Debug, "orders", "order created", &fields);
            c.log(LogLevel::Trace, "orders", "not kept", &[]);
            c.log(LogLevel::Info, "other", "not kept", &[]);
            let log = c.log_handle();
            assert_eq!(format!("{log:?}"), "LogHandle { .. }");
            drop(c);
            log.log(LogLevel::Warn, "other", "still here", &[]);
            Err(Error::new("failed"))
        });
    }
    get(&app, "/id/order");
    let expected = [
        "debug orders order created id=7 ok=true request_id=a-1",
        "warn other still here request_id=a-1",
        "error hokuchi Internal Server Error status=500 cause=failed request_id=a-1",
    ];
    assert_eq!(log.take(), expected);
    // The error handler sees the ID that a later middleware has set.
    app.on_error(async |error, c| {
        c.log(LogLevel::Error, "other", "own handler", &[]);
        Err(error)
    });
    get(&app, "/id/order");
    let lines = log.take();
    assert_eq!(lines[..2], expected[..2]);
    assert_eq!(lines[2], "error other own handler request_id=a-1");
    assert_eq!(lines[3], expected[2]);

    // Without the middleware, nobody has checked the ID.
    get(&app, "/order");
    assert_eq!(log.take()[0], "debug orders order created id=7 ok=true");
}

#[test]
fn all_records_after_the_request_id_have_it() {
    let log = KeptLog::default();
    let mut app = App::new();
    app.log_to(log.clone());
    app.middleware("*", async |c, next| {
        next.run(c).await;
        Err(Error::new("failed"))
    });
    app.middleware("*", request_id);
    app.middleware("*", logger);
    app.get("/order", async |c| {
        let mut response = c.text("")?;
        response.headers.set("x-request-id", "of-another-service")?;
        Ok(response)
    });
    get(&app, "/order");
    let lines = log.take();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("info hokuchi request "), "{lines:?}");
    assert!(lines[0].ends_with(" request_id=a-1"), "{lines:?}");
    let failed = "error hokuchi Internal Server Error status=500 cause=failed request_id=a-1";
    assert_eq!(lines[1], failed);
}

#[test]
fn a_mounted_app_follows_the_log_of_the_outer_one() {
    let options = |log_levels| AppOptions {
        log_levels,
        ..AppOptions::default()
    };
    let (outer_log, inner_log) = (KeptLog::default(), KeptLog::default());
    let mut inner = App::with_options(options(LogLevels::new(LogLevel::Error)));
    inner.log_to(inner_log.clone());
    inner.get("/order", async |c| {
        c.log(LogLevel::Debug, "orders", "order created", &[]);
        c.log(LogLevel::Warn, "other", "not kept", &[]);
        c.text("")
    });
    let levels = LogLevels::new(LogLevel::Error).part("orders", LogLevel::Debug);
    let mut app = App::with_options(options(levels));
    app.log_to(outer_log.clone());
    app.route("/in", inner);
    get(&app, "/in/order");
    assert_eq!(outer_log.take(), ["debug orders order created"]);
    assert!(inner_log.take().is_empty());
}

/// Stands for a logging library that keeps everything from one part of the program.
struct Library(KeptLog);

impl LogBridge for Library {
    fn allows(&self, level: LogLevel, target: &str) -> bool {
        assert_ne!(target, "broken filter", "a panic on purpose");
        target.starts_with("orders") || level == LogLevel::Error
    }

    fn write(&self, record: &LogRecord) {
        assert_ne!(record.message, "broken", "a panic on purpose");
        self.0.write(record);
    }
}

#[test]
fn a_logging_library_decides_about_the_levels() {
    let log = KeptLog::default();
    let mut app = App::with_options(AppOptions {
        log_levels: LogLevels::new(LogLevel::Error).part("other", LogLevel::Trace),
        ..AppOptions::default()
    });
    app.log_with(Library(log.clone()));
    app.get("/order", async |c| {
        c.log(
            LogLevel::Trace,
            "orders",
            "order created",
            &[("id", 7.into())],
        );
        c.log(LogLevel::Warn, "other", "not kept", &[]);
        c.log(LogLevel::Error, "broken filter", "not kept", &[]);
        c.log(LogLevel::Error, "orders", "broken", &[]);
        Err(Error::new("failed"))
    });
    get(&app, "/order");
    let expected = [
        "trace orders order created id=7",
        "error hokuchi Internal Server Error status=500 cause=failed",
    ];
    assert_eq!(log.take(), expected);

    // The levels of the app count again for an output.
    app.log_to(log.clone());
    get(&app, "/order");
    let expected = [
        "warn other not kept",
        "error broken filter not kept",
        "error orders broken",
        "error hokuchi Internal Server Error status=500 cause=failed",
    ];
    assert_eq!(log.take(), expected);
}

#[test]
fn write_to_stderr() {
    let record = LogRecord {
        time: SystemTime::UNIX_EPOCH,
        level: LogLevel::Info,
        target: "app",
        message: "hello".into(),
        fields: Vec::new(),
    };
    StderrLog(LogFormat::Json).write(&record);
    let mut app = App::new();
    app.get("/", async |_| Err(Error::new("a reason")));
    get(&app, "/");
}

/// Runs the test above in a process of its own, to read its stderr.
#[test]
fn stderr_gets_the_lines() {
    let program = std::env::current_exe().expect("the path of this program");
    let output = Command::new(program)
        .args(["--exact", "write_to_stderr", "--nocapture"])
        .output()
        .expect("the tests run");
    let output = String::from_utf8(output.stderr).expect("UTF-8");
    let line = r#"{"time":"1970-01-01T00:00:00.000Z","level":"info","target":"app","message":"hello","fields":{}}"#;
    assert!(output.lines().any(|output| output == line), "{output}");
    // An app without `log_to` writes text.
    let line = "Z error hokuchi Internal Server Error status=500 cause=\"a reason\"";
    assert!(
        output.lines().any(|output| output.ends_with(line)),
        "{output}"
    );
}
