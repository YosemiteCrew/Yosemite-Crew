use super::Date;
use serde::de::value::{Error, StrDeserializer};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::fmt;

fn parsed(input: &str) -> Date {
    input
        .parse()
        .unwrap_or_else(|_| panic!("rejected {input:?}"))
}

fn reject(input: &str) {
    assert_eq!(
        input.parse::<Date>().unwrap_err(),
        "Invalid time value",
        "{input:?}"
    );
}

#[test]
fn booking_fraction_at_nine_and_ten_digits() {
    for (fraction, millis) in [
        ("0012345678", "012"),
        ("0123456789", "123"),
        ("001234567", "001"),
        ("012345678", "012"),
        ("1234567890", "123"),
        ("0001234567", "001"),
    ] {
        let date = parsed(&format!("2024-06-01T10:00:00.{fraction}Z"));
        assert_eq!(date.as_iso(), format!("2024-06-01T10:00:00.{millis}Z"));
    }
}

#[test]
fn leading_zeros_and_precision_through_three_hundred_digits() {
    for n in 1..=300 {
        let nines = "9".repeat(n);
        let date = parsed(&format!("1970-01-01T00:00:00.{nines}Z"));
        assert_eq!(
            date.unix_ms(),
            match n {
                1 => 900,
                2 => 990,
                _ => 999,
            }
        );
        if n >= 9 {
            for (tail, ms) in [
                ("001234567", 1),
                ("000123456", 0),
                ("012345678", 12),
                ("123456789", 123),
            ] {
                let fraction = format!("{}{tail}", "0".repeat(n - 9));
                assert_eq!(
                    parsed(&format!("1970-01-01T00:00:00.{fraction}Z")).unix_ms(),
                    ms,
                    "{fraction}"
                );
            }
        }
        if n >= 10 {
            let digits = format!("123{}", "0".repeat(n - 3));
            assert_eq!(
                parsed(&format!("1970-01-01T00:00:00.{digits}Z")).unix_ms(),
                123
            );
        }
    }
}

#[test]
fn iso_midnight_requires_zero_before_truncation() {
    for separator in ['T', 't'] {
        for zone in ["Z", "z", "", "-03:00", "+0100"] {
            for fraction in ["1", "0001", "0000000001", &format!("{}1", "0".repeat(299))] {
                reject(&format!("2024-02-29{separator}24:00:00.{fraction}{zone}"));
            }
        }
    }
    let midnight = parsed(&format!("2024-02-29T24:00:00.{}Z", "0".repeat(300)));
    assert_eq!(midnight.as_iso(), "2024-03-01T00:00:00.000Z");
    assert_eq!(parsed("2024-02-29T24:00Z"), midnight);
    reject("2024-02-29T24:01Z");
    reject("2024-02-29T24:00:01.0Z");
}

#[test]
fn space_separated_midnight_checks_converted_milliseconds() {
    for fraction in ["0001", "0000000001", "000123456"] {
        let date = parsed(&format!("1969-12-31 24:00:00.{fraction}Z"));
        assert_eq!(date.unix_ms(), 0);
    }
    reject("1969-12-31 24:00:00.0001234567Z");
    reject("1969-12-31 24:00:00.001Z");
}

#[test]
fn zones_shift_the_calendar_without_changing_the_fraction() {
    for (value, iso) in [
        (
            "2024-02-29T00:00:00.0012345678+05:30",
            "2024-02-28T18:30:00.012Z",
        ),
        (
            "2024-12-31t23:59:59.0123456789-0545",
            "2025-01-01T05:44:59.123Z",
        ),
        ("1970-01-01T00:00:00.01+2359", "1969-12-31T00:01:00.010Z"),
        ("1970-01-01T00:00:00.0012345678", "1970-01-01T00:00:00.012Z"),
        (
            "2000-02-29 12:00:00.0012345678z",
            "2000-02-29T12:00:00.012Z",
        ),
    ] {
        assert_eq!(parsed(value).as_iso(), iso);
    }
}

#[test]
fn negative_epoch_and_fraction_round_trip() {
    for (value, ms) in [
        ("1969-12-31T23:59:59.999999Z", -1),
        ("1969-12-31T23:59:59.0012345678Z", -988),
        ("1969-12-31T23:59:59.0123456789Z", -877),
        ("1969-12-31T23:59:59.0001Z", -1000),
    ] {
        let d = parsed(value);
        assert_eq!(d.unix_ms(), ms);
        assert_eq!(Date::from_unix_ms(ms).unwrap(), d);
        assert_eq!(d.day(), "1969-12-31");
        assert_eq!(parsed(d.as_iso()), d);
    }
}

#[test]
fn partial_dates_and_gregorian_rollover() {
    for (value, day) in [
        ("2024", "2024-01-01"),
        ("2024-02", "2024-02-01"),
        ("0000-02-29", "0000-02-29"),
        ("1900-02-29", "1900-03-01"),
        ("2000-02-29", "2000-02-29"),
        ("2024-04-31", "2024-05-01"),
        ("2024-12-31Z", "2024-12-31"),
        ("-000001-01-01", "-000001-01-01"),
        ("+010000", "+010000-01-01"),
    ] {
        let d = parsed(value);
        assert_eq!(d.day(), day);
        assert_eq!(d.as_iso(), format!("{day}T00:00:00.000Z"));
    }
}

#[test]
fn time_clip_at_both_inclusive_endpoints() {
    let limit = 8_640_000_000_000_000;
    for (ms, iso) in [
        (-limit, "-271821-04-20T00:00:00.000Z"),
        (limit, "+275760-09-13T00:00:00.000Z"),
    ] {
        let d = Date::from_unix_ms(ms).unwrap();
        assert_eq!(d.as_iso(), iso);
        assert_eq!(parsed(iso), d);
        assert!(Date::from_unix_ms(ms + ms.signum()).is_none());
    }
    reject("-271821-04-19T23:59:59.999Z");
    reject("+275760-09-13T00:00:00.000123456789Z");
    assert_eq!(parsed("+275760-09-13T00:00:00.000123456Z").unix_ms(), limit);
}

#[test]
fn local_resolver_receives_original_offset_free_input() {
    let calls = Cell::new(0);
    for input in [
        "2024-01-01T12:34:56.0012345678",
        "2024-01-01t12:34",
        "2024-01-01 12:34:56",
    ] {
        let resolved = Date::parse_with_local(input, &|raw| {
            assert_eq!(raw, input);
            calls.set(calls.get() + 1);
            Date::from_unix_ms(42)
        });
        assert_eq!(resolved.unwrap().unix_ms(), 42);
    }
    assert_eq!(calls.get(), 3);
    assert!(Date::parse_with_local("2024-01-01T12:34", &|_| None).is_none());
    for input in [
        "2024",
        "2024-01",
        "2024-01-01T12:34Z",
        "2024-01-01T12:34z",
        "2024-01-01T12:34:56.0012345678+00:00",
        "2024-01-01T12:34-0330",
        "2024-01-01T24:00:00.0001Z",
    ] {
        assert_eq!(
            Date::parse_with_local(input, &|_| panic!("unexpected local conversion")),
            input.parse().ok()
        );
    }
}

#[test]
fn strict_syntax_including_the_entire_fraction() {
    for input in [
        "",
        "-000000-01-01",
        "-000000",
        "+01000",
        "2023-1-2",
        "2023-01-1",
        "2024-13",
        "2024-00",
        "2024-01-00",
        "2024-01-32",
        "2024-01-01-01",
        "2024/01/01",
        " 2024-01-01",
        "2024-01-01 ",
    ] {
        reject(input);
    }
    for time in [
        "",
        "1:00",
        "01",
        "01:1",
        "01:01:1",
        "01:01:x.1",
        "01:01:01:01",
        "25:00",
        "12:60",
        "00:00:60",
        "00:00.1",
        "00:00:00.",
        "00:00:00.١",
        "00:00:00.123.4",
        "00:00:00.0123456789x",
        "00:00:00.000000000001a",
        "00:00:00.123456789０",
        "00:00:00.0012345678Z\n",
        "00:00+",
        "00:00+1",
        "00:00+ab:00",
        "00:00+01:0",
        "00:00+24:00",
        "00:00+0060",
        "00:00-03:60",
        "00:00-01:02Z",
        "00:00+01:01:01",
        "00:00+あ",
    ] {
        reject(&format!("2024-01-01T{time}"));
    }
    reject(&format!("2024-01-01T00:00:00.{}xZ", "0".repeat(300)));
}

#[test]
fn serde_uses_the_canonical_utc_string() {
    struct Wire<'a>(&'a Date);
    impl fmt::Display for Wire<'_> {
        fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0.serialize(out)
        }
    }
    let value = "1970-01-01T10:00:00.0012345678Z";
    let date = Date::deserialize(StrDeserializer::<Error>::new(value)).unwrap();
    assert_eq!(Wire(&date).to_string(), "1970-01-01T10:00:00.012Z");
    assert_eq!(Date::try_from(value.to_owned()).unwrap(), date);
    assert!(Date::deserialize(StrDeserializer::<Error>::new("not a date")).is_err());
}
