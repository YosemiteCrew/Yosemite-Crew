use yc_web::mcp::{configuration, page};

fn verify(indices: &[usize]) {
    type Example = (String, usize, String, String);
    let records: Vec<Example> = serde_json::from_str(include_str!("mcp/config.json")).unwrap();
    let mut matched = 0;
    for (base, index, subtitle, text) in records {
        if indices.contains(&index) {
            let item = configuration(index, &base).unwrap();
            assert_eq!(item.label, subtitle);
            assert_eq!(item.text, text);
            assert_eq!(item.needs_key(), index != 3);
            matched += 1;
        }
    }
    assert_eq!(matched, 6 * indices.len());
}

#[test]
fn desktop_and_cursor_keep_the_same_configuration_but_distinct_instructions() {
    verify(&[0, 2]);
}

#[test]
fn editor_uses_the_nested_server_map() {
    verify(&[1]);
}

#[test]
fn container_inherits_the_address_by_name_only() {
    verify(&[3]);
}

#[test]
fn terminal_trims_all_trailing_slashes() {
    verify(&[4]);
}

#[test]
fn unrecognized_targets_have_nothing_to_copy() {
    for index in [5, usize::MAX] {
        assert!(configuration(index, "").is_none());
    }
}

#[test]
fn separate_views_have_associated_labels_and_no_initial_value() {
    let first = page(14);
    let second = page(15);
    assert_eq!(first.matches("mcp-14-key").count(), 2);
    assert!(first.contains(r#"for="mcp-14-key""#));
    assert!(!second.contains("mcp-14-key"));
    for (html, id) in [(&first, "mcp-14-key"), (&second, "mcp-15-key")] {
        assert_eq!(html.matches("<input").count(), 1);
        let (_, field) = html.split_once("<input").unwrap();
        let (attributes, _) = field.split_once('>').unwrap();
        let attributes: Vec<_> = attributes.split_ascii_whitespace().collect();
        let expected = format!(r#"id="{id}""#);
        assert!(attributes.contains(&expected.as_str()));
        assert!(attributes.contains(&r#"type="password""#));
        assert!(attributes.contains(&r#"value="""#));
        assert!(
            attributes
                .iter()
                .any(|attr| attr.eq_ignore_ascii_case(r#"autocomplete="off""#))
        );
        assert!(html.contains(&format!(r#"for="{id}""#)));
        assert!(!html.contains("{{field}}"));
    }
}

#[test]
fn includes_the_existing_four_tools_examples_and_keyboard_controls() {
    let html = page(1);
    assert_eq!(html.matches(r#"class="MCPToolCard""#).count(), 4);
    for name in [
        "list_organizations",
        "get_usage",
        "list_appointments",
        "get_appointment",
    ] {
        let tool = format!(r#"<code class="MCPToolName">{name}</code"#);
        let tail = html.split_once(&tool).map(|(_, tail)| tail);
        assert!(tail.is_some_and(|s| s.trim_ascii_start().starts_with('>')));
    }
    assert_eq!(html.matches(r#"role="tab""#).count(), 5);
    assert_eq!(html.matches(r#"aria-selected="true""#).count(), 1);
    assert!(html.contains(r#"role="tabpanel" tabindex="0""#));
    assert!(html.contains("“What practices can my key access?”"));
    assert!(html.contains("“Show me appointments for practice org_abc from last week”"));
    assert!(html.contains("“What&#x27;s my API usage this month?”"));
}

#[test]
fn the_setup_view_uses_only_the_published_api_address() {
    use yc_web::mcp::portal_address;
    let host = "https://practice.invalid/app/";
    assert_eq!(
        portal_address(host, "https://practice.invalid/app///"),
        Some("https://practice.invalid/app")
    );
    for requested in [
        "",
        "https://elsewhere.invalid/app",
        "https://practice.invalid",
        "https://practice.invalid/app/other",
    ] {
        assert_eq!(portal_address(host, requested), None);
    }
    assert_eq!(portal_address("", "https://elsewhere.invalid"), None);
    assert_eq!(portal_address("", "/"), Some(""));
}

#[test]
fn command_setup_accepts_paths_but_never_shell_syntax_or_user_information() {
    use yc_web::mcp::portal_address;
    for valid in [
        "https://example.invalid/ä",
        "https://example.invalid:8443/path-a_1/~index",
        "http://localhost:3000/api",
        "http://127.0.0.1",
    ] {
        assert_eq!(portal_address(valid, valid), Some(valid));
    }
    for invalid in [
        "not-an-address",
        "https:///missing-host",
        "https://example.invalid:90000",
        "https://user@example.invalid",
        "http://example.invalid",
        "http://localhost.example.invalid",
        "file://localhost/dir",
        "https://example.invalid/a?b=1&c=2",
        "https://example.invalid/a#b",
        "https://example.invalid/../etc",
        "https://example.invalid/./etc",
    ] {
        assert_eq!(portal_address(invalid, invalid), None);
    }
    for character in " \n\r\t\0;&|$<!'\"()>\u{a0}\\*%=#\u{60}".chars() {
        let invalid = format!("https://example.invalid/one{character}two");
        assert!(portal_address(&invalid, &invalid).is_none());
    }
}
