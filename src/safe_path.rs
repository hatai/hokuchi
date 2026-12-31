use crate::percent::decode_bytes;

/// The names of devices in every folder on Windows, also with an ending such as `.txt`. `COM` and `LPT` also
/// need a digit.
const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

/// Turns the path of a URL into the path of a file below a folder, such as `/a%20b.txt` into `a b.txt`.
///
/// It returns `None` for each path that could leave the folder, or that has a second meaning on some system:
///
/// - a part that is empty, or that starts with a dot, such as `..` or `.env`. Only `.well-known` is allowed.
/// - an encoded `/`, a `\`, a `:`, a control character, or text that is not UTF-8.
/// - on Windows, a name of a device such as `NUL.txt`, a short name such as `ENV~1`, or a dot or a space at the end of
///   a name. These rules apply on every system, so that an app behaves the same everywhere.
///
/// The path is split at `/` before it is decoded, like in the router. So `/admin%2Fx` never becomes a file in `admin`,
/// for which the middleware of `/admin/*` has not run.
///
/// The result ends with `/` if the path does, and it is empty for `/`. It does not say whether the file
/// exists, or whether a symbolic link on the way leaves the folder.
///
/// ```
/// use hokuchi::safe_path;
///
/// assert_eq!(safe_path("/css/a%20b.css").as_deref(), Some("css/a b.css"));
/// assert_eq!(safe_path("/../secret"), None);
/// assert_eq!(safe_path("/%2e%2e/secret"), None);
/// ```
pub fn safe_path(path: &str) -> Option<String> {
    let path = path.strip_prefix('/')?;
    let (folders, name) = path
        .rsplit_once('/')
        .map_or(("", path), |(folders, _)| path.split_at(folders.len() + 1));
    let mut safe = String::with_capacity(path.len());
    for folder in folders.split_terminator('/') {
        safe += &safe_name(folder)?;
        safe.push('/');
    }
    // Without a name, the path is the one of a folder.
    if !name.is_empty() {
        safe += &safe_name(name)?;
    }
    Some(safe)
}

fn safe_name(text: &str) -> Option<String> {
    let name = String::from_utf8(decode_bytes(text.as_bytes(), false).into_owned()).ok()?;
    let has_separator = name.contains(|c: char| matches!(c, '/' | '\\' | ':') || c.is_control());
    let is_hidden = name.starts_with('.') && name != ".well-known";
    let is_changed_by_windows = name.is_empty() || name.ends_with(['.', ' ']);
    let is_refused = has_separator
        || is_hidden
        || is_changed_by_windows
        || is_short_name(&name)
        || is_device(&name);
    (!is_refused).then_some(name)
}

/// Windows can give a file a second name, such as `ENV~1` for `.env`.
fn is_short_name(name: &str) -> bool {
    let mut parts = name.split('~').skip(1);
    parts.any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

fn is_device(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let stem = stem.trim_end_matches(' ');
    let is_port = |port: &str| {
        // Windows also takes the superscript digits.
        let digits = |c: char| matches!(c, '0'..='9' | '¹' | '²' | '³');
        let (start, end) = stem.split_at_checked(3).unwrap_or_default();
        start.eq_ignore_ascii_case(port) && end.chars().count() == 1 && end.contains(digits)
    };
    let is_named = |device: &&str| device.eq_ignore_ascii_case(stem);
    DEVICES.iter().any(is_named) || is_port("COM") || is_port("LPT")
}
