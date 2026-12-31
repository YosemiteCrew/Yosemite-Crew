use yc_shared::companion::Date;

#[test]
fn signed_milliseconds_round_trip_at_calendar_boundaries() {
    for (ms, iso) in [
        (-8_640_000_000_000_000, "-271821-04-20T00:00:00.000Z"),
        (-62_198_755_200_000, "-000001-01-01T00:00:00.000Z"),
        (-62_167_219_200_000, "0000-01-01T00:00:00.000Z"),
        (-1, "1969-12-31T23:59:59.999Z"),
        (0, "1970-01-01T00:00:00.000Z"),
        (951_782_400_000, "2000-02-29T00:00:00.000Z"),
        (253_402_300_800_000, "+010000-01-01T00:00:00.000Z"),
        (8_640_000_000_000_000, "+275760-09-13T00:00:00.000Z"),
    ] {
        let date = Date::from_unix_ms(ms).unwrap();
        assert_eq!(date.as_iso(), iso);
        assert_eq!(iso.parse::<Date>().unwrap().unix_ms(), ms);
        assert_eq!(serde_json::to_value(date).unwrap(), iso);
    }
    for ms in [
        i64::MIN,
        -8_640_000_000_000_001,
        8_640_000_000_000_001,
        i64::MAX,
    ] {
        assert!(Date::from_unix_ms(ms).is_none());
    }
}

#[test]
fn offsets_and_fractions_are_applied_before_clipping() {
    for (input, ms) in [
        ("1970-01-01T05:44:59.99999+05:45", -1),
        ("1969-12-31T20:30:00.001-0330", 1),
        ("-271821-04-19T23:00-01:00", -8_640_000_000_000_000),
        ("+275760-09-13T00:30+00:30", 8_640_000_000_000_000),
    ] {
        assert_eq!(input.parse::<Date>().unwrap().unix_ms(), ms);
    }
    assert!("+275760-09-13T00:00:00.001Z".parse::<Date>().is_err());
    assert!("-271821-04-20T00:00+00:01".parse::<Date>().is_err());
}
