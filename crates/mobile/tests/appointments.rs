use std::{collections::HashMap, ptr};
use yc_mobile::appointments::*;

fn location(lat: f64, lng: f64) -> BusinessCoordinates {
    BusinessCoordinates {
        lat: Some(lat),
        lng: Some(lng),
    }
}

#[test]
fn coordinates_resolve_each_axis() {
    let point = location(40.7128, -74.006);
    let fallback = location(34.0522, -118.2437);
    let absent = BusinessCoordinates::default();
    for (mapped, saved, expected) in [
        (Some(point), absent, point),
        (None, fallback, fallback),
        (Some(absent), absent, absent),
        (Some(point), fallback, point),
        (Some(absent), fallback, fallback),
        (
            Some(BusinessCoordinates {
                lat: Some(0.0),
                lng: None,
            }),
            fallback,
            location(0.0, -118.2437),
        ),
        (
            Some(BusinessCoordinates {
                lat: None,
                lng: Some(0.0),
            }),
            fallback,
            location(34.0522, 0.0),
        ),
    ] {
        let appointment = Appointment {
            business_id: "b".into(),
            business_coordinates: saved,
            ..Default::default()
        };
        let mut map = HashMap::<String, Business>::new();
        if let Some(coordinates) = mapped {
            map.insert(
                "b".into(),
                Business {
                    coordinates,
                    ..Default::default()
                },
            );
        }
        assert_eq!(get_business_coordinates(&appointment, &map), expected);
    }
}

#[test]
fn display_fields_and_original_record() {
    let mut appointment = Appointment {
        business_id: "b".into(),
        ..Default::default()
    };
    let mut map = HashMap::from([(
        "b".into(),
        Business {
            name: Some("Clinic".into()),
            address: Some("Unit A".into()),
            google_places_id: Some("p".into()),
            metadata: vec![7],
            ..Default::default()
        },
    )]);
    let check = |a: &Appointment, m: &HashMap<String, Business<Vec<i32>>>, expected| {
        let data = extract_business_data(a, m);
        assert_eq!(
            (
                data.business_name,
                data.business_address,
                data.google_places_id
            ),
            expected
        );
        match m.get("b") {
            Some(b) => assert!(ptr::eq(data.biz.unwrap(), b)),
            None => assert!(data.biz.is_none()),
        }
    };
    let primary = ("Clinic", "Unit A", Some("p"));
    check(&appointment, &map, primary);
    check(&appointment, &HashMap::new(), ("", "", None));
    appointment.organisation_name = Some("Saved".into());
    appointment.organisation_address = Some("Unit B".into());
    appointment.business_google_places_id = Some("q".into());
    check(&appointment, &map, primary);
    check(
        &appointment,
        &HashMap::new(),
        ("Saved", "Unit B", Some("q")),
    );
    let b = map.get_mut("b").unwrap();
    b.name = Some("".into());
    b.address = Some("".into());
    b.google_places_id = Some("".into());
    check(&appointment, &map, ("Saved", "Unit B", Some("")));
    map.insert(
        "b".into(),
        Business {
            name: Some(" ".into()),
            ..Default::default()
        },
    );
    check(&appointment, &map, (" ", "Unit B", Some("q")));
    map.insert("b".into(), Business::default());
    appointment.organisation_name = Some("".into());
    appointment.organisation_address = Some("".into());
    appointment.business_google_places_id = None;
    check(&appointment, &map, ("", "", None));
}

#[test]
fn great_circle_distances() {
    for (lat, lng, y, x, km) in [
        (37.7749, -122.4194, 37.8044, -122.2711, 13.438146696949902),
        (51.5074, -0.1278, 48.8566, 2.3522, 343.5560603410417),
        (40.7128, -74.006, 34.0522, -118.2437, 3935.746254609722),
        (-33.8688, 151.2093, 51.5074, -0.1278, 16993.933459795906),
        (0.0, 179.9, 0.0, -179.9, 22.238985328911923),
        (0.0, 0.0, 1.0, 1.0, 157.24938127194397),
        (90.0, 0.0, -90.0, 0.0, 20015.086796020572),
    ] {
        let a = Coords { lat, lng };
        let b = Coords { lat: y, lng: x };
        assert_eq!(calculate_distance_km(a, a), 0.0);
        for distance in [calculate_distance_km(a, b), calculate_distance_km(b, a)] {
            assert!((distance - km).abs() < 1e-9);
        }
    }
}

#[test]
fn unit_factors_and_round_trip() {
    assert_eq!(km_to_mi(0.0), 0.0);
    assert_eq!(mi_to_km(0.0), 0.0);
    assert_eq!(km_to_mi(1.0), 0.621371);
    assert_eq!(mi_to_km(1.0), 1.60934);
    assert!((km_to_mi(100.0) - 62.1371).abs() < 1e-12);
    assert!((mi_to_km(26.2) - 42.165).abs() < 0.05);
    assert!((km_to_mi(mi_to_km(42.195)) - 42.195).abs() < 0.005);
}

fn clinic(lat: f64, lng: f64) -> Business {
    Business {
        coordinates: location(lat, lng),
        ..Default::default()
    }
}

#[test]
fn ungrouped_clinics_keep_identity() {
    let clinics = [
        clinic(37.7, -122.4),
        clinic(37.7, -122.4),
        Business::default(),
    ];
    for (input, delta) in [
        (&clinics[..2], 0.05),
        (&clinics[..1], 0.0),
        (&clinics[..1], 0.5),
        (&clinics[..0], 0.5),
        (&clinics[2..], 0.5),
        (&clinics[..], 0.08_f64.next_down()),
    ] {
        let items = cluster_clinics(input, delta);
        assert_eq!(items.len(), input.len());
        for (item, original) in items.into_iter().zip(input) {
            assert!(matches!(item,MapItem::Clinic(c) if ptr::eq(c,original)));
        }
    }
}

fn cluster(id: &str, lat: f64, lng: f64, count: usize) -> MapItem<'static> {
    MapItem::Cluster {
        id: id.into(),
        lat,
        lng,
        count,
    }
}

#[test]
fn grid_cells_and_centroids() {
    let pair = [clinic(37.05, -122.05), clinic(37.06, -122.06)];
    assert_eq!(
        cluster_clinics(&pair, 0.5),
        [cluster(
            "cluster_370:-1221",
            (37.05 + 37.06) / 2.0,
            (-122.05 - 122.06) / 2.0,
            2
        )]
    );
    let same = [clinic(37.0, -122.0), clinic(37.0, -122.0)];
    assert_eq!(
        cluster_clinics(&same, 0.5),
        [cluster("cluster_370:-1220", 37.0, -122.0, 2)]
    );
    let separate = [clinic(37.0, -122.0), clinic(38.0, -121.0)];
    assert_eq!(
        cluster_clinics(&separate, 0.5),
        separate.each_ref().map(MapItem::Clinic)
    );
    let mixed = [
        clinic(37.01, -122.01),
        clinic(37.02, -122.02),
        clinic(38.0, -121.0),
    ];
    assert!(matches!(cluster_clinics(&mixed,0.5).as_slice(),
        [MapItem::Cluster {count:2,..}, MapItem::Clinic(c)] if ptr::eq(*c,&mixed[2])));
}

#[test]
fn threshold_and_missing_axes() {
    let mut clinics = [
        Business::default(),
        clinic(37.01, -122.01),
        clinic(37.02, -122.02),
        clinic(0.0, 1.0),
        clinic(2.0, 0.0),
    ];
    clinics[3].coordinates.lat = None;
    clinics[4].coordinates.lng = None;
    assert_eq!(
        cluster_clinics(&clinics, 0.5),
        cluster_clinics(&clinics[1..3], 0.5)
    );
    clinics[2] = clinic(37.01, -122.01);
    assert_eq!(
        cluster_clinics(&clinics, 0.08),
        [cluster("cluster_2313:-7626", 37.01, -122.01, 2)]
    );
}

#[test]
fn interleaved_cells_keep_first_seen_order() {
    let clinics = [
        (0.0, -0.0),
        (1.0, 1.0),
        (-0.25, 0.0),
        (0.5, 0.25),
        (-0.5, 0.5),
        (0.25, 0.5),
    ]
    .map(|(lat, lng)| Business {
        coordinates: location(lat, lng),
        metadata: vec![42],
        ..Default::default()
    });
    let items = cluster_clinics(&clinics, 5.0);
    assert!(matches!(items[1],MapItem::Clinic(c) if ptr::eq(c,&clinics[1])));
    assert_eq!(
        items,
        [
            MapItem::Cluster {
                id: "cluster_0:0".into(),
                lat: 0.25,
                lng: 0.25,
                count: 3
            },
            MapItem::Clinic(&clinics[1]),
            MapItem::Cluster {
                id: "cluster_-1:0".into(),
                lat: -0.375,
                lng: 0.25,
                count: 2
            }
        ]
    );
}

#[test]
fn exceptional_grid_labels() {
    for (lat, lng, id) in [
        (
            f64::INFINITY,
            f64::NEG_INFINITY,
            "cluster_Infinity:-Infinity",
        ),
        (1e21, f64::NAN, "cluster_1e+21:NaN"),
    ] {
        let pair = [clinic(lat, lng), clinic(lat, lng)];
        assert!(
            matches!(cluster_clinics(&pair,5.0).as_slice(),[MapItem::Cluster{id:key,..}] if key==id)
        );
    }
}
