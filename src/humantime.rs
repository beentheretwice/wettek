//! Human-friendly relative dates and durations for list surfaces.
//! Pure date math (days-from-civil); `now` is injected for testability.
//! The live recording timer keeps fmt_duration (a ticking clock, not a label).

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
];
const WEEKDAYS_FR: [&str; 7] = [
    "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
];
const MONTHS_FR: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc.",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m as i64) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn human_duration(secs: f64) -> String {
    let s = secs.round().max(0.0) as u64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else {
        let (h, m) = (s / 3600, (s % 3600) / 60);
        if m == 0 { format!("{h} h") } else { format!("{h} h {m} min") }
    }
}

fn parse_datetime_prefix(s: &str) -> Option<(i32, u32, u32, String)> {
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let year: i32 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let rest = s.get(10..).unwrap_or("").trim_start_matches([' ', 'T']);
    let time: String = rest.chars().take(5).collect();
    let time = if time.len() == 5 && time.as_bytes()[2] == b':' { time } else { String::new() };
    Some((year, month, day, time))
}

pub fn relative_title(lang: crate::i18n::Lang, title: &str, now: Now) -> String {
    use crate::i18n::Lang;
    let Some((y, m, d, time)) = parse_datetime_prefix(title) else {
        return title.to_string();
    };
    let diff = days_from_civil(now.year, now.month, now.day) - days_from_civil(y, m, d);
    let suffix = if time.is_empty() { String::new() } else { format!(" {time}") };
    let (today, yesterday, weekdays, months): (&str, &str, &[&str; 7], &[&str; 12]) = match lang {
        Lang::En => ("Today", "Yesterday", &WEEKDAYS, &MONTHS),
        Lang::Fr => ("Aujourd'hui", "Hier", &WEEKDAYS_FR, &MONTHS_FR),
    };
    match diff {
        0 => format!("{today}{suffix}"),
        1 => format!("{yesterday}{suffix}"),
        2..=6 => {
            let wd = ((days_from_civil(y, m, d) + 4).rem_euclid(7)) as usize;
            format!("{}{}", weekdays[wd], suffix)
        }
        _ if y == now.year => format!("{} {}{}", d, months[(m - 1) as usize], suffix),
        _ => format!("{} {} {}", d, months[(m - 1) as usize], y),
    }
}

#[cfg(windows)]
pub fn now_local() -> Now {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st = unsafe { std::mem::zeroed::<SYSTEMTIME>() };
    unsafe { GetLocalTime(&mut st) };
    Now { year: st.wYear as i32, month: st.wMonth as u32, day: st.wDay as u32 }
}

#[cfg(not(windows))]
pub fn now_local() -> Now {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    civil_from_days(days)
}

#[cfg(not(windows))]
fn civil_from_days(z: i64) -> Now {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    Now { year: (if m <= 2 { y + 1 } else { y }) as i32, month: m, day: d }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::i18n::Lang;
    const NOW: Now = Now { year: 2026, month: 12, day: 8 };

    #[test]
    fn durations() {
        assert_eq!(human_duration(0.0), "0 s");
        assert_eq!(human_duration(4.2), "4 s");
        assert_eq!(human_duration(59.4), "59 s");
        assert_eq!(human_duration(60.0), "1 min");
        assert_eq!(human_duration(32.0 * 60.0), "32 min");
        assert_eq!(human_duration(3599.0), "59 min");
        assert_eq!(human_duration(3600.0), "1 h");
        assert_eq!(human_duration(3720.0), "1 h 2 min");
        assert_eq!(human_duration(54.0 * 60.0 + 22.0), "54 min");
    }

    #[test]
    fn relative_today_yesterday() {
        assert_eq!(relative_title(Lang::En, "2026-12-08 15:03:08", NOW), "Today 15:03");
        assert_eq!(relative_title(Lang::En, "2026-12-07 15:31:44", NOW), "Yesterday 15:31");
    }

    #[test]
    fn relative_weekday_within_week() {
        assert_eq!(relative_title(Lang::En, "2026-12-04 15:31:44", NOW), "Friday 15:31");
        assert_eq!(relative_title(Lang::En, "2026-12-02 14:47:49", NOW), "Wednesday 14:47");
    }

    #[test]
    fn relative_older_same_year_and_other_year() {
        assert_eq!(relative_title(Lang::En, "2026-11-19 17:25:05", NOW), "19 Nov 17:25");
        assert_eq!(relative_title(Lang::En, "2025-12-07 10:00:00", NOW), "7 Dec 2025");
    }

    #[test]
    fn custom_titles_pass_through() {
        assert_eq!(relative_title(Lang::En, "Onboarding training v1", NOW), "Onboarding training v1");
        assert_eq!(relative_title(Lang::En, "Record-2026-12-02 14-47-49", NOW), "Record-2026-12-02 14-47-49");
        assert_eq!(relative_title(Lang::En, "2026-13-99", NOW), "2026-13-99");
    }

    #[test]
    fn date_only_prefix() {
        assert_eq!(relative_title(Lang::En, "2026-12-08", NOW), "Today");
    }

    #[test]
    fn french_labels() {
        assert_eq!(relative_title(Lang::Fr, "2026-12-08 15:03:08", NOW), "Aujourd'hui 15:03");
        assert_eq!(relative_title(Lang::Fr, "2026-12-07 15:31:44", NOW), "Hier 15:31");
        assert_eq!(relative_title(Lang::Fr, "2026-12-04 15:31:44", NOW), "vendredi 15:31");
        assert_eq!(relative_title(Lang::Fr, "2026-11-19 17:25:05", NOW), "19 nov. 17:25");
    }

    #[test]
    fn epoch_math_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 8) - days_from_civil(2026, 12, 4), 4);
        assert_eq!((days_from_civil(2026, 12, 4) + 4).rem_euclid(7), 5);
    }
}
