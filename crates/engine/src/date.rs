//! Calendar arithmetic on spreadsheet serial dates (days since 1899-12-30).

#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;

/// Days between 1899-12-30 and 1970-01-01.
const UNIX_OFFSET: i64 = 25569;

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];
const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Serial for a calendar date, or None when it does not exist (like 31 June).
pub fn serial(y: i64, m: i64, d: i64) -> Option<f64> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some(from_civil(y, m, d) as f64)
}

// Howard Hinnant's civil calendar algorithms.
fn from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468 + UNIX_OFFSET
}

pub fn civil(serial: f64) -> (i64, i64, i64) {
    let z = serial.floor() as i64 - UNIX_OFFSET + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Adds calendar months, clamping to the end of a shorter month.
pub fn add_months(s: f64, months: i64) -> Option<f64> {
    let (y, m, d) = civil(s);
    let total = y.checked_mul(12)?.checked_add(m - 1)?.checked_add(months)?;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    Some(serial(y, m, d.min(days_in_month(y, m)))? + s.fract())
}

/// 0 is Sunday.
pub fn weekday(s: f64) -> i64 {
    (s.floor() as i64 + 6).rem_euclid(7)
}

pub fn month_number(name: &str) -> Option<i64> {
    let n = name.trim_end_matches('.').to_lowercase();
    if n.len() < 3 {
        return None;
    }
    MONTHS
        .iter()
        .position(|m| {
            let m = m.to_lowercase();
            m == n || m[..3] == n || (n == "sept" && m == "september")
        })
        .map(|i| i as i64 + 1)
}

fn hms(s: f64) -> (i64, i64, i64) {
    let secs = ((s - s.floor()) * 86400.0).round() as i64;
    (secs / 3600, secs / 60 % 60, secs % 60)
}

/// Rounds to the second, so that a time just short of midnight does not show as 24:00.
fn to_second(s: f64) -> f64 {
    (s * 86400.0).round() / 86400.0
}

/// Formats with a Windows short-date pattern such as `d/MM/yyyy`.
pub fn format(s: f64, pattern: &str) -> String {
    if !(1.0..2958466.0).contains(&s) {
        return "#NUM!".into();
    }
    let s = to_second(s);
    let (y, m, d) = civil(s);
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let n = chars[i..].iter().take_while(|x| **x == c).count();
        match (c, n) {
            ('d', 1) => out += &d.to_string(),
            ('d', 2) => out += &format!("{d:02}"),
            ('d', 3) => out += &DAYS[weekday(s) as usize][..3],
            ('d', _) => out += DAYS[weekday(s) as usize],
            ('M', 1) => out += &m.to_string(),
            ('M', 2) => out += &format!("{m:02}"),
            ('M', 3) => out += &MONTHS[m as usize - 1][..3],
            ('M', _) => out += MONTHS[m as usize - 1],
            ('y', 1 | 2) => out += &format!("{:02}", y % 100),
            ('y', _) => out += &format!("{y:04}"),
            _ => out.extend(std::iter::repeat_n(c, n)),
        }
        i += n;
    }
    if s.fract() != 0.0 {
        let (h, mi, sec) = hms(s);
        out += &format!(" {h:02}:{mi:02}");
        if sec != 0 {
            out += &format!(":{sec:02}");
        }
    }
    out
}

pub fn to_iso(s: f64) -> String {
    let s = to_second(s);
    let (y, m, d) = civil(s);
    let mut out = format!("{y:04}-{m:02}-{d:02}");
    if s.fract() != 0.0 {
        let (h, mi, sec) = hms(s);
        out += &format!("T{h:02}:{mi:02}:{sec:02}");
    }
    out
}

#[cfg(target_arch = "wasm32")]
pub fn now() -> f64 {
    crate::host::now() + UNIX_OFFSET as f64
}
#[cfg(not(target_arch = "wasm32"))]
pub fn now() -> f64 {
    use chrono::{Datelike, Timelike};
    let n = chrono::Local::now();
    from_civil(n.year() as i64, n.month() as i64, n.day() as i64) as f64
        + n.num_seconds_from_midnight() as f64 / 86400.0
}

pub fn today() -> f64 {
    now().floor()
}

#[cfg(not(target_arch = "wasm32"))]
/// The short date pattern from the Windows region settings.
pub fn system_pattern() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        if let Ok(p) = std::env::var("QCALC_DATE_FORMAT") {
            return p;
        }
        #[cfg(windows)]
        {
            let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
            if let Ok(p) = hkcu
                .open_subkey("Control Panel\\International")
                .and_then(|k| k.get_value::<String, _>("sShortDate"))
            {
                return p;
            }
        }
        "yyyy-MM-dd".into()
    })
}

/// Reads a/b/year in the order the pattern uses; year-first patterns mean month before day.
pub fn from_slashes(a: i64, b: i64, y: i64, pattern: &str) -> Option<f64> {
    let day_first = pattern.find('d') < pattern.find('M');
    let (d, m) = if day_first { (a, b) } else { (b, a) };
    serial(y, m, d)
}
