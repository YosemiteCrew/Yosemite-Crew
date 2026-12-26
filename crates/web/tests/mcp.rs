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
    assert!(first.contains(r#"input id="mcp-14-key""#));
    assert!(!second.contains("mcp-14-key"));
    assert!(second.contains(r#"type="password""#));
    assert!(second.contains(r#"value="""#));
    assert!(second.contains(r#"autoComplete="off""#));
    assert!(!second.contains("{{field}}"));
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
        assert!(html.contains(&format!(">{name}</code>")));
    }
    assert_eq!(html.matches(r#"role="tab""#).count(), 5);
    assert_eq!(html.matches(r#"aria-selected="true""#).count(), 1);
    assert!(html.contains(r#"role="tabpanel" tabindex="0""#));
    assert!(html.contains("“What practices can my key access?”"));
    assert!(html.contains("“Show me appointments for practice org_abc from last week”"));
    assert!(html.contains("“What&#x27;s my API usage this month?”"));
}
