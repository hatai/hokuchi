use std::{error::Error, fmt, time::SystemTime};

/// The first second of the year 0 and the last one of the year 9999.
const FIRST: i64 = -62_167_219_200;
const LAST: i64 = 253_402_300_799;

const SECONDS_PER_DAY: i64 = 86_400;

/// 1970-01-01 was a Thursday.
const WEEKDAYS: [&[u8]; 7] = [
    b"Thursday",
    b"Friday",
    b"Saturday",
    b"Sunday",
    b"Monday",
    b"Tuesday",
    b"Wednesday",
];
const MONTHS: [&[u8]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];

/// A time in whole seconds, as headers such as `Last-Modified` have it.
///
/// ```
/// use hokuchi::HttpDate;
///
/// let date = HttpDate::parse("Sun, 06 Nov 1994 08:49:37 GMT")?;
/// assert_eq!(date.unix_seconds(), 784_111_777);
/// assert_eq!(date.to_string(), "Sun, 06 Nov 1994 08:49:37 GMT");
/// # Ok::<(), hokuchi::InvalidDate>(())
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct HttpDate {
    seconds: i64,
}

impl HttpDate {
    /// Creates a date from the seconds since 1970-01-01, which are negative before it.
    ///
    /// The year must be from 0 to 9999, because the format has four digits for it.
    pub const fn from_unix_seconds(seconds: i64) -> Result<Self, InvalidDate> {
        match seconds {
            FIRST..=LAST => Ok(Self { seconds }),
            _ => Err(InvalidDate),
        }
    }

    /// Returns the seconds since 1970-01-01, which are negative before it.
    pub const fn unix_seconds(self) -> i64 {
        self.seconds
    }

    /// Parses a date in one of the three formats of RFC 9110, section 5.6.7.
    ///
    /// They are `Sun, 06 Nov 1994 08:49:37 GMT`, and the old formats
    /// `Sunday, 06-Nov-94 08:49:37 GMT` and `Sun Nov  6 08:49:37 1994`.
    ///
    /// A year of two digits is from 1970 to 2069. RFC 9110 moves this range with the current year, but
    /// parsing does not read the clock.
    ///
    /// A wrong day of the week is an error, and so is a leap second.
    pub fn parse(text: impl AsRef<[u8]>) -> Result<Self, InvalidDate> {
        let text = text.as_ref();
        // `read` does not check the text. A mistake there gives a date with another text, so the
        // comparison at the end finds it.
        let (date, expected) = match text.len() {
            29 => {
                let date = read(text, 5, 8, number(&text[12..16]), 17)?;
                (date, date.to_bytes().to_vec())
            }
            24 => {
                let date = read(text, 8, 4, number(&text[20..]), 11)?;
                (date, date.to_asctime(text[8]))
            }
            len => {
                let comma = text.iter().position(|byte| *byte == b',');
                let day = comma.ok_or(InvalidDate)? + 2;
                if len != day + 22 {
                    return Err(InvalidDate);
                }
                let year = number(&text[day + 7..day + 9]);
                let year = if year < 70 { year + 2000 } else { year + 1900 };
                let date = read(text, day, day + 3, year, day + 10)?;
                (date, date.to_rfc850())
            }
        };
        if expected == text {
            Ok(date)
        } else {
            Err(InvalidDate)
        }
    }

    /// Returns the format that RFC 9110 asks every sender to use.
    pub(crate) fn to_bytes(self) -> [u8; 29] {
        let (year, month, day) = self.civil();
        let time = self.seconds.rem_euclid(SECONDS_PER_DAY);
        let mut text = *b"___, __ ___ ____ __:__:__ GMT";
        text[..3].copy_from_slice(&self.weekday()[..3]);
        text[8..11].copy_from_slice(MONTHS[month]);
        for (at, number) in [
            (5, day),
            (12, year / 100),
            (14, year % 100),
            (17, time / 3600),
            (20, time / 60 % 60),
            (23, time % 60),
        ] {
            text[at] = b'0' + (number / 10) as u8;
            text[at + 1] = b'0' + (number % 10) as u8;
        }
        text
    }

    fn to_rfc850(self) -> Vec<u8> {
        let text = self.to_bytes();
        let (day, month, year, time) = (&text[5..7], &text[8..11], &text[14..16], &text[16..]);
        [self.weekday(), b", ", day, b"-", month, b"-", year, time].concat()
    }

    /// A day before the 10th can have a zero or a space in front.
    fn to_asctime(self, padding: u8) -> Vec<u8> {
        let mut text = self.to_bytes();
        if padding == b' ' {
            text[5] = b' ';
        }
        let (weekday, month, day) = (&text[..3], &text[7..11], &text[4..7]);
        let (time, year) = (&text[16..25], &text[11..16]);
        [weekday, month, day, time, year].concat()
    }

    fn weekday(self) -> &'static [u8] {
        let days = self.seconds.div_euclid(SECONDS_PER_DAY);
        WEEKDAYS[days.rem_euclid(7) as usize]
    }

    /// Returns the year, the month from 0, and the day.
    ///
    /// Until the last lines, a year starts in March, so that a leap day is its last day. The
    /// algorithm is `civil_from_days` of <https://howardhinnant.github.io/date_algorithms.html>.
    fn civil(self) -> (i64, usize, i64) {
        let days = self.seconds.div_euclid(SECONDS_PER_DAY) + 719_468;
        let era = days.div_euclid(146_097);
        let day_of_era = days.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month + 2) / 5 + 1;
        let year = era * 400 + year_of_era + i64::from(month >= 10);
        (year, (month as usize + 2) % 12, day)
    }
}

/// Writes the format that RFC 9110 asks every sender to use.
impl fmt::Display for HttpDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(str::from_utf8(&self.to_bytes()).expect("the text is ASCII"))
    }
}

/// Writes a time as in RFC 3339, with milliseconds and in UTC, such as `1994-11-06T08:49:37.000Z`. A time
/// before 1970 becomes the first one of that year, and a time after the year 9999 the last second.
pub(crate) fn push_rfc3339(line: &mut String, time: SystemTime) {
    let time = time.duration_since(SystemTime::UNIX_EPOCH);
    let time = time.unwrap_or_default();
    let seconds = i64::try_from(time.as_secs()).map_or(LAST, |seconds| seconds.min(LAST));
    let (year, month, day) = HttpDate { seconds }.civil();
    let millis = i64::from(time.subsec_millis());
    for (number, end) in [
        (year / 100, ""),
        (year % 100, "-"),
        (month as i64 + 1, "-"),
        (day, "T"),
        (seconds / 3600 % 24, ":"),
        (seconds / 60 % 60, ":"),
        (seconds % 60, "."),
        (millis / 10, ""),
    ] {
        line.push(char::from(b'0' + (number / 10) as u8));
        line.push(char::from(b'0' + (number % 10) as u8));
        line.push_str(end);
    }
    line.push(char::from(b'0' + (millis % 10) as u8));
    line.push('Z');
}

/// Reads the parts at these positions as if each one were valid.
fn read(
    text: &[u8],
    day: usize,
    month: usize,
    year: i64,
    time: usize,
) -> Result<HttpDate, InvalidDate> {
    let name = &text[month..month + 3];
    let month = MONTHS.iter().position(|month| *month == name);
    let month = month.ok_or(InvalidDate)? as i64;
    let two_digits = |at| number(&text[at..at + 2]);
    let days = days_from_civil(year, month, two_digits(day));
    let seconds = two_digits(time) * 3600 + two_digits(time + 3) * 60 + two_digits(time + 6);
    HttpDate::from_unix_seconds(days * SECONDS_PER_DAY + seconds)
}

/// The low four bits of a digit are its value. Those of a space are 0.
fn number(digits: &[u8]) -> i64 {
    digits
        .iter()
        .fold(0, |number, digit| number * 10 + i64::from(digit & 15))
}

/// Returns the days since 1970-01-01. The month starts at 0. This is the reverse of
/// [`HttpDate::civil`].
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month < 2);
    let day_of_year = (153 * ((month + 10) % 12) + 2) / 5 + day - 1;
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    365 * year + leap_days + day_of_year - 719_468
}

/// The error for a text that is not an HTTP date, and for a year of more than four digits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidDate;

impl fmt::Display for InvalidDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid HTTP date")
    }
}

impl Error for InvalidDate {}
