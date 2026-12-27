use yc_database::birth_date::{
    BirthDateError, companion_birth_date, companion_birth_date_with, parent_birth_date,
    parent_birth_date_with,
};
use yc_shared::companion::{Date, Patient};
use yc_shared::parent::RelatedPerson;

fn patient(s: &str) -> Patient {
    Patient {
        birth_date: Some(s.into()),
        ..Patient::default()
    }
}

fn parent(s: &str) -> RelatedPerson {
    RelatedPerson {
        birth_date: Some(s.into()),
        ..RelatedPerson::default()
    }
}

fn no_wall_time(_: &str) -> Option<Date> {
    panic!("calendar dates and explicit offsets must not consult the device clock")
}

#[test]
fn companion_requires_a_date_but_parent_can_omit_it() {
    for p in [Patient::default(), patient("")] {
        assert_eq!(
            companion_birth_date_with(&p, &no_wall_time),
            Err(BirthDateError::Missing)
        );
    }
    for p in [RelatedPerson::default(), parent("")] {
        assert_eq!(parent_birth_date_with(&p, &no_wall_time), Ok(None));
    }
}

#[test]
fn approximate_dates_do_not_become_the_first_of_a_month() {
    for raw in ["1997", "2024-02", "2024-02T00:00", "2024T00:00:00Z"] {
        assert_eq!(
            companion_birth_date_with(&patient(raw), &no_wall_time),
            Err(BirthDateError::Incomplete)
        );
        assert_eq!(
            parent_birth_date_with(&parent(raw), &no_wall_time),
            Err(BirthDateError::Incomplete)
        );
    }
}

#[test]
fn invalid_calendar_days_are_not_normalized_into_a_different_month() {
    for raw in [
        "0000-01-01",
        "1900-02-29",
        "2000-02-30",
        "2023-02-29T03:00+05:45",
        "2021-11-31T12:00",
        "2000-12-00",
        "2024-01-01T04:81Z",
        "unknown",
    ] {
        assert_eq!(
            companion_birth_date_with(&patient(raw), &no_wall_time),
            Err(BirthDateError::Invalid)
        );
    }
}

#[test]
fn full_dates_keep_their_calendar_day_and_explicit_instants_keep_their_offset() {
    for (raw, expected) in [
        ("2000-02-29", "2000-02-29T00:00:00.000Z"),
        ("2024-02-01", "2024-02-01T00:00:00.000Z"),
        ("2024-03-01T01:00+02:00", "2024-02-29T23:00:00.000Z"),
    ] {
        let date = companion_birth_date_with(&patient(raw), &no_wall_time).unwrap();
        assert_eq!(date.as_iso(), expected);
        assert_eq!(
            parent_birth_date_with(&parent(raw), &no_wall_time),
            Ok(Some(date))
        );
    }
}

#[test]
fn offset_free_clocks_use_the_provided_resolution_or_fail() {
    let p = parent("2024-03-01T00:30");
    let resolve = |s: &str| {
        assert_eq!(s, "2024-03-01T00:30");
        format!("{s}+05:45").parse().ok()
    };
    let date = parent_birth_date_with(&p, &resolve).unwrap().unwrap();
    assert_eq!(date.as_iso(), "2024-02-29T18:45:00.000Z");
    assert_eq!(
        parent_birth_date_with(&p, &|_| None),
        Err(BirthDateError::Invalid)
    );
}

#[test]
fn native_clocks_preserve_skipped_and_repeated_time_behavior() {
    // Recorded with the original profile converters' calendar rules.
    let examples = [
        (
            "America/New_York",
            "2024-03-10T02:30",
            "2024-03-10T07:30:00.000Z",
        ),
        (
            "America/New_York",
            "2024-11-03T01:30:00.123456",
            "2024-11-03T05:30:00.123Z",
        ),
        (
            "America/New_York",
            "2024-02-29T24:00",
            "2024-03-01T05:00:00.000Z",
        ),
        ("America/New_York", "2024-03-10", "2024-03-10T00:00:00.000Z"),
        (
            "America/New_York",
            "2024-03-10T03:14:00+05:45",
            "2024-03-09T21:29:00.000Z",
        ),
        (
            "Europe/Berlin",
            "2024-03-31T02:30:01",
            "2024-03-31T01:30:01.000Z",
        ),
        (
            "Europe/Berlin",
            "2024-10-27T02:30",
            "2024-10-27T00:30:00.000Z",
        ),
        (
            "Europe/Berlin",
            "2024-01-01T00:15",
            "2023-12-31T23:15:00.000Z",
        ),
        (
            "Asia/Kathmandu",
            "2024-03-01T00:30",
            "2024-02-29T18:45:00.000Z",
        ),
        (
            "Asia/Kathmandu",
            "2024-03-01T00:30:59.999",
            "2024-02-29T18:45:59.999Z",
        ),
        (
            "Australia/Lord_Howe",
            "2024-10-06T02:15",
            "2024-10-05T15:45:00.000Z",
        ),
        (
            "Australia/Lord_Howe",
            "2024-04-07T01:45",
            "2024-04-06T14:45:00.000Z",
        ),
        (
            "Pacific/Apia",
            "2011-12-30T12:00",
            "2011-12-30T22:00:00.000Z",
        ),
        (
            "Etc/UTC",
            "2000-02-29T02:33:44.5678",
            "2000-02-29T02:33:44.567Z",
        ),
        ("Etc/UTC", "2024-03-01T00:30", "2024-03-01T00:30:00.000Z"),
    ];
    let zones: std::collections::BTreeSet<_> = examples.iter().map(|row| row.0).collect();
    const CHILD: &str = "BIRTH_DATE_CLOCK_CASE";
    if let Ok(zone) = std::env::var(CHILD) {
        assert!(zones.contains(zone.as_str()));
        for (_, raw, expected) in examples.into_iter().filter(|row| row.0 == zone) {
            let date = companion_birth_date(&patient(raw)).unwrap();
            assert_eq!(date.as_iso(), expected, "{zone} {raw}");
            assert_eq!(parent_birth_date(&parent(raw)), Ok(Some(date)));
        }
        return;
    }

    // Each process gets its own timezone without changing other tests' clocks.
    for zone in zones {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_clocks_preserve_skipped_and_repeated_time_behavior",
            ])
            .env(CHILD, zone)
            .env("TZ", zone)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{zone} {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn native_clocks_reject_invalid_times_and_keep_missing_dates_distinct() {
    for raw in [
        "2024-01-01T04:81",
        "2024-01-01T24:01",
        "2024-01-01T00:00:60",
        "9999-12-31T23:59:59",
        "9999-12-31T24:00",
    ] {
        assert_eq!(
            companion_birth_date(&patient(raw)),
            Err(BirthDateError::Invalid)
        );
        assert_eq!(
            parent_birth_date(&parent(raw)),
            Err(BirthDateError::Invalid)
        );
    }
    assert_eq!(parent_birth_date(&RelatedPerson::default()), Ok(None));
    assert_eq!(
        companion_birth_date(&Patient::default()),
        Err(BirthDateError::Missing)
    );
    assert_eq!(
        parent_birth_date(&parent("2024-02")),
        Err(BirthDateError::Incomplete)
    );
}
