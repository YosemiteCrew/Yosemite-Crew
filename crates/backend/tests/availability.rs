use serde_json::{json, to_value};
use yc_backend::availability::{AvailabilityStatus::*, DayOfWeek::*, *};

const START: i64 = 1_773_014_400_000;
const MIN: i64 = 60_000;
const H: i64 = 60 * MIN;
const DAY: i64 = 24 * H;
const DATES: [&str; 7] = [
    "2026-03-09",
    "2026-03-10",
    "2026-03-11",
    "2026-03-12",
    "2026-03-13",
    "2026-03-14",
    "2026-03-15",
];

fn monday() -> Midnight {
    Midnight::new(START).unwrap()
}
fn slot(start: &str, end: &str) -> Slot {
    Slot::new(start, end, true).unwrap()
}
fn block(start: i64, end: i64) -> OccupancyWindow {
    OccupancyWindow {
        start_ms: START + start,
        end_ms: START + end,
    }
}
fn row(day_of_week: DayOfWeek, slots: Vec<Slot>) -> WeekSlotSource {
    WeekSlotSource { day_of_week, slots }
}

#[test]
fn validate_inputs() {
    use AvailabilityError::*;
    for t in [
        "", "9:00", "09:5", "09:00:00", "09-00", "24:00", "30:00", "12:60", "00:0x", "00:00 ",
    ] {
        assert_eq!(Slot::new(t, "23:59", true), Err(InvalidTime));
        assert_eq!(Slot::new("00:00", t, true), Err(InvalidTime));
    }
    for end in ["08:59", "09:00"] {
        assert_eq!(Slot::new("09:00", end, true), Err(InvalidRange));
    }
    assert_eq!(slot("00:00", "23:59").minutes(), (0, 1439));
    assert_eq!(Midnight::new(START + 1), Err(InvalidMidnight));
    let last = i64::MAX - i64::MAX % DAY;
    assert_eq!(Midnight::new(last), Err(InvalidMidnight));
    assert_eq!(
        split_windows_by_day(&[], Midnight::new(last - DAY).unwrap()),
        Err(InvalidMidnight)
    );
    for (length, gap) in [(0, 0), (-1, 5), (0, 10), (1, i64::MAX), (i64::MAX, 0)] {
        assert_eq!(
            generate_bookable_windows(&[], length, gap),
            Err(InvalidStride)
        );
    }
}

#[test]
fn visits() {
    let first = slot("09:00", "09:30");
    let hour = Slot::new("09:00", "10:00", false).unwrap();
    for buffer in [0, -15, i64::MIN] {
        assert_eq!(
            generate_bookable_windows(&[hour], 30, buffer).unwrap(),
            [first, slot("09:30", "10:00")]
        );
    }
    assert_eq!(generate_bookable_windows(&[hour], 30, 15).unwrap(), [first]);
    assert_eq!(
        generate_bookable_windows(&[slot("09:00", "09:45")], 30, 0).unwrap(),
        [first]
    );
    assert!(
        generate_bookable_windows(&[slot("09:00", "09:15")], 30, 0)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        generate_bookable_windows(&[slot("09:00", "11:00"), slot("07:00", "07:30")], 30, 15)
            .unwrap(),
        [
            first,
            slot("09:45", "10:15"),
            slot("10:30", "11:00"),
            slot("07:00", "07:30")
        ]
    );
}

#[test]
fn fragments() {
    let original = Slot::new("09:00", "12:00", false).unwrap();
    let split = |a, b| split_slot_around_occupancy(original, block(a, b), monday());
    assert_eq!(split(0, 9 * H), [original]);
    assert_eq!(split(12 * H, DAY), [original]);
    assert_eq!(
        split(10 * H, 11 * H),
        [slot("09:00", "10:00"), slot("11:00", "12:00")]
    );
    assert!(split(9 * H, 12 * H).is_empty());
    // The old minute display produced 09:00–09:00 and 11:00–12:00 here.
    // Only the second fragment has any free minutes, starting at 11:01.
    assert_eq!(split(9 * H + 1, 11 * H + MIN - 1), [slot("11:01", "12:00")]);
    assert_eq!(split(10 * H, 10 * H), [original]);
    assert_eq!(split(11 * H, 10 * H), [original]);
    assert!(split(9 * H, 12 * H - 1).is_empty());
}

#[test]
fn subminute_visits_leave_only_nonoverlapping_bookable_minutes() {
    let shift = slot("09:00", "12:00");
    for (start, end) in [
        (10 * H + 1, 11 * H + 59_000),
        (10 * H - 1, 10 * H + 1),
        (11 * H, 11 * H + 1),
        (9 * H, 12 * H - 1),
    ] {
        let parts = split_slot_around_occupancy(shift, block(start, end), monday());
        let visits = generate_bookable_windows(&parts, 1, 0).unwrap();
        let expected: Vec<_> = (540..720)
            .filter(|m| (m + 1) * MIN <= start || m * MIN >= end)
            .map(|m| (m, m + 1))
            .collect();
        assert_eq!(
            visits.iter().map(Slot::minutes).collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn midnight_cuts_preserve_adjacent_visits_and_drop_partial_minutes() {
    let base = [
        row(Monday, vec![slot("23:55", "23:59")]),
        row(Tuesday, vec![slot("00:00", "00:05")]),
    ];
    let resolve = |end| {
        compute_week_availability(monday(), DATES, &base, None, &[block(DAY - MIN - 1, end)])
            .unwrap()
    };
    let adjacent = resolve(DAY);
    assert_eq!(adjacent[0].slots, [slot("23:55", "23:58")]);
    assert_eq!(adjacent[1].slots, [slot("00:00", "00:05")]);
    for end in [DAY + 1, DAY + MIN] {
        assert_eq!(resolve(end)[1].slots, [slot("00:01", "00:05")]);
    }
}

#[test]
fn clipping() {
    let segments = split_windows_by_day(
        &[
            block(7 * DAY - 1, 8 * DAY),
            block(-DAY, DAY + 1),
            block(-DAY, 0),
            block(7 * DAY, 8 * DAY),
            block(H, H),
            block(9 * H, 8 * H),
        ],
        monday(),
    )
    .unwrap();
    assert_eq!(
        segments,
        [
            block(7 * DAY - 1, 7 * DAY),
            block(0, DAY),
            block(DAY, DAY + 1)
        ]
    );
    let pre_epoch = OccupancyWindow {
        start_ms: -1,
        end_ms: 1,
    };
    let parts = split_windows_by_day(&[pre_epoch], Midnight::new(-DAY).unwrap()).unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].end_ms, 0);
}

#[test]
fn overrides() {
    let early = slot("07:00", "08:00");
    let late = Slot::new("15:00", "16:00", false).unwrap();
    let base = [
        row(Monday, vec![early]),
        row(Tuesday, vec![early]),
        row(Tuesday, vec![late]),
        row(Friday, vec![early]),
    ];
    let changes = [
        row(Monday, vec![early]),
        row(Monday, vec![late, early]),
        row(Friday, vec![]),
    ];
    let week = compute_week_availability(monday(), DATES, &base, Some(&changes), &[]).unwrap();
    assert_eq!(week.each_ref().map(|d| d.date), DATES);
    assert_eq!(
        week.each_ref().map(|d| d.day_of_week),
        [
            Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday
        ]
    );
    assert_eq!(week[0].slots, [late, early]);
    assert_eq!(week[1].slots, [late]);
    assert!(week[2..].iter().all(|d| d.slots.is_empty()));
    assert_eq!(
        to_value(&week[1]).unwrap(),
        json!({"date":"2026-03-10","dayOfWeek":"TUESDAY","slots":[{"startTime":"15:00","endTime":"16:00","isAvailable":false}]})
    );
}

#[test]
fn successive_cuts() {
    let base = [row(Monday, vec![slot("10:00", "14:00")])];
    let blocks = [
        block(11 * H, 12 * H),
        block(9 * H, 10 * H + 30 * MIN),
        block(13 * H + 30 * MIN, 15 * H),
        block(7 * H, 8 * H),
    ];
    let week = compute_week_availability(monday(), DATES, &base, None, &blocks).unwrap();
    assert_eq!(
        week[0].slots,
        [slot("10:30", "11:00"), slot("12:00", "13:30")]
    );
}

#[test]
fn spanning_closures() {
    let base = [Sunday, Monday, Tuesday, Wednesday, Thursday]
        .map(|day| row(day, vec![slot("09:00", "17:00")]));
    let blocks = [
        block(-2 * DAY + 9 * H, 12 * H),
        block(DAY + 15 * H, 3 * DAY + 10 * H),
    ];
    let week = compute_week_availability(monday(), DATES, &base, None, &blocks).unwrap();
    assert_eq!(week[0].slots, [slot("12:00", "17:00")]);
    assert_eq!(week[1].slots, [slot("09:00", "15:00")]);
    assert!(week[2].slots.is_empty());
    assert_eq!(week[3].slots, [slot("10:00", "17:00")]);
    assert_eq!(week[6].slots, [slot("09:00", "17:00")]);
}

#[test]
fn status() {
    let slots = [
        slot("07:00", "08:00"),
        Slot::new("09:00", "10:00", false).unwrap(),
    ];
    let at =
        |offset, occupied| resolve_status_from_slots(START + offset, monday(), &slots, occupied);
    assert_eq!(at(9 * H, true), Consulting);
    assert_eq!(
        resolve_status_from_slots(START, monday(), &[], true),
        Consulting
    );
    assert_eq!(
        resolve_status_from_slots(START, monday(), &[], false),
        OffDuty
    );
    assert_eq!(to_value(OffDuty).unwrap(), "Off-Duty");
    assert_eq!(at(9 * H - 1, false), Unavailable);
    assert_eq!(at(9 * H, false), Available);
    assert_eq!(at(10 * H - 1, false), Available);
    assert_eq!(at(10 * H, false), Unavailable);
    assert_eq!(at(DAY + 9 * H, false), Unavailable);
}
