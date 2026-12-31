use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Output, Stdio};
use yc_docs_search::{Match, Page, SearchDoc, SearchMode, build_index, rank, write_index};

fn run(input: &[u8]) -> Output {
    run_with_output(input, Stdio::piped())
}

fn run_with_output(input: &[u8], output: Stdio) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yc-docs-search"))
        .stdin(Stdio::piped())
        .stdout(output)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn page(file: &str, body: &str) -> Page {
    Page {
        title: "Guide".into(),
        file: file.into(),
        href: "/docs/guide".into(),
        body: body.into(),
    }
}

fn indexed_text(input: &str) -> String {
    let index = build_index(vec![page("index.md", input)]).unwrap();
    let docs: Vec<SearchDoc> = serde_json::from_slice(&index).unwrap();
    docs[0].text.clone()
}

#[test]
fn command_preserves_fields_and_removes_only_matching_fences() {
    let input = json!([{
        "file":"apps/backend/routers/visits.md", "title":"Visits", "href":"/docs/visits",
        "body":"## Visit\n  ```md\n~~~\nexample\n```\n`open` [a visit](./visit)\n~~~\nunclosed"
    }]);
    let result = run(input.to_string().as_bytes());
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        json!([{"title":"Visits","href":"/docs/visits","section":"Backend API","text":"Visit open a visit"}])
    );
}

#[test]
fn malformed_pages_fail_without_echoing_input_or_writing_a_partial_index() {
    let result = run(br#"[{"file":"sample.md","body":"example only"}]"#);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert_eq!(
        String::from_utf8(result.stderr).unwrap(),
        "Could not index documentation. Expected a JSON array of pages.\n"
    );
}

#[test]
fn short_writes_fail_at_the_array_start_each_entry_and_the_closing_bracket() {
    let pages = || vec![page("guides/a", "Visits"), page("index.md", "Café")];
    let expected = concat!(
        r#"[{"title":"Guide","href":"/docs/guide","section":"Guides","text":"Visits"},"#,
        r#"{"title":"Guide","href":"/docs/guide","section":"Overview","text":"Café"}]"#,
    )
    .as_bytes();
    assert_eq!(build_index(pages()).unwrap(), expected);
    for limit in 0..expected.len() {
        let mut buffer = vec![0; limit];
        let failure = write_index(pages(), &mut buffer[..]).unwrap_err();
        assert_eq!(failure.io_error_kind(), Some(std::io::ErrorKind::WriteZero));
        assert_eq!(buffer, &expected[..limit]);
    }
}

#[test]
fn a_late_malformed_page_cannot_publish_the_first_document() {
    let result = run(br#"[{"title":"One","file":"one","href":"/one","body":"First"},{}]"#);
    assert!(!result.status.success());
    assert_eq!(result.stdout, b"");
    assert_eq!(
        result.stderr,
        b"Could not index documentation. Expected a JSON array of pages.\n"
    );
}

#[test]
fn closed_output_reports_an_error_while_writing_a_large_index() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let input = vec![
        json!({"file":"guide.md","title":"Guide","href":"/guide","body":"界".repeat(4000)});
        4
    ];
    let result = run_with_output(&serde_json::to_vec(&input).unwrap(), writer.into());
    assert!(!result.status.success());
    assert_eq!(result.stderr, b"Could not write the search index.\n");
}

#[test]
fn closed_output_reports_a_write_failure_even_for_an_empty_index() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let result = run_with_output(b"[]", writer.into());
    assert!(!result.status.success());
    assert_eq!(result.stderr, b"Could not write the search index.\n");
}

#[test]
fn sections_follow_corpus_order() {
    let pages = [
        "apps/intro.md",
        "guides/start.md",
        "ui-system/text.md",
        "policies/a.md",
        "index.md",
    ]
    .map(|file| page(file, ""))
    .into();
    let entries: Vec<Value> = serde_json::from_slice(&build_index(pages).unwrap()).unwrap();
    let labels: Vec<_> = entries
        .iter()
        .map(|doc| doc["section"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        ["Apps", "Guides", "UI System", "Policies", "Overview"]
    );
}

#[test]
fn formatting_and_incomplete_markup_retain_visible_text() {
    for (input, expected) in [
        (" > A_*B|#C \u{feff}D\u{85}E", "A B C D\u{85}E"),
        (
            "one<!-- omit\nthis -->two<!-- unfinished",
            "one two<!-- unfinished",
        ),
        (
            "[one] [two](target) [nested [label](x) [end",
            "[one] two nested [label [end",
        ),
        (
            "`one``two``three [unfinished](",
            "onetwo`three [unfinished](",
        ),
        ("~~~\nexample\n  ~~~\nshown", "shown"),
    ] {
        assert_eq!(indexed_text(input), expected);
    }
    assert_eq!(indexed_text(&"[".repeat(100_000)), "[".repeat(4000));
}

#[test]
fn excerpts_match_utf16_slicing_even_inside_a_supplementary_character() {
    let prefix = "é".repeat(3998);
    assert_eq!(
        indexed_text(&format!("{prefix}🐾tail")),
        format!("{prefix}🐾")
    );
    let index = build_index(vec![page("a.md", &format!("{prefix}a🐾tail"))]).unwrap();
    assert!(index.ends_with(br#"a\ud83d"}]"#));
    let docs: Vec<SearchDoc> = serde_json::from_slice(&index).unwrap();
    assert_eq!(docs[0].text, format!("{prefix}a"));
    assert_eq!(
        rank(&docs, "éa", SearchMode::Strict, str::cmp),
        [Match { index: 0, score: 1 }]
    );
    for query in ["🐾", "tail", "�"] {
        assert!(rank(&docs, query, SearchMode::Strict, str::cmp).is_empty());
    }
    for bad in [r#""a\ud83d""#, r#""\udc00""#, "false"] {
        let doc = format!(r#"{{"title":"Guide","text":{bad}}}"#);
        assert!(serde_json::from_str::<SearchDoc>(&doc).is_err());
    }
}

fn doc(title: &str, text: &str) -> SearchDoc {
    SearchDoc {
        title: title.into(),
        text: text.into(),
    }
}

#[test]
fn strict_requires_every_term_and_counts_title_before_body() {
    let docs = [
        doc("Visit", "visit guide"),
        doc("Intro", "guide visit"),
        doc("Guide", ""),
    ];
    assert_eq!(
        rank(
            &docs,
            " GUIDE\u{feff}visit Visit ",
            SearchMode::Strict,
            str::cmp
        ),
        [
            Match {
                index: 0,
                score: 21
            },
            Match { index: 1, score: 3 }
        ]
    );
    assert!(rank(&docs, " \t ", SearchMode::Candidates, str::cmp).is_empty());
}

#[test]
fn candidates_widen_below_three_and_respect_locale_and_stable_ties() {
    let docs = [
        doc("a", "cat"),
        doc("b", "cat dog"),
        doc("a", "cat dog"),
        doc("z", "dog cat"),
        doc("c", "bird"),
    ];
    let order = |docs: &[SearchDoc]| {
        rank(docs, "cat dog", SearchMode::Candidates, |a, b| b.cmp(a))
            .into_iter()
            .map(|hit| hit.index)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&docs[..3]), [1, 2, 0]);
    assert_eq!(order(&docs), [3, 1, 2]);
    assert_eq!(
        rank(&docs, "bird cat", SearchMode::Candidates, str::cmp)[0].index,
        0
    );
}

#[test]
fn only_candidate_lists_are_capped_after_sorting() {
    let mut docs: Vec<_> = (0..30).map(|_| doc("Guide", "cat")).collect();
    docs.push(doc("Cat", ""));
    let candidates = rank(&docs, "cat", SearchMode::Candidates, str::cmp);
    assert_eq!(candidates.len(), 25);
    assert_eq!(
        candidates[0],
        Match {
            index: 30,
            score: 10
        }
    );
    assert_eq!(rank(&docs, "cat", SearchMode::Strict, str::cmp).len(), 31);
    assert_eq!(
        rank(&docs, "cat dog", SearchMode::Candidates, str::cmp).len(),
        25
    );
}
