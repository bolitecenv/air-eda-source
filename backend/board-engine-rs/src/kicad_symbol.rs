//! The s-expression reader KiCad's text formats are written in, plus the
//! symbol shapes the schematic sheet is drawn from.
//!
//! Only `.kicad_mod` footprints are parsed here now (see `common/footprint.rs`).
//! Symbols arrive already parsed, as `components/<id>.json` written offline by
//! `api-rs build-library --symbols`, so the server never reads a `.kicad_sym`.

use serde::{Deserialize, Serialize};

/// Minimal s-expression node.
#[derive(Debug, Clone)]
pub enum SExpr {
    Atom(String),
    List(Vec<SExpr>),
}

impl SExpr {
    pub fn as_atom(&self) -> Option<&str> {
        match self {
            SExpr::Atom(value) => Some(value.as_str()),
            SExpr::List(_) => None,
        }
    }

    pub fn as_list(&self) -> Option<&[SExpr]> {
        match self {
            SExpr::List(items) => Some(items.as_slice()),
            SExpr::Atom(_) => None,
        }
    }
}

/// A graphic primitive extracted from a KiCad symbol, in KiCad millimetre coordinates (Y-up).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SymbolPrimitive {
    Rectangle {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    Polyline {
        points: Vec<[f64; 2]>,
    },
    Circle {
        cx: f64,
        cy: f64,
        r: f64,
    },
    Arc {
        x1: f64,
        y1: f64,
        xm: f64,
        ym: f64,
        x2: f64,
        y2: f64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SymbolPin {
    pub x: f64,
    pub y: f64,
    pub angle: f64,
    pub length: f64,
    pub number: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, alias = "type")]
    pub pin_type: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SymbolUnit {
    pub unit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub primitives: Vec<SymbolPrimitive>,
    pub pins: Vec<SymbolPin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SymbolGraphic {
    /// The library id this was loaded under (`power_gnd`), which is what a
    /// component's `symbol_ref` names.
    pub name: String,
    /// The name the symbol carries in its own library (`GND`, `+3V3`). The id
    /// is a slug and cannot be turned back into this — `+3V3` slugs to `3v3` —
    /// so a power port's net name has to come from here.
    #[serde(default)]
    pub symbol_name: Option<String>,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub footprint: Option<String>,
    pub primitives: Vec<SymbolPrimitive>,
    pub pins: Vec<SymbolPin>,
    #[serde(default)]
    pub units: Vec<SymbolUnit>,
}

fn skip_ws(chars: &[char], pos: &mut usize) {
    while *pos < chars.len() && chars[*pos].is_whitespace() {
        *pos += 1;
    }
}

fn parse_node(chars: &[char], pos: &mut usize) -> Option<SExpr> {
    skip_ws(chars, pos);
    if *pos >= chars.len() {
        return None;
    }

    match chars[*pos] {
        '(' => {
            *pos += 1;
            let mut items = Vec::new();
            loop {
                skip_ws(chars, pos);
                if *pos >= chars.len() {
                    return None;
                }
                if chars[*pos] == ')' {
                    *pos += 1;
                    break;
                }
                let node = parse_node(chars, pos)?;
                items.push(node);
            }
            Some(SExpr::List(items))
        }
        '"' => {
            *pos += 1;
            let mut value = String::new();
            while *pos < chars.len() && chars[*pos] != '"' {
                if chars[*pos] == '\\' && *pos + 1 < chars.len() {
                    // KiCad's string escapes; any other escaped character
                    // stands for itself (\" and \\ included).
                    *pos += 1;
                    value.push(match chars[*pos] {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'a' => '\u{07}',
                        'b' => '\u{08}',
                        'f' => '\u{0C}',
                        'v' => '\u{0B}',
                        c => c,
                    });
                    *pos += 1;
                    continue;
                }
                value.push(chars[*pos]);
                *pos += 1;
            }
            *pos += 1;
            Some(SExpr::Atom(value))
        }
        _ => {
            let mut value = String::new();
            while *pos < chars.len()
                && !chars[*pos].is_whitespace()
                && chars[*pos] != '('
                && chars[*pos] != ')'
            {
                value.push(chars[*pos]);
                *pos += 1;
            }
            Some(SExpr::Atom(value))
        }
    }
}

pub fn parse_sexpr(input: &str) -> Option<SExpr> {
    let chars: Vec<char> = input.chars().collect();
    let mut pos = 0;
    parse_node(&chars, &mut pos)
}

pub fn find_child<'a>(items: &'a [SExpr], head: &str) -> Option<&'a [SExpr]> {
    items.iter().find_map(|node| {
        let list = node.as_list()?;
        if list.first()?.as_atom()? == head {
            Some(list)
        } else {
            None
        }
    })
}
