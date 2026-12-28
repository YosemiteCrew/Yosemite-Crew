use super::{decode, encode, uuid};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

const ID: &str = "01234567-89ab-cdef-0123-456789ABCDEF";

#[test]
fn page_links_keep_the_position_and_original_identifier_case() {
    for (millis, expected) in [
        (
            -999_999_999_999_999,
            "LTk5OTk5OTk5OTk5OTk5OXwwMTIzNDU2Ny04OWFiLWNkZWYtMDEyMy00NTY3ODlBQkNERUY",
        ),
        (-1, "LTF8MDEyMzQ1NjctODlhYi1jZGVmLTAxMjMtNDU2Nzg5QUJDREVG"),
        (0, "MHwwMTIzNDU2Ny04OWFiLWNkZWYtMDEyMy00NTY3ODlBQkNERUY"),
        (
            999_999_999_999_999,
            "OTk5OTk5OTk5OTk5OTk5fDAxMjM0NTY3LTg5YWItY2RlZi0wMTIzLTQ1Njc4OUFCQ0RFRg",
        ),
    ] {
        assert_eq!(encode(millis, ID), expected);
        assert_eq!(decode(expected), Some((millis, ID.to_owned())));
    }
}

#[test]
fn copied_positions_allow_existing_padding_and_trailing_bits() {
    let zero = encode(0, ID);
    let mut last = zero.clone();
    assert_eq!(last.pop(), Some('Y'));
    last.push('Z');
    for raw in [format!(" \n{zero}=="), format!("{zero}=ignored"), last] {
        assert_eq!(decode(&raw), Some((0, ID.to_owned())));
    }
    let before = encode(-1, ID);
    assert_eq!(decode(&format!("{before}A")), Some((-1, ID.to_owned())));
    assert!(decode(&format!("{zero}A")).is_none());
}

#[test]
fn cursors_need_one_signed_decimal_time_and_one_identifier() {
    let make = |text: &str| URL_SAFE_NO_PAD.encode(text);
    for value in [
        "",
        "+1",
        "-",
        "3.5",
        "1e2",
        " 42",
        "-1000000000000000",
        "1000000000000000",
    ] {
        assert_eq!(decode(&make(&format!("{value}|{ID}"))), None);
    }
    for id in [
        "",
        "other",
        "01234567_89ab-cdef-0123-456789ABCDEF",
        "01234567-89ab-cdef-0123-456789ABCDEG",
    ] {
        assert!(!uuid(id));
        assert_eq!(decode(&encode(0, id)), None);
    }
    assert_eq!(decode(&make(&format!("1|{ID}|"))), None);
    assert_eq!(decode(&make(ID)), None);
    assert_eq!(
        decode(&make(&format!("-0000|{ID}"))),
        Some((0, ID.to_owned()))
    );
    for invalid in ["+", "/", "-_", "_w", "AA", "="] {
        assert!(decode(invalid).is_none());
    }
}
