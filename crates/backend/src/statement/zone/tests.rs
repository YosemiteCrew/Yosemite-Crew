use super::{Zone, us_hours};
use jiff::{Timestamp, tz::offset};

#[test]
fn historical_transitions_change_the_offset_at_the_first_included_millisecond() {
    for (name, west) in [
        ("EST5EDT", 5),
        ("CST6CDT", 6),
        ("MST7MDT", 7),
        ("PST8PDT", 8),
    ] {
        let rule = Zone::get(name).unwrap();
        for (i, &hour) in us_hours::CHANGES.iter().enumerate() {
            let at = (hour + i64::from(west)) * 3_600_000;
            let summer = i % 2 == 0;
            for delta in [-1, 0, 1] {
                let utc = Timestamp::from_millisecond(at + delta).unwrap();
                let daylight = summer == (delta >= 0);
                let expected = offset(i8::from(daylight) - west).to_datetime(utc);
                assert_eq!(rule.wall_time(utc), expected, "{name} {utc}");
            }
        }
    }
}

#[test]
fn historical_balances_keep_the_original_local_day() {
    for (name, before, day) in [
        ("EST5EDT", "1966-05-01T04:30:00Z", "1966-04-30"),
        ("CST6CDT", "1966-05-01T05:30:00Z", "1966-04-30"),
        ("MST7MDT", "1966-05-01T06:30:00Z", "1966-04-30"),
        ("PST8PDT", "1966-05-01T07:30:00Z", "1966-04-30"),
        ("PST8PDT", "1943-01-01T07:30:00Z", "1943-01-01"),
        ("EST5EDT", "2024-07-01T04:30:00Z", "2024-07-01"),
        ("EST5EDT", "2501-07-01T04:30:00Z", "2501-06-30"),
    ] {
        let zone = Zone::get(name).unwrap();
        let start = zone.start(before.parse().unwrap()).unwrap();
        assert_eq!(start.date().to_string(), day, "{name} {before}");
        assert_eq!(start.time(), jiff::civil::Time::MIN);
    }
}
