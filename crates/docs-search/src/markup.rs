use yc_shared::ecma_whitespace as whitespace;

fn strip_fences(markdown: &str) -> String {
    let mut fence = None;
    let mut kept = Vec::new();
    for line in markdown.split('\n') {
        let start = line.trim_start_matches(whitespace);
        let marker = ["```", "~~~"].into_iter().find(|m| start.starts_with(m));
        if let Some(open) = fence {
            if marker == Some(open) {
                fence = None;
            }
        } else if marker.is_some() {
            fence = marker;
        } else {
            kept.push(line);
        }
    }
    kept.join("\n")
}

fn strip_comments(mut text: &str) -> String {
    let mut out = String::new();
    while let Some((before, comment)) = text.split_once("<!--") {
        let Some((_, rest)) = comment.split_once("-->") else {
            break;
        };
        out.push_str(before);
        out.push(' ');
        text = rest;
    }
    out.push_str(text);
    out
}

fn strip_targets(mut text: &str) -> String {
    let mut out = String::new();
    while let Some((before, label)) = text.split_once('[') {
        let Some((display, suffix)) = label.split_once(']') else {
            break;
        };
        if let Some(target) = suffix.strip_prefix('(') {
            let Some((_, rest)) = target.split_once(')') else {
                break;
            };
            out.push_str(before);
            out.push_str(display);
            text = rest;
        } else {
            out.push_str(&text[..text.len() - suffix.len()]);
            text = suffix;
        }
    }
    out.push_str(text);
    out
}

pub(super) fn search_text(markdown: &str) -> String {
    let plain = strip_targets(&strip_comments(&strip_fences(markdown)));
    let paired = plain.matches('`').count() & !1;
    let mut ticks = 0;
    let mut gap = false;
    let mut out = String::new();
    for c in plain.chars() {
        if c == '`' && ticks < paired {
            ticks += 1;
        } else if whitespace(c) || matches!(c, '*' | '_' | '>' | '|' | '#') {
            gap = !out.is_empty();
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }
            out.push(c);
        }
    }
    out
}
