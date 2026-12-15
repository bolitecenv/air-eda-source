//! Project-context symbol and footprint editing over the canonical libraries.
//!
//! The browser is deliberately a thin input and rendering surface.  It sends
//! raw DOM pointer coordinates and an intent; this module owns canvas-to-world
//! conversion, snapping, primitive construction, hit-safe moves, bounds and
//! validation. Edits are committed through the same component and footprint
//! storage paths used by the normal library APIs.

use super::ApiError;
use crate::auth::State;
use crate::AppState;
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, fs, path::PathBuf};

const MAX_ITEMS: usize = 10_000;
/// Default silk stroke, in footprint canvas units (0.12 mm).
const SILK_WIDTH: f64 = 1.2;
const MAX_COORDINATE: f64 = 1_000_000.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.0,
            max_y: 0.0,
            width: 0.0,
            height: 0.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditorIssue {
    pub severity: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenderItem {
    pub id: String,
    /// Literal SVG tag the client renders; `kind` remains the domain type.
    pub tag: String,
    pub kind: String,
    pub attrs: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenderModel {
    /// Server-generated SVG fragment. It contains no raw client-supplied XML.
    pub svg: String,
    /// Canonical world-space SVG viewBox `[min_x, min_y, width, height]`.
    /// The browser renders this directly and never invents a second transform.
    pub view_box: [f64; 4],
    /// SVG aspect-ratio policy mirrored by the server's pointer conversion.
    pub preserve_aspect_ratio: String,
    pub items: Vec<RenderItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditorDocument {
    #[serde(default = "editor_schema")]
    pub schema: String,
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default = "default_grid")]
    pub grid: f64,
    #[serde(default)]
    pub items: Vec<Value>,
    /// Transient server-resolved selection returned to the client. It is never
    /// written into the canonical component or footprint record.
    #[serde(default)]
    pub selected_ids: Vec<String>,
    #[serde(default)]
    pub bounds: Bounds,
    #[serde(default)]
    pub validation: Vec<EditorIssue>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub render: Option<RenderModel>,
}

fn editor_schema() -> String {
    "air-eda-editor-library-v1".to_string()
}
fn default_grid() -> f64 {
    1.0
}

/// Symbols are drawn in millimetres and their pins must meet schematic wires
/// on the 100 mil grid, so the symbol grid is 2.54 mm. Footprints are in
/// canvas units (10 per mm); 1.0 is a 0.1 mm step.
fn grid_for(kind: &str) -> f64 {
    if kind == "symbols" {
        2.54
    } else {
        default_grid()
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateEditorDocument {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub grid: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct RawPointer {
    pub client_x: f64,
    pub client_y: f64,
}

/// Values copied directly from `getBoundingClientRect()`. The server combines
/// this pixel rectangle with its own render.view_box; the browser never sends
/// a coordinate transform or performs a world-space conversion.
#[derive(Debug, Deserialize)]
pub struct Viewport {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Deserialize)]
pub struct EditorCommand {
    pub action: String,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub viewport: Option<Viewport>,
    #[serde(default)]
    pub pointer: Option<RawPointer>,
    #[serde(default)]
    pub start_pointer: Option<RawPointer>,
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub item: Option<Value>,
    #[serde(default)]
    pub patch: Option<Value>,
    /// The view the browser is showing, `[min_x, min_y, width, height]` in
    /// document units. The browser owns zoom and pan, so the view stays put
    /// while items are added; the server still does every conversion from it.
    /// Absent or invalid, the document's own fitted view box is used.
    #[serde(default)]
    pub view_box: Option<[f64; 4]>,
    /// The editor's unsaved draft. When present the command is applied to it
    /// instead of the stored record and nothing is written: the editor holds
    /// edits until the user saves, and keeps its own undo history of drafts.
    #[serde(default)]
    pub document: Option<DraftDocument>,
    /// The grid the user picked, in document units. It replaces the library's
    /// default pitch for this command (snapping and click-sized defaults).
    #[serde(default)]
    pub grid: Option<f64>,
    /// `false` turns snapping off: points land where the pointer is.
    #[serde(default)]
    pub snap: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct DraftDocument {
    #[serde(default)]
    pub name: Option<String>,
    pub items: Vec<Value>,
}

#[derive(Debug, Deserialize)]
pub struct SaveEditorDocument {
    #[serde(default)]
    pub name: Option<String>,
    pub items: Vec<Value>,
    /// The revision the draft was based on. A save over a newer revision is
    /// refused rather than silently overwriting someone else's edit.
    pub base_revision: u64,
}

#[derive(Serialize)]
pub struct CommandResponse {
    pub document: EditorDocument,
    pub committed: bool,
    pub changed: bool,
    pub selection: Vec<String>,
    /// Whether this command wrote the library (never for a draft).
    pub saved: bool,
}

#[derive(Serialize)]
pub struct EditorEntry {
    pub id: String,
    pub name: String,
    pub updated_at: String,
    pub revision: u64,
    pub bounds: Bounds,
    pub issue_count: usize,
}

#[derive(Serialize)]
pub struct EditorListResponse {
    pub kind: String,
    pub entries: Vec<EditorEntry>,
}

#[derive(Debug, Deserialize, Default)]
pub struct EditorLibraryQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

fn error(status: StatusCode, message: impl Into<String>) -> ApiError {
    ApiError::new(status, message)
}

fn valid_segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn valid_footprint_ref(value: &str) -> bool {
    value.len() <= 256
        && !value.contains("..")
        && !value.contains(['/', '\\'])
        && value
            .split_once(':')
            .is_some_and(|(library, name)| !library.is_empty() && !name.is_empty())
}

fn editor_kind(kind: &str) -> Result<&str, ApiError> {
    match kind {
        "symbols" | "footprints" => Ok(kind),
        _ => Err(error(
            StatusCode::NOT_FOUND,
            "editor library kind must be symbols or footprints",
        )),
    }
}

/// The editor is a projection of the canonical global libraries, never a
/// second project-local store. Footprint refs contain `:` so their filename is
/// the same slug used by the normal footprint CRUD routes.
fn canonical_path(state: &AppState, kind: &str, id: &str) -> Result<PathBuf, ApiError> {
    editor_kind(kind)?;
    match kind {
        "symbols" if crate::routes::components::valid_component_id(id) => Ok(state
            .paths
            .root
            .join("components")
            .join(format!("{id}.json"))),
        "footprints" if valid_footprint_ref(id) => {
            let slug = crate::routes::components::footprint_file_slug(id);
            (!slug.is_empty())
                .then(|| {
                    state
                        .paths
                        .root
                        .join("footprints")
                        .join(format!("{slug}.json"))
                })
                .ok_or_else(|| error(StatusCode::BAD_REQUEST, "invalid footprint ref"))
        }
        _ => Err(error(StatusCode::BAD_REQUEST, "invalid library id")),
    }
}

fn editor_id_is_valid(kind: &str, id: &str) -> bool {
    kind == "symbols" && crate::routes::components::valid_component_id(id)
        || kind == "footprints" && valid_footprint_ref(id)
}

fn finite(value: f64) -> bool {
    value.is_finite() && value.abs() <= MAX_COORDINATE
}
fn number(item: &Value, key: &str) -> Option<f64> {
    item.get(key).and_then(Value::as_f64).filter(|v| finite(*v))
}
fn snap(value: f64, grid: f64) -> f64 {
    (value / grid).round() * grid
}

fn item_id(item: &Value) -> Option<&str> {
    item.get("id").and_then(Value::as_str)
}
fn item_kind(item: &Value) -> Option<&str> {
    item.get("kind").and_then(Value::as_str)
}

fn points(item: &Value) -> Option<Vec<(f64, f64)>> {
    item.get("points")?
        .as_array()?
        .iter()
        .map(|point| {
            let values = point.as_array()?;
            Some((values.first()?.as_f64()?, values.get(1)?.as_f64()?))
        })
        .collect()
}

fn supported_item(kind: &str) -> bool {
    matches!(
        kind,
        "rect" | "circle" | "line" | "polyline" | "pin" | "pad" | "text" | "arc"
    )
}

fn validate_item(
    item: &Value,
    kind: &str,
    ids: &mut HashSet<String>,
    issues: &mut Vec<EditorIssue>,
) {
    let id = item_id(item).unwrap_or("");
    let add = |code: &str, message: String, issues: &mut Vec<EditorIssue>| {
        issues.push(EditorIssue {
            severity: "error".to_string(),
            code: code.to_string(),
            message,
            item_id: (!id.is_empty()).then(|| id.to_string()),
        })
    };
    if !valid_segment(id) {
        add(
            "INVALID_ITEM_ID",
            "item id must be a safe slug".to_string(),
            issues,
        );
    } else if !ids.insert(id.to_string()) {
        add(
            "DUPLICATE_ITEM_ID",
            "item ids must be unique".to_string(),
            issues,
        );
    }
    let Some(shape) = item_kind(item) else {
        add("MISSING_KIND", "item requires a kind".to_string(), issues);
        return;
    };
    if !supported_item(shape) {
        add(
            "UNKNOWN_KIND",
            format!("unsupported item kind {shape:?}"),
            issues,
        );
        return;
    }
    let coords: &[&str] = match shape {
        "rect" | "pad" => &["x", "y", "width", "height"],
        "circle" => &["x", "y", "radius"],
        "line" => &["x1", "y1", "x2", "y2"],
        "arc" => &["x1", "y1", "xm", "ym", "x2", "y2"],
        "pin" | "text" => &["x", "y"],
        "polyline" => &[],
        _ => &[],
    };
    for field in coords {
        if number(item, field).is_none() {
            add(
                "INVALID_COORDINATE",
                format!("{shape}.{field} must be a finite number"),
                issues,
            );
        }
    }
    if matches!(shape, "rect" | "pad")
        && (number(item, "width").unwrap_or(0.0) <= 0.0
            || number(item, "height").unwrap_or(0.0) <= 0.0)
    {
        add(
            "INVALID_SIZE",
            format!("{shape} width and height must be positive"),
            issues,
        );
    }
    if shape == "circle" && number(item, "radius").unwrap_or(0.0) <= 0.0 {
        add(
            "INVALID_RADIUS",
            "circle radius must be positive".to_string(),
            issues,
        );
    }
    if shape == "polyline"
        && points(item)
            .filter(|p| p.len() >= 2 && p.iter().all(|(x, y)| finite(*x) && finite(*y)))
            .is_none()
    {
        add(
            "INVALID_POINTS",
            "polyline requires at least two finite [x,y] points".to_string(),
            issues,
        );
    }
    // A symbol pin is only addressable by its number. A footprint pad may be
    // unnumbered: KiCad uses that for mechanical and mounting pads, and
    // refusing it made every such footprint uneditable.
    if shape == "pin"
        && item
            .get("number")
            .and_then(Value::as_str)
            .is_none_or(|n| n.trim().is_empty())
    {
        add(
            "MISSING_NUMBER",
            format!("{shape} requires a non-empty number"),
            issues,
        );
    }
    if kind == "symbols" && shape == "pad" {
        add(
            "WRONG_LIBRARY_ITEM",
            "pads belong in a footprint library".to_string(),
            issues,
        );
    }
    if kind == "footprints" && shape == "pin" {
        add(
            "WRONG_LIBRARY_ITEM",
            "pins belong in a symbol library".to_string(),
            issues,
        );
    }
}

fn validate_document(document: &EditorDocument) -> Vec<EditorIssue> {
    let mut issues = Vec::new();
    if !editor_id_is_valid(&document.kind, &document.id) {
        issues.push(issue(
            "INVALID_DOCUMENT_ID",
            "document id must be a safe slug",
            None,
        ));
    }
    if document.name.trim().is_empty() {
        issues.push(issue(
            "MISSING_NAME",
            "document name must not be empty",
            None,
        ));
    }
    if !finite(document.grid) || document.grid <= 0.0 || document.grid > 1000.0 {
        issues.push(issue(
            "INVALID_GRID",
            "grid must be a finite positive value no larger than 1000",
            None,
        ));
    }
    if document.items.len() > MAX_ITEMS {
        issues.push(issue(
            "TOO_MANY_ITEMS",
            format!("document has more than {MAX_ITEMS} items"),
            None,
        ));
    }
    let mut ids = HashSet::new();
    for item in &document.items {
        validate_item(item, &document.kind, &mut ids, &mut issues);
    }
    // These are warnings so a new blank document is useful, while saving an
    // electrically unusable final editor document is still visible to callers.
    if document.kind == "symbols"
        && !document
            .items
            .iter()
            .any(|item| item_kind(item) == Some("pin"))
    {
        issues.push(issue("NO_PINS", "symbol has no pins", None));
    }
    if document.kind == "footprints"
        && !document
            .items
            .iter()
            .any(|item| item_kind(item) == Some("pad"))
    {
        issues.push(issue("NO_PADS", "footprint has no pads", None));
    }
    issues
}

fn issue(code: &str, message: impl Into<String>, item_id: Option<String>) -> EditorIssue {
    EditorIssue {
        severity: "error".into(),
        code: code.into(),
        message: message.into(),
        item_id,
    }
}
fn item_bounds(item: &Value) -> Option<Bounds> {
    let (min_x, min_y, max_x, max_y) = match item_kind(item)? {
        "rect" | "pad" => {
            let (x, y, w, h) = (
                number(item, "x")?,
                number(item, "y")?,
                number(item, "width")?,
                number(item, "height")?,
            );
            (x, y, x + w, y + h)
        }
        "circle" => {
            let (x, y, r) = (
                number(item, "x")?,
                number(item, "y")?,
                number(item, "radius")?,
            );
            (x - r, y - r, x + r, y + r)
        }
        "line" => {
            let (x1, y1, x2, y2) = (
                number(item, "x1")?,
                number(item, "y1")?,
                number(item, "x2")?,
                number(item, "y2")?,
            );
            (x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2))
        }
        "arc" => {
            let (x1, y1, xm, ym, x2, y2) = (
                number(item, "x1")?,
                number(item, "y1")?,
                number(item, "xm")?,
                number(item, "ym")?,
                number(item, "x2")?,
                number(item, "y2")?,
            );
            (
                x1.min(xm).min(x2),
                y1.min(ym).min(y2),
                x1.max(xm).max(x2),
                y1.max(ym).max(y2),
            )
        }
        "polyline" => {
            let p = points(item)?;
            let xs: Vec<_> = p.iter().map(|p| p.0).collect();
            let ys: Vec<_> = p.iter().map(|p| p.1).collect();
            (
                *xs.iter().min_by(|a, b| a.total_cmp(b))?,
                *ys.iter().min_by(|a, b| a.total_cmp(b))?,
                *xs.iter().max_by(|a, b| a.total_cmp(b))?,
                *ys.iter().max_by(|a, b| a.total_cmp(b))?,
            )
        }
        "pin" => {
            let (x, y) = (number(item, "x")?, number(item, "y")?);
            let length = number(item, "length").unwrap_or(0.0);
            let angle = number(item, "angle").unwrap_or(0.0).to_radians();
            let ex = x + length * angle.cos();
            let ey = y + length * angle.sin();
            (x.min(ex), y.min(ey), x.max(ex), y.max(ey))
        }
        "text" => {
            let (x, y) = (number(item, "x")?, number(item, "y")?);
            (x, y, x, y)
        }
        _ => return None,
    };
    Some(Bounds {
        min_x,
        min_y,
        max_x,
        max_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

fn bounds(items: &[Value]) -> Bounds {
    let mut value: Option<Bounds> = None;
    for bound in items.iter().filter_map(item_bounds) {
        value = Some(match value {
            None => bound,
            Some(old) => Bounds {
                min_x: old.min_x.min(bound.min_x),
                min_y: old.min_y.min(bound.min_y),
                max_x: old.max_x.max(bound.max_x),
                max_y: old.max_y.max(bound.max_y),
                width: 0.0,
                height: 0.0,
            },
        });
    }
    value
        .map(|mut b| {
            b.width = b.max_x - b.min_x;
            b.height = b.max_y - b.min_y;
            b
        })
        .unwrap_or_default()
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn fmt(n: f64) -> String {
    if n == -0.0 {
        "0".to_string()
    } else {
        n.to_string()
    }
}

fn render(document: &EditorDocument) -> RenderModel {
    let mut items = Vec::new();
    let mut svg = String::from("<g class=\"air-eda-editor-library\">");
    for item in &document.items {
        let Some(id) = item_id(item) else { continue };
        let Some(kind) = item_kind(item) else {
            continue;
        };
        let mut attrs = match kind {
            "rect" | "pad" => {
                json!({"x":number(item,"x"),"y":number(item,"y"),"width":number(item,"width"),"height":number(item,"height")})
            }
            "circle" => {
                json!({"cx":number(item,"x"),"cy":number(item,"y"),"r":number(item,"radius")})
            }
            "line" => {
                json!({"x1":number(item,"x1"),"y1":number(item,"y1"),"x2":number(item,"x2"),"y2":number(item,"y2")})
            }
            "arc" => {
                json!({"d": format!("M {} {} Q {} {} {} {}", fmt(number(item,"x1").unwrap_or(0.0)), fmt(number(item,"y1").unwrap_or(0.0)), fmt(number(item,"xm").unwrap_or(0.0)), fmt(number(item,"ym").unwrap_or(0.0)), fmt(number(item,"x2").unwrap_or(0.0)), fmt(number(item,"y2").unwrap_or(0.0)))})
            }
            "polyline" => {
                json!({"points": points(item).unwrap_or_default().iter().map(|(x,y)| format!("{},{}",fmt(*x),fmt(*y))).collect::<Vec<_>>().join(" ")})
            }
            "pin" => {
                let x = number(item, "x").unwrap_or(0.0);
                let y = number(item, "y").unwrap_or(0.0);
                let length = number(item, "length").unwrap_or(0.0);
                let angle = number(item, "angle").unwrap_or(0.0).to_radians();
                json!({"x1":x,"y1":y,"x2":x+length*angle.cos(),"y2":y+length*angle.sin(),"data-number":item.get("number").cloned().unwrap_or(Value::Null)})
            }
            "text" => json!({"x":number(item,"x"),"y":number(item,"y")}),
            _ => continue,
        };
        if let Some(attrs) = attrs.as_object_mut() {
            attrs.insert("data-id".into(), Value::String(id.to_string()));
            attrs.insert("data-kind".into(), Value::String(kind.to_string()));
            attrs.insert(
                "data-selected".into(),
                Value::Bool(document.selected_ids.iter().any(|selected| selected == id)),
            );
        }
        let tag = match kind {
            "rect" | "pad" => "rect",
            "circle" => "circle",
            "line" | "pin" => "line",
            "arc" => "path",
            "polyline" => "polyline",
            "text" => "text",
            _ => continue,
        };
        let fragment = match kind {
            "rect" | "pad" => format!(
                "<rect data-id=\"{}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>",
                escape_xml(id),
                fmt(number(item, "x").unwrap_or(0.0)),
                fmt(number(item, "y").unwrap_or(0.0)),
                fmt(number(item, "width").unwrap_or(0.0)),
                fmt(number(item, "height").unwrap_or(0.0))
            ),
            "circle" => format!(
                "<circle data-id=\"{}\" cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                escape_xml(id),
                fmt(number(item, "x").unwrap_or(0.0)),
                fmt(number(item, "y").unwrap_or(0.0)),
                fmt(number(item, "radius").unwrap_or(0.0))
            ),
            "line" => format!(
                "<line data-id=\"{}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>",
                escape_xml(id),
                fmt(number(item, "x1").unwrap_or(0.0)),
                fmt(number(item, "y1").unwrap_or(0.0)),
                fmt(number(item, "x2").unwrap_or(0.0)),
                fmt(number(item, "y2").unwrap_or(0.0))
            ),
            "arc" => format!(
                "<path data-id=\"{}\" d=\"M {} {} Q {} {} {} {}\" fill=\"none\"/>",
                escape_xml(id),
                fmt(number(item, "x1").unwrap_or(0.0)),
                fmt(number(item, "y1").unwrap_or(0.0)),
                fmt(number(item, "xm").unwrap_or(0.0)),
                fmt(number(item, "ym").unwrap_or(0.0)),
                fmt(number(item, "x2").unwrap_or(0.0)),
                fmt(number(item, "y2").unwrap_or(0.0))
            ),
            "polyline" => {
                let value = points(item)
                    .unwrap_or_default()
                    .iter()
                    .map(|(x, y)| format!("{},{}", fmt(*x), fmt(*y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(
                    "<polyline data-id=\"{}\" points=\"{}\" fill=\"none\"/>",
                    escape_xml(id),
                    value
                )
            }
            "pin" => {
                let x = number(item, "x").unwrap_or(0.0);
                let y = number(item, "y").unwrap_or(0.0);
                let l = number(item, "length").unwrap_or(0.0);
                let a = number(item, "angle").unwrap_or(0.0).to_radians();
                format!(
                    "<line data-id=\"{}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>",
                    escape_xml(id),
                    fmt(x),
                    fmt(y),
                    fmt(x + l * a.cos()),
                    fmt(y + l * a.sin())
                )
            }
            "text" => format!(
                "<text data-id=\"{}\" x=\"{}\" y=\"{}\">{}</text>",
                escape_xml(id),
                fmt(number(item, "x").unwrap_or(0.0)),
                fmt(number(item, "y").unwrap_or(0.0)),
                escape_xml(item.get("text").and_then(Value::as_str).unwrap_or(""))
            ),
            _ => String::new(),
        };
        svg.push_str(&fragment);
        if kind == "pad" {
            if let Some(o) = attrs.as_object_mut() {
                let w = number(item, "width").unwrap_or(0.0);
                let h = number(item, "height").unwrap_or(0.0);
                let radius = match item.get("shape").and_then(Value::as_str) {
                    Some("circle") | Some("oval") => w.min(h) / 2.0,
                    Some("roundrect") => {
                        w.min(h) * number(item, "roundrect_rratio").unwrap_or(0.25)
                    }
                    _ => 0.0,
                };
                if radius > 0.0 {
                    o.insert("rx".into(), json!(radius));
                    o.insert("ry".into(), json!(radius));
                }
            }
        }
        items.push(RenderItem {
            id: id.to_string(),
            tag: tag.to_string(),
            kind: kind.to_string(),
            attrs,
            text: (kind == "text").then(|| {
                item.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            }),
        });
        items.extend(annotations(item, id, kind));
    }
    svg.push_str("</g>");
    let padding = document.grid.max(1.0) * 4.0;
    RenderModel {
        svg,
        view_box: [
            document.bounds.min_x - padding,
            document.bounds.min_y - padding,
            (document.bounds.width + padding * 2.0).max(1.0),
            (document.bounds.height + padding * 2.0).max(1.0),
        ],
        preserve_aspect_ratio: "xMidYMid meet".to_string(),
        items,
    }
}

/// What a reader needs to see beside an item but never edits directly: a
/// pin's number, name and connection end; a pad's number and drill. They are
/// separate render items (`*-label`, `*-end`, `*-hole`) so picking and
/// selection still resolve to the item itself.
fn annotations(item: &Value, id: &str, kind: &str) -> Vec<RenderItem> {
    let decoration =
        |suffix: &str, tag: &str, kind: &str, attrs: Value, text: Option<String>| RenderItem {
            id: format!("{id}~{suffix}"),
            tag: tag.into(),
            kind: kind.into(),
            attrs,
            text,
        };
    let text_of = |key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let mut out = Vec::new();
    match kind {
        "pin" => {
            let (Some(x), Some(y)) = (number(item, "x"), number(item, "y")) else {
                return out;
            };
            let length = number(item, "length").unwrap_or(0.0);
            let angle = number(item, "angle").unwrap_or(0.0).to_radians();
            let (ux, uy) = (angle.cos(), angle.sin());
            let (ex, ey) = (x + length * ux, y + length * uy);
            // The outer end is where a wire connects.
            out.push(decoration(
                "end",
                "circle",
                "pin-end",
                json!({"cx": x, "cy": y, "r": 0.35}),
                None,
            ));
            if let Some(number) = text_of("number") {
                // Above a horizontal pin, left of a vertical one, whichever
                // way the pin points.
                let (nx, ny) = (-0.5 * uy.abs(), -0.5 * ux.abs());
                out.push(decoration(
                    "number",
                    "text",
                    "pin-number",
                    json!({"x": (x + ex) / 2.0 + nx, "y": (y + ey) / 2.0 + ny, "font-size": 1.0, "text-anchor": "middle"}),
                    Some(number),
                ));
            }
            if let Some(name) = text_of("name").filter(|n| n != "~") {
                let anchor = if ux > 0.5 {
                    "start"
                } else if ux < -0.5 {
                    "end"
                } else {
                    "middle"
                };
                out.push(decoration(
                    "name",
                    "text",
                    "pin-name",
                    json!({"x": ex + ux * 0.6, "y": ey + uy * 0.9, "font-size": 1.27, "text-anchor": anchor, "dominant-baseline": "middle"}),
                    Some(name),
                ));
            }
        }
        "pad" => {
            let (Some(x), Some(y), Some(w), Some(h)) = (
                number(item, "x"),
                number(item, "y"),
                number(item, "width"),
                number(item, "height"),
            ) else {
                return out;
            };
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let drill = number(item, "hole_diameter").unwrap_or(0.0);
            if drill > 0.0 {
                out.push(decoration(
                    "hole",
                    "circle",
                    "pad-hole",
                    json!({"cx": cx, "cy": cy, "r": drill / 2.0}),
                    None,
                ));
            }
            if let Some(number) = text_of("number") {
                out.push(decoration(
                    "number",
                    "text",
                    "pad-number",
                    json!({"x": cx, "y": cy, "font-size": (w.min(h) * 0.5).clamp(1.5, 12.0), "text-anchor": "middle", "dominant-baseline": "central"}),
                    Some(number),
                ));
            }
        }
        _ => {}
    }
    out
}

fn finalize(mut document: EditorDocument) -> EditorDocument {
    document.bounds = bounds(&document.items);
    document.validation = validate_document(&document);
    document.render = Some(render(&document));
    document
}

fn identified(mut value: Value, id: String, kind: Option<&str>) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert("id".into(), Value::String(id));
        if let Some(kind) = kind {
            object.insert("kind".into(), Value::String(kind.into()));
        }
    }
    value
}

/// Project one canonical component / footprint into the editor's small common
/// item vocabulary. IDs are only an editor transport identity; persistence
/// removes them again and writes the original schema fields back unchanged.
fn project_record(kind: &str, id: &str, record: &Value) -> Result<EditorDocument, ApiError> {
    let (name, items, revision, updated_at) = if kind == "symbols" {
        let symbol = record
            .get("symbol")
            .and_then(Value::as_object)
            .ok_or_else(|| error(StatusCode::CONFLICT, "component has no symbol"))?;
        let first_unit = symbol
            .get("units")
            .and_then(Value::as_array)
            .and_then(|units| units.first())
            .and_then(Value::as_object);
        let source_array = |key: &str| {
            symbol
                .get(key)
                .and_then(Value::as_array)
                .filter(|values| !values.is_empty())
                .or_else(|| {
                    first_unit
                        .and_then(|unit| unit.get(key))
                        .and_then(Value::as_array)
                })
        };
        let mut items = Vec::new();
        for (index, primitive) in source_array("primitives").into_iter().flatten().enumerate() {
            let mut primitive = primitive.clone();
            if let Some(object) = primitive.as_object_mut() {
                if object.get("kind").and_then(Value::as_str) == Some("rectangle") {
                    let x1 = object.get("x1").and_then(Value::as_f64).unwrap_or(0.0);
                    let y1 = object.get("y1").and_then(Value::as_f64).unwrap_or(0.0);
                    let x2 = object.get("x2").and_then(Value::as_f64).unwrap_or(x1);
                    let y2 = object.get("y2").and_then(Value::as_f64).unwrap_or(y1);
                    object.insert("kind".into(), Value::String("rect".into()));
                    object.insert("source_kind".into(), Value::String("rectangle".into()));
                    object.insert("x".into(), json!(tidy(x1.min(x2))));
                    object.insert("y".into(), json!(tidy(y1.min(y2))));
                    object.insert("width".into(), json!(tidy((x2 - x1).abs())));
                    object.insert("height".into(), json!(tidy((y2 - y1).abs())));
                    object.remove("x1");
                    object.remove("y1");
                    object.remove("x2");
                    object.remove("y2");
                }
                if object.get("kind").and_then(Value::as_str) == Some("circle") {
                    let cx = object.remove("cx").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let cy = object.remove("cy").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let radius = object.remove("r").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    object.insert("source_kind".into(), Value::String("circle".into()));
                    object.insert("x".into(), json!(cx));
                    object.insert("y".into(), json!(cy));
                    object.insert("radius".into(), json!(radius));
                }
            }
            items.push(identified(primitive, format!("primitive-{index}"), None));
        }
        for (index, pin) in source_array("pins").into_iter().flatten().enumerate() {
            items.push(identified(pin.clone(), format!("pin-{index}"), Some("pin")));
        }
        (
            record
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            items,
            record.get("version").and_then(Value::as_u64).unwrap_or(1),
            record
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        )
    } else {
        let mut items = Vec::new();
        for (index, pad) in record
            .get("pads")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let mut item = pad.clone();
            if let Some(object) = item.as_object_mut() {
                object.insert("id".into(), Value::String(format!("pad-{index}")));
                object.insert("kind".into(), Value::String("pad".into()));
                if let Some(pin) = object.get("pin").cloned() {
                    object.insert("number".into(), pin);
                }
            }
            items.push(item);
        }
        // Silk strokes are the footprint's drawing: each is an open or closed
        // polyline on a side. They load as polylines so the drawing tools can
        // edit them and save puts them back.
        for (index, stroke) in record
            .get("silk")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let mut item = stroke.clone();
            if let Some(object) = item.as_object_mut() {
                object.insert("id".into(), Value::String(format!("silk-{index}")));
                object.insert("kind".into(), Value::String("polyline".into()));
                object.entry("side").or_insert(json!("front"));
                object.entry("width").or_insert(json!(SILK_WIDTH));
            }
            items.push(item);
        }
        (
            record
                .get("name")
                .or_else(|| record.get("ref"))
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            items,
            record
                .get("editor_revision")
                .and_then(Value::as_u64)
                .unwrap_or(1),
            record
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        )
    };
    Ok(finalize(EditorDocument {
        schema: editor_schema(),
        id: id.to_string(),
        name,
        kind: kind.to_string(),
        grid: grid_for(kind),
        items,
        selected_ids: vec![],
        bounds: Bounds::default(),
        validation: vec![],
        revision,
        updated_at,
        render: None,
    }))
}

fn load(state: &AppState, kind: &str, id: &str) -> Result<EditorDocument, ApiError> {
    let path = canonical_path(state, kind, id)?;
    let raw = fs::read_to_string(path)
        .map_err(|_| error(StatusCode::NOT_FOUND, "library record not found"))?;
    let record = serde_json::from_str(&raw).map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "library record is malformed",
        )
    })?;
    project_record(kind, id, &record)
}

fn symbol_storage_items(items: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let mut primitives = Vec::new();
    let mut pins = Vec::new();
    for item in items {
        let mut value = item.clone();
        let Some(object) = value.as_object_mut() else {
            continue;
        };
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let source_kind = object.remove("source_kind");
        object.remove("id");
        object.remove("kind");
        let storage_kind = source_kind
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or(if kind == "rect" {
                "rectangle"
            } else {
                kind.as_str()
            })
            .to_string();
        if storage_kind == "rectangle" {
            let x = object.remove("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y = object.remove("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let width = object
                .remove("width")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let height = object
                .remove("height")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            object.insert("x1".into(), json!(tidy(x)));
            object.insert("y1".into(), json!(tidy(y)));
            object.insert("x2".into(), json!(tidy(x + width)));
            object.insert("y2".into(), json!(tidy(y + height)));
        }
        if storage_kind == "circle" {
            let x = object.remove("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y = object.remove("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let radius = object
                .remove("radius")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            object.insert("cx".into(), json!(x));
            object.insert("cy".into(), json!(y));
            object.insert("r".into(), json!(radius));
        }
        if kind == "pin" {
            pins.push(value);
        } else {
            object.insert("kind".into(), Value::String(storage_kind));
            primitives.push(value);
        }
    }
    (primitives, pins)
}

/// Editing the whole-symbol drawing must never overwrite a unit with all pins.
/// Unit geometry remains independent; electrical names/types follow physical pins.
fn update_symbol_storage(
    symbol: &mut serde_json::Map<String, Value>,
    items: &[Value],
) -> Result<(), String> {
    let (primitives, pins) = symbol_storage_items(items);
    let multi = symbol
        .get("units")
        .and_then(Value::as_array)
        .is_some_and(|u| u.len() > 1);
    if multi {
        let before: std::collections::BTreeSet<_> = symbol
            .get("pins")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p["number"].as_str())
            .collect();
        let after: std::collections::BTreeSet<_> =
            pins.iter().filter_map(|p| p["number"].as_str()).collect();
        if before != after {
            return Err("分割シンボルのピン追加・削除にはユニット定義の更新が必要です。回路図の「ユニット分割」で全ピンの所属を設定してください".into());
        }
    }
    if let Some(units) = symbol.get_mut("units").and_then(Value::as_array_mut) {
        if multi {
            for unit in units {
                for pin in unit
                    .get_mut("pins")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    if let Some(source) = pins.iter().find(|p| p["number"] == pin["number"]) {
                        if let Some(name) = source.get("name") {
                            pin["name"] = name.clone();
                        }
                        if let Some(value) = source.get("pin_type").or_else(|| source.get("type")) {
                            if let Some(object) = pin.as_object_mut() {
                                object.remove("type");
                                object.insert("pin_type".into(), value.clone());
                            }
                        }
                    }
                }
            }
        } else if let Some(unit) = units.first_mut() {
            unit["primitives"] = json!(primitives);
            unit["pins"] = json!(pins);
        }
    }
    symbol.insert("primitives".into(), json!(primitives));
    symbol.insert("pins".into(), json!(pins));
    Ok(())
}

async fn save(state: &AppState, document: &EditorDocument) -> Result<(), ApiError> {
    let path = canonical_path(state, &document.kind, &document.id)?;
    let raw = fs::read_to_string(&path)
        .map_err(|_| error(StatusCode::NOT_FOUND, "library record not found"))?;
    let mut record: Value = serde_json::from_str(&raw).map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "library record is malformed",
        )
    })?;
    let root = record.as_object_mut().ok_or_else(|| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "library record is not an object",
        )
    })?;
    if document.kind == "symbols" {
        root.insert("name".into(), Value::String(document.name.clone()));
        root.insert("updated_at".into(), Value::String(time_stamp()));
        root.insert("version".into(), json!(document.revision));
        let symbol = root
            .entry("symbol")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| error(StatusCode::CONFLICT, "component symbol is not an object"))?;
        update_symbol_storage(symbol, &document.items)
            .map_err(|message| error(StatusCode::CONFLICT, message))?;
        crate::routes::components::store_component(state, &document.id, &record).await
    } else {
        root.insert("name".into(), Value::String(document.name.clone()));
        root.insert("ref".into(), Value::String(document.id.clone()));
        root.insert("editor_revision".into(), json!(document.revision));
        root.insert("updated_at".into(), Value::String(time_stamp()));
        let mut pads = Vec::new();
        for item in &document.items {
            if item_kind(item) != Some("pad") {
                continue;
            }
            let mut pad = item.clone();
            if let Some(object) = pad.as_object_mut() {
                object.remove("id");
                object.remove("kind");
                if let Some(number) = object.remove("number") {
                    object.insert("pin".into(), number);
                }
            }
            pads.push(pad);
        }
        root.insert("pads".into(), Value::Array(pads));
        let silk: Vec<Value> = document
            .items
            .iter()
            .filter(|item| item_kind(item) == Some("polyline"))
            .map(|item| {
                json!({
                    "points": item.get("points").cloned().unwrap_or(json!([])),
                    "side": item.get("side").cloned().unwrap_or(json!("front")),
                    "width": item.get("width").cloned().unwrap_or(json!(SILK_WIDTH)),
                })
            })
            .collect();
        root.insert("silk".into(), Value::Array(silk));
        crate::routes::components::store_footprint(state, &document.id, &record).await
    }
}

fn time_stamp() -> String {
    format!(
        "epoch-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    )
}
fn world(
    pointer: &RawPointer,
    viewport: &Viewport,
    view_box: [f64; 4],
    grid: f64,
) -> Result<(f64, f64), ApiError> {
    if ![
        viewport.left,
        viewport.top,
        viewport.width,
        viewport.height,
        view_box[0],
        view_box[1],
        view_box[2],
        view_box[3],
        pointer.client_x,
        pointer.client_y,
    ]
    .into_iter()
    .all(finite)
        || viewport.width <= 0.0
        || viewport.height <= 0.0
        || view_box[2] <= 0.0
        || view_box[3] <= 0.0
    {
        return Err(error(StatusCode::UNPROCESSABLE_ENTITY,"viewport, render viewBox, and raw client pointer coordinates must be finite and positive"));
    }
    let local_x = pointer.client_x - viewport.left;
    let local_y = pointer.client_y - viewport.top;
    if local_x < 0.0 || local_y < 0.0 || local_x > viewport.width || local_y > viewport.height {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointer is outside the supplied canvas bounds",
        ));
    }
    // Match SVG's `xMidYMid meet` transform exactly. The browser reports only
    // its raw CSS-pixel rectangle; aspect scale and letterbox offsets stay in
    // Rust with the rest of the editor geometry.
    let scale = (viewport.width / view_box[2]).min(viewport.height / view_box[3]);
    let rendered_width = view_box[2] * scale;
    let rendered_height = view_box[3] * scale;
    let inset_x = (viewport.width - rendered_width) / 2.0;
    let inset_y = (viewport.height - rendered_height) / 2.0;
    if local_x < inset_x
        || local_x > inset_x + rendered_width
        || local_y < inset_y
        || local_y > inset_y + rendered_height
    {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointer is outside the rendered editor viewBox",
        ));
    }
    Ok((
        snap(view_box[0] + (local_x - inset_x) / scale, grid),
        snap(view_box[1] + (local_y - inset_y) / scale, grid),
    ))
}

/// The unsnapped point under the pointer and the document units per CSS
/// pixel. Picking uses this: snapping first moves the point up to half a grid
/// step away from what the user pointed at.
fn world_raw(
    pointer: &RawPointer,
    viewport: &Viewport,
    view_box: [f64; 4],
) -> Result<(f64, f64, f64), ApiError> {
    // `world` with a unit grid validates and maps; recompute without snapping.
    world(pointer, viewport, view_box, 1.0)?;
    let scale = (viewport.width / view_box[2]).min(viewport.height / view_box[3]);
    let inset_x = (viewport.width - view_box[2] * scale) / 2.0;
    let inset_y = (viewport.height - view_box[3] * scale) / 2.0;
    Ok((
        view_box[0] + (pointer.client_x - viewport.left - inset_x) / scale,
        view_box[1] + (pointer.client_y - viewport.top - inset_y) / scale,
        1.0 / scale,
    ))
}

/// The pitch points snap to: the document's grid, or effectively none when
/// the user turned snapping off.
fn snap_pitch(command: &EditorCommand, document: &EditorDocument) -> f64 {
    if command.snap == Some(false) {
        1e-6
    } else {
        document.grid
    }
}

fn command_view_box(command: &EditorCommand, document: &EditorDocument) -> [f64; 4] {
    command
        .view_box
        .filter(|v| v.iter().all(|n| finite(*n)) && v[2] > 0.0 && v[3] > 0.0)
        .unwrap_or_else(|| document_view_box(document))
}

fn require_viewport(command: &EditorCommand) -> Result<&Viewport, ApiError> {
    command.viewport.as_ref().ok_or_else(|| {
        error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "command requires viewport from getBoundingClientRect",
        )
    })
}

/// The item a click means: inside an item beats near one, and among items the
/// pointer is inside, the smallest wins (a pin over the body it sits on).
fn pick(
    document: &EditorDocument,
    command: &EditorCommand,
    view_box: [f64; 4],
    at: &RawPointer,
) -> Result<Vec<String>, ApiError> {
    let (x, y, units_per_px) = world_raw(at, require_viewport(command)?, view_box)?;
    Ok(hit_test(document, x, y, units_per_px * 6.0))
}

fn document_view_box(document: &EditorDocument) -> [f64; 4] {
    document
        .render
        .as_ref()
        .map(|model| model.view_box)
        .unwrap_or([0.0, 0.0, 1.0, 1.0])
}

fn pointer(command: &EditorCommand, document: &EditorDocument) -> Result<(f64, f64), ApiError> {
    world(
        command.pointer.as_ref().ok_or_else(|| {
            error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "command requires pointer.client_x/client_y",
            )
        })?,
        require_viewport(command)?,
        command_view_box(command, document),
        snap_pitch(command, document),
    )
}

fn generated_id(document: &EditorDocument, kind: &str) -> String {
    let ids: HashSet<_> = document.items.iter().filter_map(item_id).collect();
    (1..)
        .map(|n| format!("{kind}-{n}"))
        .find(|id| !ids.contains(id.as_str()))
        .unwrap_or_else(|| format!("{kind}-overflow"))
}
/// Grid arithmetic in f64 leaves tails like 7.619999999999997; nothing in a
/// library is finer than a micrometre, so stored coordinates are rounded.
fn tidy(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

fn put_number(object: &mut Map<String, Value>, key: &str, value: f64) {
    object.insert(key.into(), json!(tidy(value)));
}

fn make_item(
    document: &EditorDocument,
    requested: Value,
    x: f64,
    y: f64,
) -> Result<Value, ApiError> {
    let mut object = requested.as_object().cloned().ok_or_else(|| {
        error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "add.item must be an object",
        )
    })?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "add.item.kind is required",
            )
        })?
        .to_string();
    if !supported_item(&kind) {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported item kind",
        ));
    }
    let id = object.get("id").and_then(Value::as_str).unwrap_or("");
    object.insert(
        "id".into(),
        json!(if id.is_empty() {
            generated_id(document, &kind)
        } else {
            id.to_string()
        }),
    );
    match kind.as_str() {
        "rect" | "pad" => {
            put_number(&mut object, "x", x);
            put_number(&mut object, "y", y);
            object.entry("width").or_insert(json!(10.0));
            object.entry("height").or_insert(json!(10.0));
            if kind == "pad" {
                object
                    .entry("number")
                    .or_insert(json!(next_number(document, "pad")));
                object.entry("shape").or_insert(json!("rect"));
                object.entry("plated_through").or_insert(json!(false));
            }
        }
        "circle" => {
            put_number(&mut object, "x", x);
            put_number(&mut object, "y", y);
            object.entry("radius").or_insert(json!(5.0));
        }
        "line" => {
            put_number(&mut object, "x1", x);
            put_number(&mut object, "y1", y);
            object.entry("x2").or_insert(json!(x + 10.0));
            object.entry("y2").or_insert(json!(y));
        }
        "polyline" => {
            object
                .entry("points")
                .or_insert(json!([[x, y], [x + 10.0, y]]));
        }
        "pin" => {
            put_number(&mut object, "x", x);
            put_number(&mut object, "y", y);
            object
                .entry("length")
                .or_insert(json!(if document.kind == "symbols" {
                    2.54
                } else {
                    10.0
                }));
            object.entry("angle").or_insert(json!(0.0));
            object
                .entry("number")
                .or_insert(json!(next_number(document, "pin")));
            object.entry("name").or_insert(json!(""));
            object.entry("type").or_insert(json!("passive"));
        }
        "text" => {
            put_number(&mut object, "x", x);
            put_number(&mut object, "y", y);
            object.entry("text").or_insert(json!("Text"));
        }
        _ => {}
    }
    Ok(Value::Object(object))
}

/// A footprint's drawing is silk polylines, so the rectangle and circle tools
/// make closed polylines there (a circle as 48 segments).
fn as_silk(item: Value, document: &EditorDocument) -> Value {
    let Some(kind) = item_kind(&item).map(str::to_string) else {
        return item;
    };
    let ring: Vec<(f64, f64)> = match kind.as_str() {
        "rect" => {
            let (Some(x), Some(y), Some(w), Some(h)) = (
                number(&item, "x"),
                number(&item, "y"),
                number(&item, "width"),
                number(&item, "height"),
            ) else {
                return item;
            };
            vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
        }
        "circle" => {
            let (Some(cx), Some(cy), Some(r)) = (
                number(&item, "x"),
                number(&item, "y"),
                number(&item, "radius"),
            ) else {
                return item;
            };
            (0..=48)
                .map(|i| {
                    let a = std::f64::consts::TAU * f64::from(i) / 48.0;
                    (cx + r * a.cos(), cy + r * a.sin())
                })
                .collect()
        }
        "polyline" => {
            let mut item = item;
            if let Some(o) = item.as_object_mut() {
                o.entry("side").or_insert(json!("front"));
                o.entry("width").or_insert(json!(SILK_WIDTH));
            }
            return item;
        }
        _ => return item,
    };
    // The tool's stroke and side travel as `stroke_width` / `side` (a
    // rectangle's own `width` is its size).
    json!({
        "id": generated_id(document, "silk"),
        "kind": "polyline",
        "side": item.get("side").cloned().unwrap_or(json!("front")),
        "width": item.get("stroke_width").cloned().unwrap_or(json!(SILK_WIDTH)),
        "points": ring.iter().map(|(x, y)| [tidy(*x), tidy(*y)]).collect::<Vec<_>>(),
    })
}

/// A quarter turn. A pin turns about its connection point (KiCad's R while
/// placing); everything else turns about the centre of its bounds.
fn rotate_item(item: &mut Value) {
    let Some(bounds) = item_bounds(item) else {
        return;
    };
    let (cx, cy) = (
        bounds.min_x + bounds.width / 2.0,
        bounds.min_y + bounds.height / 2.0,
    );
    let turn = |x: f64, y: f64| (tidy(cx - (y - cy)), tidy(cy + (x - cx)));
    let kind = item_kind(item).unwrap_or("").to_string();
    let Some(o) = item.as_object_mut() else {
        return;
    };
    match kind.as_str() {
        "pin" => {
            let angle = o.get("angle").and_then(Value::as_f64).unwrap_or(0.0);
            o.insert("angle".into(), json!((angle + 90.0).rem_euclid(360.0)));
        }
        "rect" | "pad" => {
            let (w, h) = (bounds.width, bounds.height);
            put_number(o, "x", cx - h / 2.0);
            put_number(o, "y", cy - w / 2.0);
            put_number(o, "width", h);
            put_number(o, "height", w);
        }
        "line" => {
            for (kx, ky) in [("x1", "y1"), ("x2", "y2")] {
                if let (Some(x), Some(y)) = (
                    o.get(kx).and_then(Value::as_f64),
                    o.get(ky).and_then(Value::as_f64),
                ) {
                    let (nx, ny) = turn(x, y);
                    o.insert(kx.into(), json!(nx));
                    o.insert(ky.into(), json!(ny));
                }
            }
        }
        "arc" => {
            for (kx, ky) in [("x1", "y1"), ("xm", "ym"), ("x2", "y2")] {
                if let (Some(x), Some(y)) = (
                    o.get(kx).and_then(Value::as_f64),
                    o.get(ky).and_then(Value::as_f64),
                ) {
                    let (nx, ny) = turn(x, y);
                    o.insert(kx.into(), json!(nx));
                    o.insert(ky.into(), json!(ny));
                }
            }
        }
        "polyline" => {
            if let Some(list) = o.get_mut("points").and_then(Value::as_array_mut) {
                for point in list {
                    if let (Some(x), Some(y)) = (
                        point.get(0).and_then(Value::as_f64),
                        point.get(1).and_then(Value::as_f64),
                    ) {
                        let (nx, ny) = turn(x, y);
                        *point = json!([nx, ny]);
                    }
                }
            }
        }
        _ => {}
    }
}

fn move_item(item: &mut Value, dx: f64, dy: f64) {
    let Some(object) = item.as_object_mut() else {
        return;
    };
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let keys = match kind.as_str() {
        "line" => &[("x1", dx), ("y1", dy), ("x2", dx), ("y2", dy)][..],
        "arc" => &[
            ("x1", dx),
            ("y1", dy),
            ("xm", dx),
            ("ym", dy),
            ("x2", dx),
            ("y2", dy),
        ][..],
        _ => &[("x", dx), ("y", dy)][..],
    };
    for (key, change) in keys {
        if let Some(n) = object.get(*key).and_then(Value::as_f64) {
            object.insert((*key).into(), json!(tidy(n + change)));
        }
    }
    if kind == "polyline" {
        if let Some(points) = object.get_mut("points").and_then(Value::as_array_mut) {
            for point in points {
                if let Some(pair) = point.as_array_mut() {
                    if let Some(n) = pair.first().and_then(Value::as_f64) {
                        pair[0] = json!(tidy(n + dx))
                    }
                    if let Some(n) = pair.get(1).and_then(Value::as_f64) {
                        pair[1] = json!(tidy(n + dy))
                    }
                }
            }
        }
    }
}

fn hit_test(document: &EditorDocument, x: f64, y: f64, tolerance: f64) -> Vec<String> {
    let mut best: Option<(f64, f64, usize, String)> = None;
    for (order, item) in document.items.iter().enumerate() {
        let (Some(id), Some(b)) = (item_id(item), item_bounds(item)) else {
            continue;
        };
        let dx = (b.min_x - x).max(0.0).max(x - b.max_x);
        let dy = (b.min_y - y).max(0.0).max(y - b.max_y);
        let distance = dx.hypot(dy);
        if distance > tolerance {
            continue;
        }
        let area = b.width.max(tolerance) * b.height.max(tolerance);
        // Every item within reach is a hit; the smallest is the one meant (a
        // pin over the body it sits on), then the nearest, then the topmost.
        let candidate = (area, distance, usize::MAX - order, id.to_string());
        if best.as_ref().is_none_or(|current| {
            (candidate.0, candidate.1, candidate.2) < (current.0, current.1, current.2)
        }) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, _, id)| vec![id]).unwrap_or_default()
}

/// The next free pin or pad number: one past the highest numeric one, so a
/// new pin never silently duplicates pin 1.
fn next_number(document: &EditorDocument, kind: &str) -> String {
    let highest = document
        .items
        .iter()
        .filter(|item| item_kind(item) == Some(kind))
        .filter_map(|item| item.get("number").and_then(Value::as_str))
        .filter_map(|n| n.trim().parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    (highest + 1).to_string()
}

fn command_ids(
    document: &EditorDocument,
    command: &EditorCommand,
    picked: Option<Vec<String>>,
) -> Result<Vec<String>, ApiError> {
    if !command.ids.is_empty() {
        return Ok(command.ids.clone());
    }
    if !document.selected_ids.is_empty() {
        return Ok(document.selected_ids.clone());
    }
    picked
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no selected item or item at pointer"))
}

fn apply_command(
    document: &mut EditorDocument,
    mut command: EditorCommand,
) -> Result<bool, ApiError> {
    let view_box = command_view_box(&command, document);
    match command.action.as_str() {
        "add" => {
            let mut requested = command
                .item
                .take()
                .ok_or_else(|| error(StatusCode::UNPROCESSABLE_ENTITY, "add requires item"))?;
            // `at` places the item at a document point instead of the pointer:
            // KiCad's "repeat last item" puts the next pin one step along.
            let at = requested
                .as_object_mut()
                .and_then(|o| o.remove("at"))
                .and_then(|v| Some((v.get(0)?.as_f64()?, v.get(1)?.as_f64()?)))
                .filter(|(x, y)| finite(*x) && finite(*y))
                .map(|(x, y)| {
                    (
                        snap(x, snap_pitch(&command, document)),
                        snap(y, snap_pitch(&command, document)),
                    )
                });
            let (x, y) = match at {
                Some(point) => point,
                None => pointer(&command, document)?,
            };
            let start = command
                .start_pointer
                .as_ref()
                .map(|p| {
                    let viewport = command.viewport.as_ref().ok_or_else(|| {
                        error(StatusCode::UNPROCESSABLE_ENTITY, "add requires viewport")
                    })?;
                    world(p, viewport, view_box, snap_pitch(&command, document))
                })
                .transpose()?
                .filter(|_| at.is_none())
                .unwrap_or((x, y));
            let mut item = make_item(document, requested, start.0, start.1)?;
            // A drag sizes a rectangle or pad from its two corners. A click
            // (no movement past one grid step) keeps the default size, centred
            // on a pad and anchored at the point for a rectangle — a click
            // used to leave a one-grid-step sliver.
            let dragged =
                (x - start.0).abs() >= document.grid || (y - start.1).abs() >= document.grid;
            if let Some(o) = item.as_object_mut() {
                match o.get("kind").and_then(Value::as_str) {
                    Some("rect") | Some("pad") if dragged => {
                        put_number(o, "x", start.0.min(x));
                        put_number(o, "y", start.1.min(y));
                        put_number(o, "width", (x - start.0).abs().max(document.grid));
                        put_number(o, "height", (y - start.1).abs().max(document.grid));
                    }
                    Some("rect") => {
                        let side = document.grid * 4.0;
                        put_number(o, "width", side);
                        put_number(o, "height", side);
                    }
                    Some("pad") => {
                        let w = o.get("width").and_then(Value::as_f64).unwrap_or(10.0);
                        let h = o.get("height").and_then(Value::as_f64).unwrap_or(10.0);
                        put_number(o, "x", start.0 - w / 2.0);
                        put_number(o, "y", start.1 - h / 2.0);
                    }
                    // Dragged from the centre out to the rim.
                    Some("circle") => {
                        let r = (x - start.0).hypot(y - start.1);
                        put_number(o, "radius", if dragged { r } else { document.grid * 2.0 });
                    }
                    // A line or polygon starts as one point under the pointer;
                    // `track` moves its free end and `extend` fixes it.
                    Some("polyline") => {
                        o.insert("points".into(), json!([[start.0, start.1], [x, y]]));
                    }
                    _ => {}
                }
            }
            if document.kind == "footprints" {
                item = as_silk(item, document);
            }
            document.selected_ids = vec![item_id(&item).unwrap_or_default().to_string()];
            document.items.push(item);
            Ok(true)
        }
        // Polyline drawing, one click at a time.
        "track" | "extend" | "finish" => {
            let id = command.ids.first().cloned().ok_or_else(|| {
                error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "polyline command requires ids[0]",
                )
            })?;
            let point = match command.action.as_str() {
                "finish" => None,
                _ => Some(pointer(&command, document)?),
            };
            let closed = command
                .patch
                .as_ref()
                .and_then(|p| p.get("closed"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let index = document
                .items
                .iter()
                .position(|item| {
                    item_id(item) == Some(id.as_str()) && item_kind(item) == Some("polyline")
                })
                .ok_or_else(|| error(StatusCode::NOT_FOUND, "no polyline with that id"))?;
            let mut pts = points(&document.items[index]).unwrap_or_default();
            match (command.action.as_str(), point) {
                ("track", Some(p)) => {
                    if let Some(last) = pts.last_mut() {
                        *last = p;
                    }
                }
                ("extend", Some(p)) => {
                    // The free end becomes fixed and a new free end follows.
                    if let Some(last) = pts.last_mut() {
                        *last = p;
                    }
                    let previous = pts.len().checked_sub(2).map(|i| pts[i]);
                    if previous != Some(p) {
                        pts.push(p);
                    }
                }
                _ => {
                    // Drop the free end, and any repeated points left by a double-click.
                    pts.pop();
                    pts.dedup();
                    if closed && pts.len() >= 3 && pts.first() != pts.last() {
                        pts.push(pts[0]);
                    }
                }
            }
            if command.action == "finish" && pts.len() < 2 {
                // A line needs two points; anything less was a stray click.
                document.items.remove(index);
                document.selected_ids.clear();
                return Ok(true);
            }
            if let Some(o) = document.items[index].as_object_mut() {
                o.insert(
                    "points".into(),
                    json!(pts
                        .iter()
                        .map(|(x, y)| [tidy(*x), tidy(*y)])
                        .collect::<Vec<_>>()),
                );
            }
            document.selected_ids = vec![id];
            Ok(true)
        }
        "rotate" => {
            let selected = command_ids(document, &command, None)?;
            let ids: HashSet<_> = selected.iter().map(String::as_str).collect();
            for item in &mut document.items {
                if item_id(item).is_some_and(|id| ids.contains(id)) {
                    rotate_item(item);
                }
            }
            document.selected_ids = selected;
            Ok(true)
        }
        "move" => {
            let end = pointer(&command, document)?;
            let start = world(
                command.start_pointer.as_ref().ok_or_else(|| {
                    error(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "move requires start_pointer.client_x/client_y",
                    )
                })?,
                require_viewport(&command)?,
                view_box,
                snap_pitch(&command, document),
            )?;
            let dx = end.0 - start.0;
            let dy = end.1 - start.1;
            let grabbed = match command.start_pointer.as_ref() {
                Some(at) if command.ids.is_empty() && document.selected_ids.is_empty() => {
                    Some(pick(document, &command, view_box, at)?)
                }
                _ => None,
            };
            let selected = command_ids(document, &command, grabbed)?;
            let ids: HashSet<_> = selected.iter().map(String::as_str).collect();
            for item in &mut document.items {
                if item_id(item).is_some_and(|id| ids.contains(id)) {
                    move_item(item, dx, dy)
                }
            }
            document.selected_ids = selected;
            Ok(dx != 0.0 || dy != 0.0)
        }
        "delete" => {
            let hit = if command.ids.is_empty() && document.selected_ids.is_empty() {
                let at = command.pointer.as_ref().ok_or_else(|| {
                    error(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "delete requires pointer or ids",
                    )
                })?;
                Some(pick(document, &command, view_box, at)?)
            } else {
                None
            };
            let selected = command_ids(document, &command, hit)?;
            let ids: HashSet<_> = selected.iter().map(String::as_str).collect();
            let before = document.items.len();
            document
                .items
                .retain(|item| !item_id(item).is_some_and(|id| ids.contains(id)));
            document.selected_ids.clear();
            Ok(before != document.items.len())
        }
        "set" => {
            let patch = command
                .patch
                .as_ref()
                .and_then(|v| v.as_object().cloned())
                .ok_or_else(|| {
                    error(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "set requires object patch",
                    )
                })?;
            if patch.get("interaction").and_then(Value::as_str) == Some("select") {
                let at = command.pointer.as_ref().ok_or_else(|| {
                    error(StatusCode::UNPROCESSABLE_ENTITY, "select requires pointer")
                })?;
                let next = pick(document, &command, view_box, at)?;
                let changed = next != document.selected_ids;
                document.selected_ids = next;
                return Ok(changed);
            }
            let forbidden = ["id", "kind"];
            if patch.keys().any(|key| forbidden.contains(&key.as_str())) {
                return Err(error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "set cannot change id or kind",
                ));
            };
            let selected = command_ids(document, &command, None)?;
            let ids: HashSet<_> = selected.iter().map(String::as_str).collect();
            let mut changed = false;
            for item in &mut document.items {
                if item_id(item).is_some_and(|id| ids.contains(id)) {
                    if let Some(o) = item.as_object_mut() {
                        for (k, v) in &patch {
                            let next = if o.get(k).is_some_and(Value::is_number) {
                                match v {
                                    Value::String(raw) => raw
                                        .trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|value| finite(*value))
                                        .map(|value| json!(value))
                                        .ok_or_else(|| {
                                            error(
                                                StatusCode::UNPROCESSABLE_ENTITY,
                                                format!("{k} must be a finite number"),
                                            )
                                        })?,
                                    Value::Number(_) => v.clone(),
                                    _ => {
                                        return Err(error(
                                            StatusCode::UNPROCESSABLE_ENTITY,
                                            format!("{k} must be a number"),
                                        ))
                                    }
                                }
                            } else {
                                v.clone()
                            };
                            o.insert(k.clone(), next);
                        }
                        changed = true
                    }
                }
            }
            document.selected_ids = selected;
            Ok(changed)
        }
        _ => Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "action must be add, move, delete, or set",
        )),
    }
}

pub async fn list_editor_documents(
    Path((project_id, kind)): Path<(String, String)>,
    State(state): State<AppState>,
    Query(query): Query<EditorLibraryQuery>,
) -> impl IntoResponse {
    if !valid_segment(&project_id) {
        return error(StatusCode::BAD_REQUEST, "invalid project id").into_response();
    }
    if let Err(response) = editor_kind(&kind) {
        return response.into_response();
    }
    // The catalogues can contain tens of thousands of records. Listing and
    // searching must read their compact index, never parse and render every
    // canonical JSON file. GET of the selected record performs the detailed
    // projection.
    let index_path = state
        .paths
        .root
        .join(if kind == "symbols" {
            "components"
        } else {
            "footprints"
        })
        .join("index.json");
    let mut entries = Vec::new();
    if let Ok(raw) = fs::read_to_string(index_path) {
        if let Ok(index) = serde_json::from_str::<Vec<Value>>(&raw) {
            for record in index {
                let id = if kind == "symbols" {
                    record.get("id").and_then(Value::as_str)
                } else {
                    record.get("ref").and_then(Value::as_str)
                };
                let Some(id) = id else { continue };
                let name = record
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string();
                let electrically_empty = if kind == "symbols" {
                    record.get("pin_count").and_then(Value::as_u64) == Some(0)
                } else {
                    record.get("pad_count").and_then(Value::as_u64) == Some(0)
                };
                entries.push(EditorEntry {
                    id: id.to_string(),
                    name,
                    updated_at: record
                        .get("updated_at")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    revision: record.get("version").and_then(Value::as_u64).unwrap_or(1),
                    bounds: Bounds::default(),
                    issue_count: usize::from(electrically_empty),
                });
            }
        }
    }
    if let Some(query) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty())
    {
        let query = query.to_ascii_lowercase();
        entries.retain(|entry| {
            entry.id.to_ascii_lowercase().contains(&query)
                || entry.name.to_ascii_lowercase().contains(&query)
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    entries.truncate(query.limit.unwrap_or(500).clamp(1, 5_000));
    Json(EditorListResponse { kind, entries }).into_response()
}

pub async fn get_editor_document(
    Path((project_id, kind, id)): Path<(String, String, String)>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !valid_segment(&project_id) {
        return error(StatusCode::BAD_REQUEST, "invalid project id").into_response();
    }
    match load(&state, &kind, &id) {
        Ok(document) => Json(document).into_response(),
        Err(response) => response.into_response(),
    }
}

pub async fn create_editor_document(
    Path((project_id, kind)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(request): Json<CreateEditorDocument>,
) -> impl IntoResponse {
    if !valid_segment(&project_id) {
        return error(StatusCode::BAD_REQUEST, "invalid project id").into_response();
    }
    let path = match canonical_path(&state, &kind, &request.id) {
        Ok(path) => path,
        Err(response) => return response.into_response(),
    };
    if path.exists() {
        return error(StatusCode::CONFLICT, "library item already exists").into_response();
    }
    if request
        .grid
        .is_some_and(|grid| !finite(grid) || grid <= 0.0 || grid > 1_000.0)
    {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "grid must be between 0 and 1000",
        )
        .into_response();
    }
    let id = request.id;
    let name = request.name.unwrap_or_else(|| id.clone());
    let updated_at = time_stamp();
    // Commands are committed directly to the canonical library, so a newly
    // created record cannot rely on an unsaved browser draft. Seed the smallest
    // electrically valid symbol/footprint and keep the existing library
    // invariants (at least one pin/pad) true from the first write.
    let record = if kind == "symbols" {
        // On the 2.54 mm grid, so the first pin meets schematic wires.
        let pin = json!({
            "number":"1", "name":"1", "type":"passive",
            "x":-5.08, "y":0.0, "angle":0.0, "length":2.54
        });
        let body = json!({
            "kind":"rectangle", "x1":-2.54, "y1":-2.54,
            "x2":2.54, "y2":2.54
        });
        json!({
            "$schema":"component-v1.schema.json", "id":id, "version":1,
            "name":name, "category":"other", "tags":[],
            "symbol":{
                "designator_prefix":"U",
                "pins":[pin.clone()], "primitives":[body.clone()],
                "units":[{"name":"unit", "pins":[pin], "primitives":[body]}]
            },
            "footprint":{"name":""}, "updated_at":updated_at
        })
    } else {
        json!({
            "ref":id, "name":name, "units":"canvas", "width":10.0,
            "height":10.0, "origin":[5.0,5.0],
            "body":{"x":0.0,"y":0.0,"width":10.0,"height":10.0},
            "pads":[{
                "pin":"1", "x":3.0, "y":3.0, "width":4.0,
                "height":4.0, "shape":"rect", "plated_through":false
            }],
            "silk":[], "editor_revision":1, "updated_at":updated_at
        })
    };
    let result = if kind == "symbols" {
        crate::routes::components::store_component_with_mode(&state, &id, &record, true)
            .await
            .map(|_| ())
    } else {
        crate::routes::components::store_footprint_with_mode(&state, &id, &record, true)
            .await
            .map(|_| ())
    };
    if let Err(response) = result {
        return response.into_response();
    }
    let document = match project_record(&kind, &id, &record) {
        Ok(document) => document,
        Err(response) => return response.into_response(),
    };
    (StatusCode::CREATED, Json(document)).into_response()
}

pub async fn command_editor_document(
    Path((project_id, kind, id)): Path<(String, String, String)>,
    State(state): State<AppState>,
    Json(command): Json<EditorCommand>,
) -> impl IntoResponse {
    if !valid_segment(&project_id) {
        return error(StatusCode::BAD_REQUEST, "invalid project id").into_response();
    }
    let mut document = match load(&state, &kind, &id) {
        Ok(document) => document,
        Err(response) => return response.into_response(),
    };
    let mut command = command;
    if let Some(grid) = command
        .grid
        .filter(|g| finite(*g) && *g > 0.0 && *g <= 1000.0)
    {
        document.grid = grid;
    }
    let draft = command.document.take();
    let is_draft = draft.is_some();
    if let Some(draft) = draft {
        if draft.items.len() > MAX_ITEMS {
            return error(StatusCode::UNPROCESSABLE_ENTITY, "draft has too many items")
                .into_response();
        }
        document.items = draft.items;
        if let Some(name) = draft.name {
            document.name = name;
        }
        document = finalize(document);
    }
    let preview = matches!(command.phase.as_deref(), Some("preview"));
    let selection_only = command.action == "set"
        && command
            .patch
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|patch| patch.get("interaction"))
            .and_then(Value::as_str)
            == Some("select");
    if !preview && !matches!(command.phase.as_deref(), None | Some("commit")) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "phase must be preview or commit",
        )
        .into_response();
    };
    let changed = match apply_command(&mut document, command) {
        Ok(changed) => changed,
        Err(response) => return response.into_response(),
    };
    document = finalize(document);
    if let Some(problem) = document
        .validation
        .iter()
        .find(|issue| issue.severity == "error")
    {
        return error(StatusCode::UNPROCESSABLE_ENTITY, problem.message.clone()).into_response();
    }
    // Selection is server-resolved response state, not a domain edit. It must
    // neither write a component/footprint nor consume a library revision.
    let writes = !is_draft && !preview && changed && !selection_only;
    if writes {
        document.revision += 1;
        document.updated_at = time_stamp();
        document = finalize(document);
        if let Err(response) = save(&state, &document).await {
            return response.into_response();
        }
    }
    Json(CommandResponse {
        selection: document.selected_ids.clone(),
        document,
        committed: !preview,
        changed,
        saved: writes,
    })
    .into_response()
}

/// Write an editor draft to the library. Refused (409) when the stored record
/// moved on since the draft was opened, and (422) when the draft is invalid.
pub async fn save_editor_document(
    Path((project_id, kind, id)): Path<(String, String, String)>,
    State(state): State<AppState>,
    Json(request): Json<SaveEditorDocument>,
) -> impl IntoResponse {
    if !valid_segment(&project_id) {
        return error(StatusCode::BAD_REQUEST, "invalid project id").into_response();
    }
    let mut document = match load(&state, &kind, &id) {
        Ok(document) => document,
        Err(response) => return response.into_response(),
    };
    if document.revision != request.base_revision {
        return error(
            StatusCode::CONFLICT,
            format!(
                "library item changed since it was opened (now r{}, draft from r{})",
                document.revision, request.base_revision
            ),
        )
        .into_response();
    }
    if request.items.len() > MAX_ITEMS {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "draft has too many items").into_response();
    }
    document.items = request.items;
    if let Some(name) = request.name.filter(|n| !n.trim().is_empty()) {
        document.name = name;
    }
    document.selected_ids.clear();
    document = finalize(document);
    if let Some(problem) = document
        .validation
        .iter()
        .find(|issue| issue.severity == "error")
    {
        return error(StatusCode::UNPROCESSABLE_ENTITY, problem.message.clone()).into_response();
    }
    document.revision += 1;
    document.updated_at = time_stamp();
    document = finalize(document);
    if let Err(response) = save(&state, &document).await {
        return response.into_response();
    }
    // Read back what was stored, so the editor continues from the library's
    // own projection (ids, units) rather than from its draft.
    match load(&state, &kind, &id) {
        Ok(stored) => Json(stored).into_response(),
        Err(response) => response.into_response(),
    }
}

/// A deliberate reload endpoint for a UI that wants to discard unsaved client
/// previews. It always reads disk, never an in-memory editor cache.
pub async fn reload_editor_documents(
    Path((project_id, kind)): Path<(String, String)>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    list_editor_documents(
        Path((project_id, kind)),
        State(state),
        Query(EditorLibraryQuery::default()),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multi_unit_library_edit_preserves_partition_and_each_units_geometry() {
        let mut symbol = json!({"pins":[{"number":"1","name":"IN","x":0,"y":0},{"number":"2","name":"OUT","x":20,"y":0}],"units":[
            {"unit":1,"label":"I/O","pins":[{"number":"1","name":"IN","x":-10,"y":5}],"primitives":[{"kind":"circle","cx":0,"cy":0,"r":2}]},
            {"unit":2,"label":"Power","pins":[{"number":"2","name":"OUT","x":10,"y":7}],"primitives":[]}]});
        let items = vec![
            json!({"kind":"pin","number":"1","name":"RENAMED","type":"input","x":100,"y":200}),
            json!({"kind":"pin","number":"2","name":"OUT","x":20,"y":0}),
        ];
        let geometry = symbol["units"][0]["primitives"].clone();
        update_symbol_storage(symbol.as_object_mut().unwrap(), &items).unwrap();
        assert_eq!(symbol["units"][0]["pins"][0]["name"], "RENAMED");
        assert_eq!(symbol["units"][0]["pins"][0]["x"], -10);
        assert_eq!(symbol["units"][0]["pins"][0]["pin_type"], "input");
        assert!(symbol["units"][0]["pins"][0].get("type").is_none());
        assert_eq!(symbol["units"][0]["primitives"], geometry);
        assert_eq!(symbol["units"][1]["pins"].as_array().unwrap().len(), 1);
        assert!(update_symbol_storage(symbol.as_object_mut().unwrap(), &items[..1]).is_err());
    }

    #[test]
    fn raw_client_coordinates_map_from_dom_rect_to_server_view_box() {
        let point = world(
            &RawPointer {
                client_x: 125.0,
                client_y: 230.0,
            },
            &Viewport {
                left: 100.0,
                top: 200.0,
                width: 100.0,
                height: 100.0,
            },
            [0.0, 0.0, 40.0, 80.0],
            1.0,
        )
        .unwrap();
        assert_eq!(point, (0.0, 24.0));
        assert!(world(
            &RawPointer {
                client_x: 110.0,
                client_y: 230.0
            },
            &Viewport {
                left: 100.0,
                top: 200.0,
                width: 100.0,
                height: 100.0
            },
            [0.0, 0.0, 40.0, 80.0],
            1.0,
        )
        .is_err());
    }
    #[test]
    fn generated_rect_has_bounds_and_server_render_model() {
        let document = finalize(EditorDocument {
            schema: editor_schema(),
            id: "ok".into(),
            name: "OK".into(),
            kind: "symbols".into(),
            grid: 1.0,
            items: vec![
                json!({"id":"body","kind":"rect","x":1.0,"y":2.0,"width":3.0,"height":4.0}),
            ],
            selected_ids: vec![],
            bounds: Bounds::default(),
            validation: vec![],
            revision: 1,
            updated_at: String::new(),
            render: None,
        });
        assert_eq!(document.bounds.width, 3.0);
        assert!(document.render.unwrap().svg.contains("<rect"));
    }
    #[test]
    fn traversal_segments_are_rejected() {
        assert!(!valid_segment("../escape"));
        assert!(!valid_segment("a/b"));
        assert!(valid_segment("project_01"));
    }
    #[test]
    fn validation_rejects_invalid_pad_and_duplicate_ids() {
        let d = EditorDocument {
            schema: editor_schema(),
            id: "a".into(),
            name: "A".into(),
            kind: "footprints".into(),
            grid: 1.0,
            items: vec![
                json!({"id":"p","kind":"pad","x":0.0,"y":0.0,"width":0.0,"height":1.0,"number":""}),
                json!({"id":"p","kind":"text","x":0.0,"y":0.0}),
            ],
            selected_ids: vec![],
            bounds: Bounds::default(),
            validation: vec![],
            revision: 0,
            updated_at: String::new(),
            render: None,
        };
        let issues = validate_document(&d);
        assert!(issues.iter().any(|i| i.code == "INVALID_SIZE"));
        assert!(issues.iter().any(|i| i.code == "DUPLICATE_ITEM_ID"));
    }

    #[test]
    fn canonical_component_projection_preserves_primitives_and_stable_editor_ids() {
        let record = json!({
            "id":"part_1", "name":"Part 1", "version":7,
            "symbol":{"primitives":[
                {"kind":"rectangle","x1":-2.0,"y1":-1.0,"x2":2.0,"y2":1.0},
                {"kind":"arc","x1":0.0,"y1":0.0,"xm":1.0,"ym":2.0,"x2":3.0,"y2":0.0}
            ], "pins":[{"number":"1","x":0.0,"y":0.0,"length":1.0,"angle":0.0}]}
        });
        let document = project_record("symbols", "part_1", &record).unwrap();
        assert_eq!(document.revision, 7);
        assert_eq!(document.items[0]["id"], "primitive-0");
        assert_eq!(document.items[0]["kind"], "rect");
        assert_eq!(document.items[0]["source_kind"], "rectangle");
        assert_eq!(document.items[1]["kind"], "arc");
        assert_eq!(document.items[2]["id"], "pin-0");
        assert!(document
            .validation
            .iter()
            .all(|issue| issue.severity != "error"));
        let (primitives, pins) = symbol_storage_items(&document.items);
        assert_eq!(primitives[0]["kind"], "rectangle");
        assert_eq!(primitives[1]["kind"], "arc");
        assert_eq!(pins[0]["number"], "1");
    }

    #[test]
    fn canonical_footprint_projection_uses_pad_numbers_without_losing_pin_names() {
        let record = json!({"ref":"Test:Pad", "name":"Test:Pad", "editor_revision":4,
            "pads":[{"pin":"A1","x":1.0,"y":2.0,"width":3.0,"height":4.0,"shape":"rect"}]});
        let document = project_record("footprints", "Test:Pad", &record).unwrap();
        assert_eq!(document.revision, 4);
        assert_eq!(document.items[0]["id"], "pad-0");
        assert_eq!(document.items[0]["kind"], "pad");
        assert_eq!(document.items[0]["number"], "A1");
        assert_eq!(document.items[0]["pin"], "A1");
    }

    #[test]
    fn canonical_circle_round_trips_and_unit_geometry_is_synced() {
        let record = json!({"id":"circle_part","name":"Circle", "symbol":{
            "primitives":[{"kind":"circle","cx":2.5,"cy":-3.0,"r":1.25}],
            "pins":[{"number":"1","x":0.0,"y":0.0,"length":1.0,"angle":0.0}],
            "units":[{"name":"unit", "primitives":[], "pins":[]}]}});
        let document = project_record("symbols", "circle_part", &record).unwrap();
        assert_eq!(document.items[0]["x"], 2.5);
        assert_eq!(document.items[0]["y"], -3.0);
        assert_eq!(document.items[0]["radius"], 1.25);
        let (primitives, pins) = symbol_storage_items(&document.items);
        assert_eq!(
            primitives[0],
            json!({"kind":"circle","cx":2.5,"cy":-3.0,"r":1.25})
        );
        assert_eq!(pins[0]["number"], "1");
        let mut saved = record.clone();
        let symbol = saved["symbol"].as_object_mut().unwrap();
        symbol.insert("primitives".into(), Value::Array(primitives.clone()));
        symbol.insert("pins".into(), Value::Array(pins.clone()));
        let unit = symbol["units"]
            .as_array_mut()
            .unwrap()
            .first_mut()
            .unwrap()
            .as_object_mut()
            .unwrap();
        unit.insert("primitives".into(), Value::Array(primitives));
        unit.insert("pins".into(), Value::Array(pins));
        assert_eq!(saved["symbol"]["units"][0]["primitives"][0]["cx"], 2.5);
        assert_eq!(saved["symbol"]["units"][0]["pins"][0]["number"], "1");
    }

    #[test]
    fn canonical_ids_and_electrical_minimums_are_enforced() {
        assert!(editor_id_is_valid("symbols", "sensor_1"));
        assert!(!editor_id_is_valid("symbols", "Sensor 1"));
        assert!(editor_id_is_valid("footprints", "AirEda:Pad_1"));
        assert!(!editor_id_is_valid("footprints", "PadWithoutLibrary"));

        let blank_symbol = EditorDocument {
            schema: editor_schema(),
            id: "blank".into(),
            name: "Blank".into(),
            kind: "symbols".into(),
            grid: 1.0,
            items: vec![],
            selected_ids: vec![],
            bounds: Bounds::default(),
            validation: vec![],
            revision: 1,
            updated_at: String::new(),
            render: None,
        };
        assert!(validate_document(&blank_symbol)
            .iter()
            .any(|issue| issue.code == "NO_PINS" && issue.severity == "error"));
    }

    #[test]
    fn property_text_is_parsed_and_validated_by_rust() {
        let mut document = finalize(EditorDocument {
            schema: editor_schema(),
            id: "property_part".into(),
            name: "Property part".into(),
            kind: "symbols".into(),
            grid: 1.0,
            items: vec![json!({
                "id":"pin-0", "kind":"pin", "number":"1", "name":"IN",
                "x":0.0, "y":0.0, "length":1.0, "angle":0.0
            })],
            selected_ids: vec![],
            bounds: Bounds::default(),
            validation: vec![],
            revision: 1,
            updated_at: String::new(),
            render: None,
        });
        let changed = apply_command(
            &mut document,
            EditorCommand {
                action: "set".into(),
                phase: Some("commit".into()),
                viewport: None,
                pointer: None,
                start_pointer: None,
                ids: vec!["pin-0".into()],
                item: None,
                patch: Some(json!({"length":"2.5", "name":"INPUT"})),
                view_box: None,
                document: None,
                grid: None,
                snap: None,
            },
        )
        .unwrap();
        assert!(changed);
        assert_eq!(document.items[0]["length"], 2.5);
        assert_eq!(document.items[0]["name"], "INPUT");

        let invalid = apply_command(
            &mut document,
            EditorCommand {
                action: "set".into(),
                phase: Some("commit".into()),
                viewport: None,
                pointer: None,
                start_pointer: None,
                ids: vec!["pin-0".into()],
                item: None,
                patch: Some(json!({"length":"not-a-number"})),
                view_box: None,
                document: None,
                grid: None,
                snap: None,
            },
        );
        assert!(invalid.is_err());
    }

    pub(super) fn doc(kind: &str, items: Vec<Value>) -> EditorDocument {
        finalize(EditorDocument {
            schema: editor_schema(),
            id: if kind == "symbols" {
                "t".into()
            } else {
                "T:t".into()
            },
            name: "T".into(),
            kind: kind.into(),
            grid: grid_for(kind),
            items,
            selected_ids: vec![],
            bounds: Bounds::default(),
            validation: vec![],
            revision: 1,
            updated_at: String::new(),
            render: None,
        })
    }

    fn click(
        action: &str,
        item: Option<Value>,
        x: f64,
        y: f64,
        view_box: [f64; 4],
    ) -> EditorCommand {
        EditorCommand {
            action: action.into(),
            phase: Some("commit".into()),
            viewport: Some(Viewport {
                left: 0.0,
                top: 0.0,
                width: 100.0,
                height: 100.0,
            }),
            pointer: Some(RawPointer {
                client_x: x,
                client_y: y,
            }),
            start_pointer: Some(RawPointer {
                client_x: x,
                client_y: y,
            }),
            ids: vec![],
            item,
            patch: (action == "set").then(|| json!({"interaction": "select"})),
            view_box: Some(view_box),
            document: None,
            grid: None,
            snap: None,
        }
    }

    #[test]
    fn new_pins_take_the_next_number_and_symbol_grid() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"1","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        // 100 px over a 100 mm view: (50, 50) px is (50, 50) mm, snapped to 2.54.
        apply_command(
            &mut d,
            click(
                "add",
                Some(json!({"kind":"pin"})),
                50.0,
                50.0,
                [0.0, 0.0, 100.0, 100.0],
            ),
        )
        .unwrap();
        let pin = d.items.last().unwrap();
        assert_eq!(pin["number"], "2");
        assert_eq!(pin["length"], 2.54);
        assert_eq!(pin["name"], "");
        assert!(
            ((pin["x"].as_f64().unwrap() / 2.54).round() * 2.54 - pin["x"].as_f64().unwrap()).abs()
                < 1e-9
        );
    }

    #[test]
    fn a_click_places_a_full_size_pad_centred_on_the_pointer() {
        let mut d = doc(
            "footprints",
            vec![
                json!({"id":"pad-0","kind":"pad","number":"1","x":0.0,"y":0.0,"width":4.0,"height":4.0}),
            ],
        );
        apply_command(
            &mut d,
            click(
                "add",
                Some(json!({"kind":"pad"})),
                50.0,
                50.0,
                [0.0, 0.0, 100.0, 100.0],
            ),
        )
        .unwrap();
        let pad = d.items.last().unwrap();
        assert_eq!(pad["number"], "2");
        assert_eq!(
            (
                pad["width"].as_f64().unwrap(),
                pad["height"].as_f64().unwrap()
            ),
            (10.0, 10.0)
        );
        assert_eq!(
            (pad["x"].as_f64().unwrap(), pad["y"].as_f64().unwrap()),
            (45.0, 45.0)
        );
    }

    #[test]
    fn picking_prefers_the_small_item_inside_a_large_one() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"body","kind":"rect","x":0.0,"y":0.0,"width":50.0,"height":50.0}),
                json!({"id":"pin-0","kind":"pin","number":"1","x":10.0,"y":10.0,"length":5.0,"angle":0.0}),
            ],
        );
        // Pointer on the pin, which is drawn first-under the body in item order.
        apply_command(
            &mut d,
            click("set", None, 12.0, 10.0, [0.0, 0.0, 100.0, 100.0]),
        )
        .unwrap();
        assert_eq!(d.selected_ids, vec!["pin-0".to_string()]);
        // Inside the body, a few pixels off the pin: still the pin.
        apply_command(
            &mut d,
            click("set", None, 12.0, 13.0, [0.0, 0.0, 100.0, 100.0]),
        )
        .unwrap();
        assert_eq!(d.selected_ids, vec!["pin-0".to_string()]);
        // Away from the pin but inside the body.
        apply_command(
            &mut d,
            click("set", None, 40.0, 40.0, [0.0, 0.0, 100.0, 100.0]),
        )
        .unwrap();
        assert_eq!(d.selected_ids, vec!["body".to_string()]);
    }

    #[test]
    fn delete_takes_the_item_under_the_pointer_not_a_stale_selection() {
        let mut d = doc(
            "footprints",
            vec![
                json!({"id":"pad-0","kind":"pad","number":"1","x":0.0,"y":0.0,"width":10.0,"height":10.0}),
                json!({"id":"pad-1","kind":"pad","number":"2","x":50.0,"y":50.0,"width":10.0,"height":10.0}),
            ],
        );
        apply_command(
            &mut d,
            click("delete", None, 55.0, 55.0, [0.0, 0.0, 100.0, 100.0]),
        )
        .unwrap();
        let ids: Vec<_> = d.items.iter().filter_map(item_id).collect();
        assert_eq!(ids, vec!["pad-0"]);
    }

    #[test]
    fn render_annotates_pins_and_shapes_pads() {
        let d = doc(
            "footprints",
            vec![
                json!({"id":"pad-0","kind":"pad","number":"7","shape":"circle","x":0.0,"y":0.0,"width":10.0,"height":10.0,"hole_diameter":4.0}),
            ],
        );
        let items = d.render.unwrap().items;
        assert_eq!(items[0].attrs["rx"], 5.0);
        assert!(items
            .iter()
            .any(|i| i.kind == "pad-number" && i.text.as_deref() == Some("7")));
        assert!(items.iter().any(|i| i.kind == "pad-hole"));
        let s = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"3","name":"SDA","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        let kinds: Vec<_> = s
            .render
            .unwrap()
            .items
            .into_iter()
            .map(|i| i.kind)
            .collect();
        assert_eq!(kinds, vec!["pin", "pin-end", "pin-number", "pin-name"]);
    }

    #[test]
    fn an_unnumbered_mechanical_pad_is_valid_but_an_unnumbered_pin_is_not() {
        let fp = doc(
            "footprints",
            vec![
                json!({"id":"pad-0","kind":"pad","number":"","x":0.0,"y":0.0,"width":10.0,"height":10.0}),
            ],
        );
        assert!(!fp.validation.iter().any(|i| i.code == "MISSING_NUMBER"));
        let sym = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        assert!(sym.validation.iter().any(|i| i.code == "MISSING_NUMBER"));
    }

    fn drag(
        action: &str,
        item: Option<Value>,
        from: (f64, f64),
        to: (f64, f64),
        ids: Vec<String>,
    ) -> EditorCommand {
        let mut command = click(action, item, to.0, to.1, [0.0, 0.0, 100.0, 100.0]);
        command.start_pointer = Some(RawPointer {
            client_x: from.0,
            client_y: from.1,
        });
        command.ids = ids;
        command.patch = None;
        command
    }

    #[test]
    fn a_polygon_is_built_click_by_click_and_closes_on_finish() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"1","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        apply_command(
            &mut d,
            drag(
                "add",
                Some(json!({"kind":"polyline"})),
                (10.16, 10.16),
                (10.16, 10.16),
                vec![],
            ),
        )
        .unwrap();
        let id = d.selected_ids[0].clone();
        for (x, y) in [(30.48, 10.16), (30.48, 30.48)] {
            apply_command(
                &mut d,
                drag("track", None, (x, y), (x, y), vec![id.clone()]),
            )
            .unwrap();
            apply_command(
                &mut d,
                drag("extend", None, (x, y), (x, y), vec![id.clone()]),
            )
            .unwrap();
        }
        let mut finish = drag("finish", None, (0.0, 0.0), (0.0, 0.0), vec![id.clone()]);
        finish.patch = Some(json!({"closed": true}));
        apply_command(&mut d, finish).unwrap();
        let polygon = d
            .items
            .iter()
            .find(|i| item_id(i) == Some(id.as_str()))
            .unwrap();
        let pts = points(polygon).unwrap();
        assert_eq!(
            pts.len(),
            4,
            "three corners plus the closing point: {pts:?}"
        );
        assert_eq!(pts.first(), pts.last());
    }

    #[test]
    fn a_stray_click_with_the_line_tool_leaves_nothing() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"1","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        apply_command(
            &mut d,
            drag(
                "add",
                Some(json!({"kind":"polyline"})),
                (10.16, 10.16),
                (10.16, 10.16),
                vec![],
            ),
        )
        .unwrap();
        let id = d.selected_ids[0].clone();
        apply_command(
            &mut d,
            drag("finish", None, (0.0, 0.0), (0.0, 0.0), vec![id]),
        )
        .unwrap();
        assert_eq!(d.items.len(), 1);
    }

    #[test]
    fn rotate_turns_a_pin_about_its_connection_point() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"1","x":5.08,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        let mut rotate = drag("rotate", None, (0.0, 0.0), (0.0, 0.0), vec!["pin-0".into()]);
        rotate.pointer = None;
        apply_command(&mut d, rotate).unwrap();
        assert_eq!(d.items[0]["angle"], 90.0);
        assert_eq!(d.items[0]["x"], 5.08);
    }

    #[test]
    fn footprint_shapes_are_silk_polylines() {
        let mut d = doc(
            "footprints",
            vec![
                json!({"id":"pad-0","kind":"pad","number":"1","x":0.0,"y":0.0,"width":10.0,"height":10.0}),
            ],
        );
        apply_command(
            &mut d,
            drag(
                "add",
                Some(json!({"kind":"rect"})),
                (20.0, 20.0),
                (40.0, 30.0),
                vec![],
            ),
        )
        .unwrap();
        let silk = d.items.last().unwrap();
        assert_eq!(silk["kind"], "polyline");
        assert_eq!(silk["side"], "front");
        assert_eq!(points(silk).unwrap().len(), 5);
        apply_command(
            &mut d,
            drag(
                "add",
                Some(json!({"kind":"circle"})),
                (60.0, 60.0),
                (70.0, 60.0),
                vec![],
            ),
        )
        .unwrap();
        assert_eq!(points(d.items.last().unwrap()).unwrap().len(), 49);
    }

    #[test]
    fn at_places_a_repeated_pin_without_a_pointer() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"1","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        let mut add = drag(
            "add",
            Some(json!({"kind":"pin","at":[0.0, 2.54],"angle":180.0})),
            (0.0, 0.0),
            (0.0, 0.0),
            vec![],
        );
        add.pointer = None;
        add.start_pointer = None;
        apply_command(&mut d, add).unwrap();
        let pin = d.items.last().unwrap();
        assert_eq!(
            (pin["x"].as_f64().unwrap(), pin["y"].as_f64().unwrap()),
            (0.0, 2.54)
        );
        assert_eq!(pin["number"], "2");
        assert_eq!(pin["angle"], 180.0);
    }

    #[test]
    fn a_chosen_grid_and_snap_off_change_where_points_land() {
        let mut d = doc(
            "symbols",
            vec![
                json!({"id":"pin-0","kind":"pin","number":"1","x":0.0,"y":0.0,"length":2.54,"angle":0.0}),
            ],
        );
        // 50 mil grid: 33 mm lands on 33.02, not on the 100 mil 33.02/35.56 choice.
        d.grid = 1.27;
        apply_command(
            &mut d,
            click(
                "add",
                Some(json!({"kind":"pin"})),
                33.0,
                10.0,
                [0.0, 0.0, 100.0, 100.0],
            ),
        )
        .unwrap();
        assert_eq!(d.items.last().unwrap()["x"], 33.02);
        let mut free = click(
            "add",
            Some(json!({"kind":"pin"})),
            33.3,
            10.0,
            [0.0, 0.0, 100.0, 100.0],
        );
        free.snap = Some(false);
        apply_command(&mut d, free).unwrap();
        assert!((d.items.last().unwrap()["x"].as_f64().unwrap() - 33.3).abs() < 1e-6);
    }
}

mod item_edits;
pub use item_edits::edit_library_items;
