use serde_json::json;
use yc_docs_search::{
    Page, build_index,
    combobox::{DEBOUNCE_MS, Key, SearchBox, State},
};

fn page(title: &str, slug: &str, body: &str) -> Page {
    Page {
        title: title.into(),
        file: format!("guides/{slug}.md"),
        href: format!("/docs/{slug}"),
        body: body.into(),
    }
}

fn index() -> Vec<u8> {
    build_index(vec![
        page("Guide", "guide", "Book an appointment"),
        page("Book appointment", "book", ""),
        page("Book", "book-only", ""),
        page("Check-in", "arrive", ""),
    ])
    .unwrap()
}

fn visible(search: &SearchBox) -> Vec<&str> {
    search.suggestions().map(|s| s.href).collect()
}

fn ready() -> SearchBox {
    let mut search = SearchBox::default();
    assert!(search.focus());
    search.input("book appointment".into(), str::cmp);
    search.load(&index(), str::cmp);
    search
}

#[test]
fn first_focus_loads_once_and_retry_keeps_text_without_leaving_the_page() {
    let mut search = SearchBox::default();
    assert_eq!(search.state(), State::Idle);
    assert!(search.focus());
    assert_eq!(search.state(), State::Loading);
    assert!(!search.focus());
    search.input("book appointment".into(), str::cmp);
    assert!(search.expanded());
    assert!(search.request().is_none());
    search.load(b"not an index", str::cmp);
    assert_eq!(search.state(), State::Unavailable);
    assert!(search.focus());
    let unsafe_index =
        br#"[{"title":"Page","href":"//example.invalid","section":"Other","text":"book"}]"#;
    search.load(unsafe_index, str::cmp);
    assert_eq!(search.state(), State::Unavailable);
    assert!(search.focus());
    search.load(&index(), str::cmp);
    assert_eq!(search.state(), State::Ready);
    assert!(!search.focus());
    search.load(b"late failure", str::cmp);
    assert_eq!(search.query(), "book appointment");
    assert_eq!(visible(&search), ["/docs/book", "/docs/guide"]);
    let first = search.suggestions().next().unwrap();
    assert_eq!((first.title, first.section), ("Book appointment", "Guides"));
    assert_eq!(DEBOUNCE_MS, 120);
}

#[test]
fn ordering_filters_unretrieved_links_and_tracks_keyboard_selection_by_href() {
    let mut search = ready();
    let (generation, query) = search.request().unwrap();
    assert_eq!(query, "book appointment");
    assert_eq!(search.key("ArrowDown"), Key::Select);
    assert_eq!(search.active(), Some(0));
    for raw in [
        r#"{"order":null}"#,
        r#"{"order":[]}"#,
        r#"{"order":["/docs/guide",false]}"#,
        r#"{"order":["/docs/arrive","/docs/missing"]}"#,
    ] {
        assert!(!search.order(generation, raw.as_bytes(), str::cmp));
        assert_eq!(visible(&search), ["/docs/book", "/docs/guide"]);
    }
    assert!(search.order(
        generation,
        br#"{"order":["/docs/guide","/docs/arrive","/docs/guide","/docs/book-only","/docs/book"]}"#,
        str::cmp
    ));
    assert_eq!(
        visible(&search),
        ["/docs/guide", "/docs/book-only", "/docs/book"]
    );
    assert_eq!(search.key("Enter"), Key::Follow(2));
    assert!(search.order(generation, br#"{"order":["/docs/guide"]}"#, str::cmp));
    assert_eq!(search.active(), None);
    assert_eq!(search.key("Enter"), Key::Ignore);
}

#[test]
fn a_closed_or_replaced_request_cannot_reorder_the_same_text_later() {
    let mut search = ready();
    let original = search.request().unwrap().0;
    let reply = br#"{"order":["/docs/guide"]}"#;
    search.close();
    assert!(!search.expanded());
    assert!(!search.order(original, reply, str::cmp));
    assert!(!search.focus());
    assert!(!search.order(original, reply, str::cmp));
    let second = search.request().unwrap().0;
    search.input("check".into(), str::cmp);
    search.input("book appointment".into(), str::cmp);
    assert!(!search.order(second, reply, str::cmp));
    assert_eq!(visible(&search), ["/docs/book", "/docs/guide"]);
    assert!(search.order(search.request().unwrap().0, reply, str::cmp));
    assert_eq!(visible(&search), ["/docs/guide"]);
}

#[test]
fn keyboard_stops_at_edges_and_does_not_clear_the_query_on_escape() {
    let mut search = ready();
    assert_eq!(search.key("Tab"), Key::Ignore);
    assert_eq!(search.key("Enter"), Key::Ignore);
    for (name, expected) in [
        ("ArrowUp", 0),
        ("ArrowDown", 1),
        ("ArrowDown", 1),
        ("Home", 0),
        ("End", 1),
        ("ArrowUp", 0),
    ] {
        assert_eq!(search.key(name), Key::Select);
        assert_eq!(search.key("Enter"), Key::Follow(expected));
    }
    assert_eq!(search.key("Escape"), Key::Update);
    assert!(!search.expanded());
    assert_eq!(search.active(), None);
    assert_eq!(search.key("End"), Key::Ignore);
    assert_eq!(search.query(), "book appointment");
    search.input("book".into(), str::cmp);
    search.key("End");
    search.input("no such result".into(), str::cmp);
    assert_eq!(search.active(), None);
    assert_eq!(search.key("ArrowDown"), Key::Ignore);
    search.input(" \u{feff}\n".into(), str::cmp);
    assert!(!search.expanded());
    assert!(search.request().is_none());
}

#[test]
fn display_and_candidate_limits_apply_separately_and_keep_reader_order() {
    let mut search = SearchBox::default();
    search.focus();
    let pages = (0..27)
        .map(|i| page(&format!("Note {i:02}"), &i.to_string(), "note"))
        .collect();
    search.load(&build_index(pages).unwrap(), str::cmp);
    let backwards = |a: &str, b: &str| b.cmp(a);
    search.input("note".into(), backwards);
    assert_eq!(search.suggestions().len(), 8);
    assert_eq!(visible(&search)[0], "/docs/26");
    let order: Vec<_> = (0..27).map(|i| format!("/docs/{i}")).collect();
    let wire = json!({"order":order}).to_string();
    assert!(search.order(search.request().unwrap().0, wire.as_bytes(), backwards));
    assert_eq!(search.suggestions().len(), 8);
    assert_eq!(visible(&search)[0], "/docs/2");
    assert_eq!(visible(&search)[7], "/docs/9");
}
