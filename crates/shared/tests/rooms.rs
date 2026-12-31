use serde_json::Value;
use yc_shared::rooms::{Kind::*, from_location, to_location};

#[test]
fn legacy_location_roundtrips() {
    // Original converter captures: kind, attributes, encoded, decoded, optional initial Location.
    let cases: Vec<Vec<Value>> = serde_json::from_str(include_str!("rooms/legacy.json")).unwrap();
    assert_eq!(cases.len(), 34);
    for c in cases {
        let k = [Room, Unit, Group][c[0].as_u64().unwrap() as usize];
        if let Some(src) = c.get(4) {
            assert_eq!(from_location(k, src).unwrap(), c[1])
        }
        assert_eq!(to_location(k, &c[1]), c[2]);
        assert_eq!(from_location(k, &c[2]).unwrap(), c[3]);
    }
}
