use super::{CACHE, NO_STORE, Reply, decode, json_response, repository};
use chrono::{Datelike, NaiveDateTime, Timelike};
use http::Request;
use serde::Deserialize;
use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use std::fmt;
use yc_shared::ecma_whitespace;

// Format the shortest decimal with grouping and at most three fraction digits.
pub(super) fn count(n: f64) -> String {
    let sign = if n.is_sign_negative() { "-" } else { "" };
    let decimal = n.abs().to_string();
    let (whole, rest) = decimal.split_once('.').unwrap_or((&decimal, ""));
    let mut digits = format!("{whole}{rest:0<3}");
    let keep = whole.len() + 3;
    let round_up = digits.as_bytes().get(keep).is_some_and(|&ch| ch >= b'5');
    digits.truncate(keep);
    if round_up {
        // A nonzero fourth decimal means the remaining digits fit in a u64.
        digits = format!(
            "{:04}",
            digits.parse::<u64>().expect("finite decimal digits") + 1
        );
    }
    let (whole, tail) = digits.split_at(digits.len() - 3);
    let mut text = sign.to_owned();
    for (i, c) in whole.char_indices() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(c);
    }
    let tail = tail.trim_end_matches('0');
    if !tail.is_empty() {
        text.push('.');
        text.push_str(tail);
    }
    text
}

fn decimal(n: f64) -> String {
    if n == 0.0 {
        "0".into()
    } else if n.abs() < 1e-6 {
        format!("{n:e}")
    } else if n.abs() >= 1e21 {
        format!("{n:e}").replace('e', "e+")
    } else {
        n.to_string()
    }
}

fn compact(n: f64) -> String {
    if n < 1000.0 {
        return decimal(n);
    }
    let scaled = n / 1000.0;
    // At exact quarter ties toFixed chooses the larger tenth.
    let s = if scaled.fract() == 0.25 {
        format!("{}.3", scaled.trunc())
    } else if scaled >= 1e21 {
        decimal(scaled)
    } else {
        format!("{scaled:.1}")
    };
    format!("{}k", s.strip_suffix(".0").unwrap_or(&s))
}

fn generated(raw: &str) -> Option<i64> {
    let raw = raw.trim_matches(ecma_whitespace);
    let stamp = raw
        .strip_suffix("UTC")
        .or_else(|| raw.strip_suffix('Z'))?
        .trim_end_matches(ecma_whitespace);
    if !stamp.is_ascii()
        || !matches!(stamp.len(), 16 | 19)
        || !matches!(stamp.as_bytes()[10], b'T' | b' ')
    {
        return None;
    }
    let value = format!(
        "{} {}{}",
        &stamp[..10],
        &stamp[11..],
        if stamp.len() == 16 { ":00" } else { "" }
    );
    let pattern = "%Y-%m-%d %H:%M:%S";
    let at = NaiveDateTime::parse_from_str(&value, pattern).ok()?;
    (at.year() >= 100 && at.nanosecond() == 0 && at.format(pattern).to_string() == value)
        .then(|| at.and_utc().timestamp_millis())
}

// Object.values enumerates integer indexes first, then names in input order.
#[derive(Deserialize)]
struct Report {
    charts: Charts,
}
#[derive(Deserialize)]
struct Charts {
    #[serde(rename = "#clones_total")]
    clones: Chart,
}
#[derive(Deserialize)]
struct Chart {
    #[serde(deserialize_with = "first_series")]
    datasets: Value,
}

fn first_series<'de, D: serde::Deserializer<'de>>(data: D) -> Result<Value, D::Error> {
    struct First;
    impl<'de> Visitor<'de> for First {
        type Value = Value;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("chart datasets")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
            let first = seq.next_element()?.unwrap_or_default();
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(first)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
            let mut selected = None;
            let mut rank = u32::MAX;
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                let index = key
                    .parse::<u32>()
                    .ok()
                    .filter(|n| n.to_string() == key)
                    .unwrap_or(u32::MAX);
                if selected.is_none() || index < rank {
                    selected = Some(value);
                    rank = index;
                }
            }
            Ok(selected.unwrap_or_default())
        }
    }
    data.deserialize_any(First)
}

fn clones(response: Reply, now: i64) -> Option<String> {
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.body();
    let raw = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
    let info = serde_json::from_str::<Value>(&raw).ok()?;
    let time = generated(info["generated_at_utc"].as_str()?)?;
    if !(-300_000..259_200_000).contains(&now.saturating_sub(time)) {
        return None;
    }
    if let Some(total) = info["clones"]["total"].as_f64() {
        return Some(count(total));
    }
    let report = serde_json::from_str::<Report>(&raw).ok()?;
    let points = report.charts.clones.datasets;
    let sum = points.as_array()?.iter().try_fold(0.0, |sum, point| {
        if point.is_null() {
            return None;
        }
        let value = &point["clones_total"];
        Some(
            sum + if value.is_null() {
                0.0
            } else {
                value.as_f64()?
            },
        )
    })?;
    sum.is_finite().then(|| count(sum))
}

pub(super) async fn read<F, E>(now: i64, fetch: impl Fn(Request<()>) -> F) -> Reply
where
    F: Future<Output = Result<Reply, E>>,
{
    let (repo, summary, people) = tokio::join!(
        fetch(repository(
            "https://api.github.com/repos/YosemiteCrew/Yosemite-Crew"
        )),
        fetch(repository(
            "https://raw.githubusercontent.com/YosemiteCrew/Yosemite-Crew/github-repo-stats/YosemiteCrew/Yosemite-Crew/latest-report/summary.json"
        )),
        fetch(repository(
            "https://api.github.com/repos/YosemiteCrew/Yosemite-Crew/contributors?per_page=100&anon=true"
        ))
    );
    let stars = decode(repo)["stargazers_count"].as_f64();
    let downloads = summary.ok().and_then(|r| clones(r, now));
    let contributors = decode(people)
        .as_array()
        .filter(|a| !a.iter().any(Value::is_null))
        .map(|a| count(a.iter().filter(|person| person["type"] != "Bot").count() as f64));
    let cache = if stars.is_some() || downloads.is_some() || contributors.is_some() {
        CACHE
    } else {
        NO_STORE
    };
    json_response(
        200,
        cache,
        json!({
            "stars":stars.map(compact),"starsFull":stars.map(count),
            "repositoryClones":downloads,"contributors":contributors
        }),
    )
}
