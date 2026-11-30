//! Compare a part with a proposed replacement before swapping it.
//!
//! An MPN that differs by one letter can still differ in flash size, a pin's
//! function or the package. The comparison sorts a pair into one of four
//! classes — identical, pin-compatible with specification differences, same
//! footprint but a different pin map, or a footprint change — and lists the
//! concrete differences, plus the follow-up work they imply (firmware memory
//! map, pin multiplexing, re-route) so that work is recorded with the swap.
use crate::auth::State;
use crate::AppState;
use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
pub struct CompareQuery {
    pub from: String,
    pub to: String,
}

fn read(state: &AppState, id: &str) -> Result<Value, String> {
    if id.is_empty() || id.contains("..") || id.contains('/') {
        return Err(format!("invalid component id: {id}"));
    }
    let path = state
        .paths
        .root
        .join("components")
        .join(format!("{id}.json"));
    let text = std::fs::read_to_string(path).map_err(|_| format!("component not found: {id}"))?;
    serde_json::from_str(&text).map_err(|_| format!("component record is invalid JSON: {id}"))
}

/// Pin number → name.
fn pin_map(record: &Value) -> BTreeMap<String, String> {
    record["symbol"]["pins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pin| {
            Some((
                pin["number"].as_str()?.to_string(),
                pin["name"].as_str().unwrap_or("").to_string(),
            ))
        })
        .collect()
}

/// Quantities written in a description or tags: "512KB", "240MHz", "3.3V",
/// "64KB RAM". Compared as tokens, they surface a memory or speed change that
/// an identical package would otherwise hide.
pub(crate) fn quantities(text: &str) -> BTreeSet<String> {
    const UNITS: [&str; 16] = [
        "kb", "mb", "gb", "kib", "mib", "mhz", "ghz", "khz", "mv", "v", "ma", "a", "mw", "w", "°c",
        "%",
    ];
    let mut found = BTreeSet::new();
    let lower = text.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let number: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let unit_start = j;
            while j < chars.len()
                && (chars[j].is_alphabetic() || chars[j] == '°' || chars[j] == '%')
            {
                j += 1;
            }
            let unit: String = chars[unit_start..j].iter().collect();
            if UNITS.contains(&unit.as_str()) {
                found.insert(format!("{number}{unit}"));
                i = j;
            }
            continue;
        }
        i += 1;
    }
    found
}

fn text_of(record: &Value) -> String {
    let tags: Vec<&str> = record["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    format!(
        "{} {}",
        record["description"].as_str().unwrap_or(""),
        tags.join(" ")
    )
}

pub(crate) fn compare(from: &Value, to: &Value) -> Value {
    let footprint = |record: &Value| record["footprint"]["name"].as_str().map(str::to_string);
    let same_footprint = footprint(from).is_some() && footprint(from) == footprint(to);
    let (pins_from, pins_to) = (pin_map(from), pin_map(to));
    let numbers: BTreeSet<&String> = pins_from.keys().chain(pins_to.keys()).collect();
    let pin_differences: Vec<Value> = numbers
        .into_iter()
        .filter(|number| pins_from.get(*number) != pins_to.get(*number))
        .map(|number| json!({ "pin": number, "from": pins_from.get(number), "to": pins_to.get(number) }))
        .collect();
    let (q_from, q_to) = (quantities(&text_of(from)), quantities(&text_of(to)));
    let spec = json!({
        "only_from": q_from.difference(&q_to).collect::<Vec<_>>(),
        "only_to": q_to.difference(&q_from).collect::<Vec<_>>(),
    });
    let spec_differs = q_from != q_to || from["description"] != to["description"];
    let same_mpn = from["mpn"].is_string() && from["mpn"] == to["mpn"];

    let class = if !same_footprint {
        "footprint_change"
    } else if !pin_differences.is_empty() {
        "pin_map_differs"
    } else if same_mpn && !spec_differs {
        "identical"
    } else {
        "pin_compatible_spec_differs"
    };

    let mut follow_up = Vec::new();
    if !same_footprint {
        follow_up.push("Footprint changes: review the land pattern and its evidence, then re-place and re-route the part".to_string());
    }
    if !pin_differences.is_empty() {
        follow_up.push(format!(
            "{} pin(s) change name or presence: re-check the schematic connections and any firmware pin multiplexing",
            pin_differences.len()
        ));
    }
    let memory = |set: &BTreeSet<String>| {
        set.iter().any(|token| {
            token.ends_with("kb")
                || token.ends_with("mb")
                || token.ends_with("kib")
                || token.ends_with("mib")
        })
    };
    let only_from: BTreeSet<_> = q_from.difference(&q_to).cloned().collect();
    let only_to: BTreeSet<_> = q_to.difference(&q_from).cloned().collect();
    if memory(&only_from) || memory(&only_to) {
        follow_up.push("Memory size differs: update the firmware linker script / device selection and flash settings".to_string());
    }
    if only_from
        .iter()
        .chain(&only_to)
        .any(|token| token.ends_with("hz"))
    {
        follow_up
            .push("Clock rating differs: check the firmware clock tree configuration".to_string());
    }
    if from["provenance"]["critical"] == true || to["provenance"]["critical"] == true {
        follow_up.push(
            "Critical part: the replacement needs its own primary-source evidence before release"
                .to_string(),
        );
    }

    json!({
        "class": class,
        "from": { "id": from["id"], "mpn": from["mpn"], "footprint": footprint(from), "pins": pins_from.len() },
        "to": { "id": to["id"], "mpn": to["mpn"], "footprint": footprint(to), "pins": pins_to.len() },
        "same_footprint": same_footprint,
        "pin_differences": pin_differences,
        "specification": spec,
        "description": { "from": from["description"], "to": to["description"] },
        "follow_up": follow_up,
    })
}

/// GET /api/v1/components/compare?from=…&to=…
pub async fn compare_parts(
    State(state): State<AppState>,
    Query(query): Query<CompareQuery>,
) -> Response {
    let pair = read(&state, &query.from).and_then(|from| Ok((from, read(&state, &query.to)?)));
    match pair {
        Ok((from, to)) => Json(compare(&from, &to)).into_response(),
        Err(error) => (StatusCode::NOT_FOUND, Json(json!({ "error": error }))).into_response(),
    }
}

