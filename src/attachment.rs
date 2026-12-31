use std::fmt::Write as _;

/// Returns the header `Content-Disposition` that makes a browser save the response as a file with this name.
///
/// It is safe for any name, also for one that a user has chosen:
///
/// - A `/`, a `\`, a control character and a character that changes the direction of the text become `_`. The last ones
///   could make `gpj.exe` look like `exe.jpg`.
/// - A name with other characters than plain ASCII is also there in the form `filename*`, which all browsers know. Old
///   programs get `_` instead of these characters.
/// - For an empty name, `.` and `..`, the browser chooses the name.
///
/// ```
/// use hokuchi::{Response, attachment};
///
/// let mut response = Response::text("date,sum\n");
/// response.headers.set("content-disposition", &attachment("report 2026.csv"))?;
/// assert_eq!(
///     response.headers.get("content-disposition"),
///     Some(&b"attachment; filename=\"report 2026.csv\""[..]),
/// );
/// assert_eq!(attachment("表.csv"), "attachment; filename=\"_.csv\"; filename*=UTF-8''%E8%A1%A8.csv");
/// # Ok::<(), hokuchi::InvalidHeader>(())
/// ```
pub fn attachment(name: &str) -> String {
    let name = name.replace(is_unsafe, "_");
    if matches!(&*name, "" | "." | "..") {
        return "attachment".into();
    }
    // Some browsers decode a `%` in the plain form.
    let is_special = |c: char| !c.is_ascii() || matches!(c, '"' | '%');
    let mut header = format!("attachment; filename=\"{}\"", name.replace(is_special, "_"));
    if name.contains(is_special) {
        header += "; filename*=UTF-8''";
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
                header.push(char::from(byte));
            } else {
                let _ = write!(header, "%{byte:02X}");
            }
        }
    }
    header
}

fn is_unsafe(c: char) -> bool {
    let changes_direction = matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    c.is_control() || matches!(c, '/' | '\\') || changes_direction
}
