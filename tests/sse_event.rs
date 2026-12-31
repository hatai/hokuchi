//! Runs `cases/sse_events.tsv`, which the Blood tests also run.

mod common;

use common::{
    RANDOM_CASES, Random, block_on, columns, escape, show_on_panic, unescape, write_lines,
};
use hokuchi::{App, InvalidSseEvent, Method, Request, SseEvent};

/// Each line has fields with a `|` between them, and the text or the error. `-` means no fields.
#[test]
fn shared_sse_event_cases() {
    for line in include_str!("../cases/sse_events.tsv").lines() {
        let [fields, expected] = columns(line);
        assert_eq!(describe(&read_event(fields)), expected, "{line}");
    }
}

fn read_event(fields: &str) -> SseEvent {
    let mut event = SseEvent::default();
    for field in fields.split('|').filter(|field| *field != "-") {
        let (name, value) = field.split_once(':').expect("a name and a value");
        let value = String::from_utf8(unescape(value)).expect("UTF-8");
        match name {
            "data" => event.data = value,
            "event" => event.event = Some(value),
            "id" => event.id = Some(value),
            "retry" => event.retry = Some(value.parse().expect("a number")),
            _ => panic!("unknown field {name:?}"),
        }
    }
    event
}

/// Returns the text or the error, after it has checked what a browser reads from the text.
fn describe(event: &SseEvent) -> String {
    let text = match event.to_text() {
        Ok(text) => text,
        Err(error) => return format!("Invalid{error:?}"),
    };
    let expected = SseEvent {
        data: event.data.replace("\r\n", "\n").replace('\r', "\n"),
        ..event.clone()
    };
    assert_eq!(parse(&text), [expected]);
    escape(text.as_bytes())
}

/// Reads events as the HTML standard says, in the section "Interpreting an event stream".
fn parse(text: &str) -> Vec<SseEvent> {
    let mut events = Vec::new();
    let mut event = SseEvent::default();
    for line in text.replace("\r\n", "\n").split_terminator(['\r', '\n']) {
        if line.is_empty() {
            assert_eq!(event.data.pop(), Some('\n'), "an event without data");
            events.push(std::mem::take(&mut event));
            continue;
        }
        let (name, value) = line.split_once(':').expect("a field with a value");
        let value = value.strip_prefix(' ').unwrap_or(value).to_owned();
        match name {
            "data" => event.data += &(value + "\n"),
            "event" => event.event = Some(value),
            "id" if !value.contains('\0') => event.id = Some(value),
            "retry" => event.retry = Some(value.parse().expect("a number")),
            _ => panic!("a browser ignores the line {line:?}"),
        }
    }
    assert_eq!(event, SseEvent::default(), "an event without an end");
    events
}

#[test]
fn a_producer_writes_events() {
    let mut app = App::new();
    app.get("/", async |c| {
        c.stream(async |mut out| {
            out.write_event(&SseEvent::new("one")).await?;
            let invalid = SseEvent {
                event: Some("a\nb".into()),
                ..SseEvent::new("two")
            };
            let error = out.write_event(&invalid).await.expect_err("a line break");
            out.write_event(&SseEvent::new(error.to_string())).await
        })
    });
    let request = Request::new(Method::Get, "/").expect("a valid target");
    let body = block_on(async { app.request(request).await.collect(100).await });
    assert_eq!(
        body.expect("no error"),
        b"data: one\n\ndata: invalid event name\n\n"
    );
}

#[test]
fn errors_name_the_invalid_part() {
    assert_eq!(InvalidSseEvent::Event.to_string(), "invalid event name");
    assert_eq!(InvalidSseEvent::Id.to_string(), "invalid event ID");
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_sse_event_cases() {
    const PARTS: [&[u8]; 12] = [
        b"\r",
        b"\n",
        b"\r\n",
        b"\n\n",
        b":",
        b" ",
        b"data: ",
        b"id:",
        b"\0",
        b"a",
        b"\xc3\xa9",
        b"\xe2\x80\xa8",
    ];
    let inputs = ["", "a", "one\ntwo", "a\r\nb\rc"].map(|text| text.as_bytes().to_vec());
    let mut random = Random::from_env();
    let mut line = || {
        let mut fields = Vec::new();
        for name in ["event", "id", "data"] {
            // Most changes make a name or an ID invalid, so many events have neither.
            if name != "data" && random.below(3) != 0 {
                continue;
            }
            let value = loop {
                let value = random.change(&inputs, &PARTS);
                if str::from_utf8(&value).is_ok() {
                    break value;
                }
            };
            fields.push(format!("{name}:{}", escape(&value)));
        }
        if random.below(3) == 0 {
            fields.push(format!("retry:{}", random.bits() >> random.below(64)));
        }
        fields.join("|")
    };
    let cases = show_on_panic((0..RANDOM_CASES).map(|_| line()))
        .map(|line| format!("{line}\t{}\n", describe(&read_event(&line))));
    write_lines("sse_events.tsv", &cases.collect::<String>());
}
