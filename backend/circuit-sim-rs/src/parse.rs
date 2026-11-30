//! The SPICE subset that `sim-netlist-rs` writes:
//!
//! - elements `R C L V I D Q M`;
//! - `.model NAME TYPE(param=value ...)`;
//! - `.op`, `.dc`, `.ac dec`, `.tran`;
//! - `.options savecurrents`, `.end` and `*` comments.
//!
//! Anything else is refused rather than guessed.
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Waveform {
    Dc(f64),
    Pulse {
        v1: f64,
        v2: f64,
        delay: f64,
        rise: f64,
        fall: f64,
        width: f64,
        period: f64,
    },
    Sine {
        offset: f64,
        amplitude: f64,
        frequency: f64,
        delay: f64,
    },
    Pwl(Vec<(f64, f64)>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    Resistor {
        name: String,
        nodes: [String; 2],
        value: f64,
    },
    Capacitor {
        name: String,
        nodes: [String; 2],
        value: f64,
    },
    Inductor {
        name: String,
        nodes: [String; 2],
        value: f64,
    },
    Voltage {
        name: String,
        nodes: [String; 2],
        wave: Waveform,
        ac: f64,
    },
    Current {
        name: String,
        nodes: [String; 2],
        wave: Waveform,
        ac: f64,
    },
    Diode {
        name: String,
        nodes: [String; 2],
        model: String,
    },
    Bjt {
        name: String,
        nodes: [String; 3],
        model: String,
    },
    Mosfet {
        name: String,
        nodes: [String; 4],
        model: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Analysis {
    Op,
    Dc {
        source: String,
        start: f64,
        stop: f64,
        step: f64,
    },
    Ac {
        points_per_decade: u32,
        start: f64,
        stop: f64,
    },
    Tran {
        step: f64,
        stop: f64,
        start: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelCard {
    pub kind: String,
    pub params: HashMap<String, f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Netlist {
    pub cards: Vec<Card>,
    pub models: HashMap<String, ModelCard>,
    pub analysis: Analysis,
    pub save_currents: bool,
}

/// A SPICE number: plain or exponent form with an optional scale suffix
/// (T G MEG K M U N P F, MIL), case-insensitive; trailing units are ignored.
pub fn number(text: &str) -> Option<f64> {
    let lower = text.to_ascii_lowercase();
    let end = lower
        .char_indices()
        .find(|&(i, c)| {
            !(c.is_ascii_digit()
                || c == '.'
                || ((c == '+' || c == '-') && (i == 0 || matches!(lower.as_bytes()[i - 1], b'e')))
                || (c == 'e'
                    && lower[i + 1..]
                        .starts_with(|n: char| n.is_ascii_digit() || n == '+' || n == '-')))
        })
        .map_or(lower.len(), |(i, _)| i);
    let value: f64 = lower[..end].parse().ok()?;
    let suffix = &lower[end..];
    let scale = if suffix.starts_with("meg") {
        1e6
    } else if suffix.starts_with("mil") {
        25.4e-6
    } else {
        match suffix.chars().next() {
            None => 1.0,
            Some('t') => 1e12,
            Some('g') => 1e9,
            Some('k') => 1e3,
            Some('m') => 1e-3,
            Some('u') => 1e-6,
            Some('n') => 1e-9,
            Some('p') => 1e-12,
            Some('f') => 1e-15,
            Some(c) if c.is_ascii_alphabetic() => 1.0,
            Some(_) => return None,
        }
    };
    let v = value * scale;
    v.is_finite().then_some(v)
}

fn num(text: &str, what: &str) -> Result<f64, String> {
    number(text).ok_or_else(|| format!("invalid number {text:?} for {what}"))
}

/// Split `PULSE(1 2 3)` and `PWL(0 0 1 5)` into their numbers.
fn call_args(tokens: &[&str], name: &str) -> Result<Vec<f64>, String> {
    let joined = tokens.join(" ");
    let open = joined
        .find('(')
        .ok_or_else(|| format!("{name}: missing ("))?;
    let close = joined
        .rfind(')')
        .ok_or_else(|| format!("{name}: missing )"))?;
    joined[open + 1..close]
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .map(|t| num(t, name))
        .collect()
}

fn source(tokens: &[&str], name: &str) -> Result<(Waveform, f64), String> {
    // Separate an "AC <magnitude>" tail from the waveform.
    let (wave_tokens, ac) = match tokens.iter().position(|t| t.eq_ignore_ascii_case("ac")) {
        Some(i) => (
            &tokens[..i],
            num(tokens.get(i + 1).copied().unwrap_or("1"), name)?,
        ),
        None => (tokens, 0.0),
    };
    let head = wave_tokens
        .first()
        .map(|t| t.to_ascii_uppercase())
        .unwrap_or_default();
    let wave = if head.starts_with("PULSE") {
        let a = call_args(wave_tokens, name)?;
        let get = |i: usize| a.get(i).copied().unwrap_or(0.0);
        Waveform::Pulse {
            v1: get(0),
            v2: get(1),
            delay: get(2),
            rise: get(3),
            fall: get(4),
            width: get(5),
            period: get(6),
        }
    } else if head.starts_with("SIN") {
        let a = call_args(wave_tokens, name)?;
        let get = |i: usize| a.get(i).copied().unwrap_or(0.0);
        Waveform::Sine {
            offset: get(0),
            amplitude: get(1),
            frequency: get(2),
            delay: get(3),
        }
    } else if head.starts_with("PWL") {
        let a = call_args(wave_tokens, name)?;
        if a.len() < 2 || a.len() % 2 != 0 {
            return Err(format!("{name}: PWL needs time/value pairs"));
        }
        let points: Vec<(f64, f64)> = a.chunks(2).map(|p| (p[0], p[1])).collect();
        if points.windows(2).any(|w| w[1].0 < w[0].0) {
            return Err(format!("{name}: PWL times must not decrease"));
        }
        Waveform::Pwl(points)
    } else if head == "DC" {
        Waveform::Dc(num(wave_tokens.get(1).copied().unwrap_or("0"), name)?)
    } else if wave_tokens.is_empty() {
        Waveform::Dc(0.0)
    } else {
        Waveform::Dc(num(wave_tokens[0], name)?)
    };
    Ok((wave, ac))
}

fn model(line: &str) -> Result<(String, ModelCard), String> {
    // .model NAME TYPE(params) or .model NAME TYPE params
    let rest = line[6..].trim();
    let mut parts = rest.splitn(2, char::is_whitespace);
    let name = parts
        .next()
        .ok_or("model without a name")?
        .to_ascii_lowercase();
    let body = parts.next().ok_or("model without a type")?.trim();
    let (kind, params) = match body.find('(') {
        Some(i) => (
            body[..i].trim(),
            body[i + 1..].trim_end().trim_end_matches(')'),
        ),
        None => body.split_once(char::is_whitespace).unwrap_or((body, "")),
    };
    let mut map = HashMap::new();
    for token in params
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
    {
        let (k, v) = token
            .split_once('=')
            .ok_or_else(|| format!("model {name}: {token:?} is not name=value"))?;
        map.insert(
            k.to_ascii_lowercase(),
            num(v, &format!("model {name} {k}"))?,
        );
    }
    Ok((
        name,
        ModelCard {
            kind: kind.to_ascii_lowercase(),
            params: map,
        },
    ))
}

pub fn parse(text: &str) -> Result<Netlist, String> {
    let mut cards = Vec::new();
    let mut models = HashMap::new();
    let mut analysis = None;
    let mut save_currents = false;
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        // The first line of a SPICE deck is its title.
        if index == 0 || line.is_empty() || line.starts_with('*') {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if lower.starts_with(".model") {
            let (name, card) = model(line)?;
            models.insert(name, card);
            continue;
        }
        if lower == ".end" {
            break;
        }
        if lower.starts_with(".options") || lower.starts_with(".option") {
            save_currents |= lower.contains("savecurrents");
            continue;
        }
        if lower.starts_with('.') {
            let set = |a: Analysis| -> Result<Option<Analysis>, String> {
                if analysis.is_some() {
                    return Err("only one analysis per netlist".into());
                }
                Ok(Some(a))
            };
            let arg = |i: usize| -> Result<f64, String> {
                num(
                    tokens
                        .get(i)
                        .copied()
                        .ok_or_else(|| format!("{line}: missing argument"))?,
                    line,
                )
            };
            analysis = match tokens[0].to_ascii_lowercase().as_str() {
                ".op" => set(Analysis::Op)?,
                ".dc" => set(Analysis::Dc {
                    source: tokens
                        .get(1)
                        .ok_or(".dc without a source")?
                        .to_ascii_lowercase(),
                    start: arg(2)?,
                    stop: arg(3)?,
                    step: arg(4)?,
                })?,
                ".ac" => {
                    if !tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("dec")) {
                        return Err("only .ac dec is supported".into());
                    }
                    set(Analysis::Ac {
                        points_per_decade: arg(2)? as u32,
                        start: arg(3)?,
                        stop: arg(4)?,
                    })?
                }
                ".tran" => set(Analysis::Tran {
                    step: arg(1)?,
                    stop: arg(2)?,
                    start: if tokens.len() > 3 { arg(3)? } else { 0.0 },
                })?,
                other => return Err(format!("unsupported control line {other}")),
            };
            continue;
        }
        let name = tokens[0].to_ascii_lowercase();
        let node = |i: usize| -> Result<String, String> {
            tokens
                .get(i)
                .map(|t| t.to_ascii_lowercase())
                .ok_or_else(|| format!("{name}: missing node {i}"))
        };
        let two = || -> Result<[String; 2], String> { Ok([node(1)?, node(2)?]) };
        let value = || {
            num(
                tokens
                    .get(3)
                    .copied()
                    .ok_or_else(|| format!("{name}: missing value"))?,
                &name,
            )
        };
        let card = match name.as_bytes()[0] {
            b'r' => Card::Resistor {
                nodes: two()?,
                value: value()?,
                name,
            },
            b'c' => Card::Capacitor {
                nodes: two()?,
                value: value()?,
                name,
            },
            b'l' => Card::Inductor {
                nodes: two()?,
                value: value()?,
                name,
            },
            b'v' => {
                let (wave, ac) = source(&tokens[3..], &name)?;
                Card::Voltage {
                    nodes: two()?,
                    wave,
                    ac,
                    name,
                }
            }
            b'i' => {
                let (wave, ac) = source(&tokens[3..], &name)?;
                Card::Current {
                    nodes: two()?,
                    wave,
                    ac,
                    name,
                }
            }
            b'd' => Card::Diode {
                nodes: two()?,
                model: node(3)?,
                name,
            },
            b'q' => Card::Bjt {
                nodes: [node(1)?, node(2)?, node(3)?],
                model: node(4)?,
                name,
            },
            b'm' => Card::Mosfet {
                nodes: [node(1)?, node(2)?, node(3)?, node(4)?],
                model: node(5)?,
                name,
            },
            _ => return Err(format!("unsupported element {}", tokens[0])),
        };
        cards.push(card);
    }
    Ok(Netlist {
        cards,
        models,
        analysis: analysis.ok_or("no analysis (.op, .dc, .ac or .tran)")?,
        save_currents,
    })
}
