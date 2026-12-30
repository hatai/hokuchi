use std::{fmt::Write as _, io::Write as _, time::Duration};

/// Writes one line to stderr.
pub(crate) fn log(text: &str) {
    // The program goes on when nobody reads its output.
    let _ = std::io::stderr().write_all(line_of(text).as_bytes());
}

/// A client can choose a part of the text, and must not write a second line with it.
fn line_of(text: &str) -> String {
    let mut line = "hokuchi: ".to_owned();
    for character in text.chars() {
        if character.is_control() {
            write!(line, "\\x{:02x}", u32::from(character)).expect("a string takes every text");
        } else {
            line.push(character);
        }
    }
    line.push('\n');
    line
}

/// Shows a time in milliseconds, with three digits after the point.
pub(crate) fn milliseconds(time: Duration) -> String {
    format!("{}.{:03}", time.as_millis(), time.subsec_micros() % 1000)
}
