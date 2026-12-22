//! Local wall-clock time for display (std only gives UTC).
//!
//! The interface shows commit times as "今天 18:10": which day a timestamp
//! falls on depends on the machine's time zone, so the conversion happens
//! here, once. Unix uses `localtime_r`; platforms without a time zone API
//! fall back to UTC.

/// Local (year, month, day, hour, minute) of a Unix timestamp.
pub fn local_date_time(unix_secs: i64) -> (i32, u8, u8, u8, u8) {
    #[cfg(unix)]
    {
        // SAFETY: `tm` is all integers, so zero is valid; `localtime_r` only
        // writes it and is thread-safe.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let time = unix_secs as libc::time_t;
        // SAFETY: both pointers are live locals.
        let done = unsafe { libc::localtime_r(&time, &mut tm) };
        if done.is_null() {
            return utc_date_time(unix_secs);
        }
        (
            tm.tm_year + 1900,
            tm.tm_mon as u8 + 1,
            tm.tm_mday as u8,
            tm.tm_hour as u8,
            tm.tm_min as u8,
        )
    }
    #[cfg(not(unix))]
    {
        utc_date_time(unix_secs)
    }
}

/// UTC (year, month, day, hour, minute) of a Unix timestamp, by civil-from-days.
fn utc_date_time(unix_secs: i64) -> (i32, u8, u8, u8, u8) {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days, valid for the whole Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (
        year as i32,
        month as u8,
        day as u8,
        (secs / 3600) as u8,
        ((secs / 60) % 60) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_fallback_matches_known_timestamps() {
        assert_eq!(utc_date_time(0), (1970, 1, 1, 0, 0));
        assert_eq!(utc_date_time(1_766_224_800), (2025, 12, 20, 10, 0));
        // Leap day.
        assert_eq!(utc_date_time(1_709_164_800), (2024, 2, 29, 0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn local_time_agrees_with_the_system_clock() {
        // The system `date` and localtime_r share one time zone database.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let (y, mo, d, h, mi) = local_date_time(now);
        let out = std::process::Command::new("date")
            .args(["+%Y %m %d %H %M"])
            .output()
            .unwrap();
        let system = String::from_utf8_lossy(&out.stdout);
        let mut parts = system.split_whitespace();
        let expect = (
            parts.next().unwrap().parse::<i32>().unwrap(),
            parts.next().unwrap().parse::<u8>().unwrap(),
            parts.next().unwrap().parse::<u8>().unwrap(),
            parts.next().unwrap().parse::<u8>().unwrap(),
            parts.next().unwrap().parse::<u8>().unwrap(),
        );
        // The two reads straddle at most a minute boundary.
        let near = |a: (i32, u8, u8, u8, u8), b: (i32, u8, u8, u8, u8)| {
            a == b || (a.0, a.1, a.2) == (b.0, b.1, b.2) && a.3 * 60 + a.4 + 1 == b.3 * 60 + b.4
        };
        assert!(near((y, mo, d, h, mi), expect) || near(expect, (y, mo, d, h, mi)));
    }
}
