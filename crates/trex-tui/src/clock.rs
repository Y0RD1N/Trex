//! La hora: cuándo pasó algo, cuánto hace y cuánto queda. Todo en milisegundos desde epoch.
use std::time::{SystemTime, UNIX_EPOCH};

const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64) }

/// Lo que dura algo, con la precisión que importa: `45 s`, `12 min`, `3 h`, `2 días`.
pub fn lasting(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => format!("{} s", ms / 1000),
        1..60 => format!("{minutes} min"),
        60..1440 => format!("{} h", minutes / 60),
        _ => super::text::count((minutes / 1440) as usize, "día", "días"),
    }
}

/// `ahora`, `hace 12 min`, `hace 2 días`.
pub fn ago(at: u64, now: u64) -> String {
    match now.saturating_sub(at) {
        _ if at == 0 => "nunca".into(),
        0..45_000 => "ahora".into(),
        past => format!("hace {}", lasting(past.max(60_000))),
    }
}

/// Lo que queda, como en un reloj de cocina: `4:32`.
pub fn countdown(until: u64, now: u64) -> String {
    let seconds = until.saturating_sub(now).div_ceil(1000);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// La hora local de un momento. `offset` son los segundos de diferencia con UTC.
pub fn time(at: u64, offset: i64) -> String {
    let seconds = local(at, offset).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

/// El día local: `28 dic`.
pub fn day(at: u64, offset: i64) -> String {
    // Días desde el 1 de marzo del año 0: así el día bisiesto cae al final (Howard Hinnant, «days_from_civil»).
    let days = local(at, offset).div_euclid(86_400) + 719_468;
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    format!("{} {}", of_year - (153 * month + 2) / 5 + 1, MONTHS[((month + 2) % 12) as usize])
}

fn local(at: u64, offset: i64) -> i64 { (at / 1000) as i64 + offset }

/// La diferencia de este equipo con UTC, ahora mismo.
#[cfg(unix)]
pub fn offset() -> i64 {
    let time = (now() / 1000) as libc::time_t;
    // SAFETY: `localtime_r` solo escribe en `parts`, que es nuestra.
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut parts).is_null() { 0 } else { parts.tm_gmtoff as i64 }
    }
}

#[cfg(windows)]
pub fn offset() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    const DAYLIGHT: u32 = 2;
    // SAFETY: Windows solo rellena la estructura, que es nuestra.
    let (zone, info) = unsafe {
        let mut info: TIME_ZONE_INFORMATION = std::mem::zeroed();
        (GetTimeZoneInformation(&mut info), info)
    };
    -60 * i64::from(info.Bias + if zone == DAYLIGHT { info.DaylightBias } else { info.StandardBias })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400_000;

    #[test]
    fn past_times_use_the_unit_that_matters() {
        let now = 1_798_600_000_000;
        assert_eq!(ago(0, now), "nunca");
        assert_eq!((ago(now + 5, now), ago(now - 30_000, now)), ("ahora".into(), "ahora".into()));
        assert_eq!((ago(now - 50_000, now), ago(now - 59 * 60_000, now)), ("hace 1 min".into(), "hace 59 min".into()));
        assert_eq!((ago(now - 3 * 3_600_000, now), ago(now - DAY, now), ago(now - 9 * DAY, now)), ("hace 3 h".into(), "hace 1 día".into(), "hace 9 días".into()));
    }

    #[test]
    fn the_countdown_reaches_zero_only_at_the_end() {
        assert_eq!((countdown(300_000, 0), countdown(272_000, 0), countdown(1, 0), countdown(5, 5)), ("5:00".into(), "4:32".into(), "0:01".into(), "0:00".into()));
        assert_eq!(countdown(0, 9_000), "0:00");
    }

    #[test]
    fn days_and_hours_follow_the_local_clock() {
        // 30 de diciembre de 2026, 23:30:05 UTC.
        let at = 1_798_673_405_000;
        assert_eq!((day(at, 0), time(at, 0)), ("30 dic".into(), "23:30:05".into()));
        assert_eq!((day(at, 3600), time(at, 3600)), ("31 dic".into(), "00:30:05".into()));
        assert_eq!((day(at, -5 * 3600), time(at, -5 * 3600)), ("30 dic".into(), "18:30:05".into()));
        // 29 de febrero de 2028 y 1 de marzo de 2027.
        assert_eq!((day(1_835_395_200_000, 0), day(1_803_859_200_000, 0)), ("29 feb".into(), "1 mar".into()));
        assert_eq!(day(0, 0), "1 ene");
    }

    #[test]
    fn this_computer_has_a_sensible_offset() {
        assert!(offset().abs() <= 14 * 3600 && offset() % 900 == 0);
    }
}
