//! Board text drawn as pen strokes.
//!
//! Two stroke fonts are combined: the Hershey Roman Simplex font for ASCII,
//! and KST32B for everything else it covers (kana, kanji, JIS symbols, Greek,
//! Cyrillic, ISO 8859-15). See `data/NOTICE.md` for their sources and terms.
//!
//! Layout follows the board conventions used for KiCad text, so imported text
//! keeps its size, placement and alignment:
//! - the text height is the cap height;
//! - lines are 1.68 × 0.9583 heights apart;
//! - italic slants by 1/8;
//! - mirroring and rotation turn about the anchor.
//!
//! The glyph shapes are those of these fonts, not KiCad's own font.
//! Coordinates are board canvas units (0.1 mm), y pointing down, and are
//! rounded to the nanometre.
use std::collections::HashMap;
use std::sync::OnceLock;

mod jis_unicode;

/// Names the font set in saved geometry, so later changes are detectable.
pub const ENGINE: &str = "AIR-eda stroke text 1 (Hershey Roman Simplex + KST32B 3.000)";

const HERSHEY_ROMAN_SIMPLEX: &str = include_str!("../data/hershey/rowmans.jhf");
const KST32B: &[u8] = include_bytes!("../data/kst32b/KST32B.TXT");

/// Interline pitch as a multiple of the text height.
const INTERLINE: f64 = 1.68 * 0.9583;
/// Horizontal shift per unit of height for italic text.
const ITALIC_TILT: f64 = 1.0 / 8.0;
/// Height of the first line's block, as a multiple of the text height, used
/// for centre and bottom alignment.
const FIRST_LINE_BLOCK: f64 = 1.17;
/// Tab stops every this many space widths.
const TAB_COLUMNS: f64 = 4.0;

/// One glyph in em units: x from 0 (left side), y from the baseline (negative
/// up); one em is the text height (cap height).
#[derive(Clone, Debug)]
struct Glyph {
    advance: f64,
    strokes: Vec<Vec<(f64, f64)>>,
}

struct Fonts {
    glyphs: HashMap<char, Glyph>,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut glyphs = kst32b();
        // Hershey takes precedence for ASCII: it is the better Latin face.
        glyphs.extend(hershey());
        Fonts { glyphs }
    })
}

/// Hershey Roman Simplex: one glyph per line for U+0020..=U+007F. Coordinates
/// are characters offset from 'R'; the cap height runs from -12 to 9 (baseline).
fn hershey() -> HashMap<char, Glyph> {
    const EM: f64 = 21.0;
    const BASELINE: f64 = 9.0;
    let mut out = HashMap::new();
    for (index, line) in HERSHEY_ROMAN_SIMPLEX.lines().enumerate() {
        let Some(ch) = char::from_u32(32 + index as u32) else {
            continue;
        };
        let bytes = line.as_bytes();
        if bytes.len() < 10 {
            continue;
        }
        let data = &bytes[8..];
        let left = f64::from(data[0]) - f64::from(b'R');
        let right = f64::from(data[1]) - f64::from(b'R');
        let mut strokes: Vec<Vec<(f64, f64)>> = vec![Vec::new()];
        for pair in data[2..].as_chunks::<2>().0 {
            if pair == b" R" {
                strokes.push(Vec::new());
                continue;
            }
            let x = (f64::from(pair[0]) - f64::from(b'R') - left) / EM;
            let y = (f64::from(pair[1]) - f64::from(b'R') - BASELINE) / EM;
            strokes.last_mut().unwrap().push((x, y));
        }
        strokes.retain(|s| s.len() >= 2);
        out.insert(
            ch,
            Glyph {
                advance: (right - left) / EM,
                strokes,
            },
        );
    }
    out
}

/// The Unicode characters of a KST32B address.
fn kst_characters(address: u32) -> Vec<char> {
    let one = |c: u32| char::from_u32(c).into_iter().collect::<Vec<_>>();
    match address {
        0x0020..=0x007E => one(address),
        // Half-width katakana.
        0x00A1..=0x00DF => one(0xFF61 + (address - 0x00A1)),
        // ISO 8859-15, stored at 0x1A20 + (byte - 0xA0).
        0x1A20..=0x1A7F => {
            let byte = 0xA0 + (address - 0x1A20);
            one(match byte {
                0xA4 => 0x20AC,
                0xA6 => 0x0160,
                0xA8 => 0x0161,
                0xB4 => 0x017D,
                0xB8 => 0x017E,
                0xBC => 0x0152,
                0xBD => 0x0153,
                0xBE => 0x0178,
                b => b,
            })
        }
        _ => jis_unicode::JIS_TO_UNICODE
            .binary_search_by_key(&(address as u16), |(jis, _)| *jis)
            .map(|i| vec![jis_unicode::JIS_TO_UNICODE[i].1])
            .unwrap_or_default(),
    }
}

/// KST32B in its CSF/1 format: each record is a hexadecimal address, a space
/// and one byte per command on a 30 x 32 grid (y up, baseline 3, cap top 28).
fn kst32b() -> HashMap<char, Glyph> {
    const EM: f64 = 25.0;
    const BASELINE: f64 = 3.0;
    let mut out = HashMap::new();
    for line in KST32B.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.len() < 6 || line[4] != b' ' || !line[..4].iter().all(u8::is_ascii_hexdigit) {
            continue;
        }
        let address = u32::from_str_radix(std::str::from_utf8(&line[..4]).unwrap(), 16).unwrap();
        let wide = !matches!(address, 0x0020..=0x00FF | 0x1A20..=0x1A7F);
        let (mut x, mut y) = (0i32, 0i32);
        // "Next X" sets the X that the following Y command goes to.
        let mut next_x: Option<i32> = None;
        let mut strokes: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut drawing = false;
        let point = |x: i32, y: i32| (f64::from(x) / EM, -(f64::from(y) - BASELINE) / EM);
        let mut draw = |from: (i32, i32), to: (i32, i32), drawing: &mut bool| {
            if !*drawing {
                strokes.push(vec![point(from.0, from.1)]);
                *drawing = true;
            }
            strokes.last_mut().unwrap().push(point(to.0, to.1));
        };
        for &b in &line[5..] {
            match b {
                0x20 => break,
                // Move to X = 0..=29.
                0x21..=0x26 | 0x28..=0x3F => {
                    x = if b <= 0x26 {
                        i32::from(b - 0x21)
                    } else {
                        i32::from(b - 0x28) + 6
                    };
                    drawing = false;
                }
                // Draw to X = 0..=29.
                0x40..=0x5B | 0x5E..=0x5F => {
                    let to = if b <= 0x5B {
                        i32::from(b - 0x40)
                    } else {
                        i32::from(b - 0x5E) + 28
                    };
                    draw((x, y), (to, y), &mut drawing);
                    x = to;
                }
                // Next X = 0..=29.
                0x60..=0x7D => next_x = Some(i32::from(b - 0x60)),
                // Move to Y = 0..=31.
                0x7E | 0xA1..=0xBF => {
                    x = next_x.take().unwrap_or(x);
                    y = if b == 0x7E {
                        0
                    } else {
                        i32::from(b - 0xA1) + 1
                    };
                    drawing = false;
                }
                // Draw to Y = 0..=31.
                0xC0..=0xDF => {
                    let to = (next_x.take().unwrap_or(x), i32::from(b - 0xC0));
                    draw((x, y), to, &mut drawing);
                    (x, y) = to;
                }
                // Reserved bytes end the record.
                _ => break,
            }
        }
        strokes.retain(|s| s.len() >= 2);
        let glyph = Glyph {
            advance: if wide { 30.0 } else { 15.0 } / EM,
            strokes,
        };
        for ch in kst_characters(address) {
            out.entry(ch).or_insert_with(|| glyph.clone());
        }
    }
    // Common alternative code points for the same JIS character.
    for (alias, base) in [
        ('\u{301C}', '\u{FF5E}'),
        ('\u{FF5E}', '\u{301C}'),
        ('\u{2016}', '\u{2225}'),
        ('\u{2225}', '\u{2016}'),
        ('\u{2212}', '\u{FF0D}'),
        ('\u{FF0D}', '\u{2212}'),
        ('\u{2014}', '\u{2015}'),
        ('\u{2015}', '\u{2014}'),
        ('\u{00A2}', '\u{FFE0}'),
        ('\u{00A3}', '\u{FFE1}'),
        ('\u{00AC}', '\u{FFE2}'),
        ('\u{2126}', '\u{03A9}'),
        ('\u{00B5}', '\u{03BC}'),
    ] {
        if !out.contains_key(&alias) {
            if let Some(g) = out.get(&base).cloned() {
                out.insert(alias, g);
            }
        }
    }
    out
}

/// How a text is placed. Sizes are canvas units; the angle follows the KiCad
/// convention (degrees, counter-clockwise on screen).
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// [width, height] of a character.
    pub size: [f64; 2],
    pub thickness: f64,
    pub italic: bool,
    pub mirrored: bool,
    pub angle: f64,
    /// -1 left, 0 centre, 1 right.
    pub horizontal_justify: i32,
    /// -1 top, 0 centre, 1 bottom.
    pub vertical_justify: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<[f64; 2]>,
    pub width: f64,
}

/// Characters of `text` that neither font draws (line breaks, tabs and
/// spaces are always supported).
pub fn unsupported(text: &str) -> Vec<char> {
    let fonts = fonts();
    let mut missing: Vec<char> = text
        .split('\n')
        .flat_map(markup)
        .map(|(c, _)| c)
        .filter(|c| !matches!(c, '\r' | '\t' | ' ') && !fonts.glyphs.contains_key(c))
        .collect();
    missing.sort_unstable();
    missing.dedup();
    missing
}

/// The strokes of `text` anchored at `anchor`, or the characters that cannot
/// be drawn.
pub fn strokes(text: &str, anchor: [f64; 2], style: &Style) -> Result<Vec<Stroke>, Vec<char>> {
    let missing = unsupported(text);
    if !missing.is_empty() {
        return Err(missing);
    }
    Ok(layout(text, anchor, style, None))
}

/// Like [`strokes`], drawing each unsupported character as `replacement`.
pub fn strokes_replacing(
    text: &str,
    anchor: [f64; 2],
    style: &Style,
    replacement: char,
) -> Vec<Stroke> {
    layout(text, anchor, style, Some(replacement))
}

fn nm(v: f64) -> f64 {
    (v * 100_000.0).round() / 100_000.0
}

/// How a character is set by text markup.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Plain,
    /// `~{...}`: drawn with a bar over it.
    Overbar,
    /// `_{...}`: smaller and lowered.
    Subscript,
    /// `^{...}`: smaller and raised.
    Superscript,
}

/// Split a line into characters and their markup. An unclosed group is kept
/// as literal text.
fn markup(line: &str) -> Vec<(char, Mark)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let mark = match (chars[i], chars.get(i + 1)) {
            ('~', Some('{')) => Some(Mark::Overbar),
            ('_', Some('{')) => Some(Mark::Subscript),
            ('^', Some('{')) => Some(Mark::Superscript),
            _ => None,
        };
        if let Some(mark) = mark {
            if let Some(close) = chars[i + 2..].iter().position(|c| *c == '}') {
                out.extend(chars[i + 2..i + 2 + close].iter().map(|c| (*c, mark)));
                i += close + 3;
                continue;
            }
        }
        out.push((chars[i], Mark::Plain));
        i += 1;
    }
    out
}

/// Sub- and superscripts are this much smaller.
const SCRIPT_SIZE: f64 = 0.8;
/// Their baseline shift, in units of the reduced height (down is positive).
const SUBSCRIPT_SHIFT: f64 = 0.15;
const SUPERSCRIPT_SHIFT: f64 = -0.35;
/// Overbars sit this many heights above the baseline, trimmed at both ends.
const OVERBAR_HEIGHT: f64 = 1.23;
const OVERBAR_TRIM: f64 = 0.1;

fn layout(text: &str, anchor: [f64; 2], style: &Style, replacement: Option<char>) -> Vec<Stroke> {
    let fonts = fonts();
    let [width, height] = style.size;
    let space = fonts.glyphs.get(&' ').map_or(0.0, |g| g.advance);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let interline = height * INTERLINE;
    let block = height * FIRST_LINE_BLOCK + interline * (lines.len().saturating_sub(1)) as f64;
    let mut baseline = height
        - match style.vertical_justify {
            v if v < 0 => 0.0,
            0 => block / 2.0,
            _ => block,
        };
    let (sin, cos) = style.angle.to_radians().sin_cos();
    let place = |x: f64, y: f64| {
        let x = if style.mirrored { -x } else { x };
        // KiCad's rotation with y pointing down.
        [
            nm(anchor[0] + x * cos + y * sin),
            nm(anchor[1] - x * sin + y * cos),
        ]
    };
    let mut out = Vec::new();
    for line in lines {
        // Lay the line out first: its width decides the justification.
        let mut cursor = 0.0;
        // (x, glyph, scale, baseline shift, overbar)
        let mut placed: Vec<(f64, &Glyph, f64, f64, bool)> = Vec::new();
        for (ch, mark) in markup(line) {
            if ch == '\t' {
                let column = space * width * TAB_COLUMNS;
                cursor = if column > 0.0 {
                    ((cursor / column).floor() + 1.0) * column
                } else {
                    cursor
                };
                continue;
            }
            let (scale, shift) = match mark {
                Mark::Subscript => (SCRIPT_SIZE, SUBSCRIPT_SHIFT * SCRIPT_SIZE * height),
                Mark::Superscript => (SCRIPT_SIZE, SUPERSCRIPT_SHIFT * SCRIPT_SIZE * height),
                _ => (1.0, 0.0),
            };
            let glyph = fonts
                .glyphs
                .get(&ch)
                .or_else(|| replacement.and_then(|r| fonts.glyphs.get(&r)));
            if let Some(glyph) = glyph {
                placed.push((cursor, glyph, scale, shift, mark == Mark::Overbar));
                cursor += glyph.advance * width * scale;
            }
        }
        let left = match style.horizontal_justify {
            h if h < 0 => 0.0,
            0 => -cursor / 2.0,
            _ => -cursor,
        };
        let slant = |x: f64, y: f64| if style.italic { x - y * ITALIC_TILT } else { x };
        for &(offset, glyph, scale, shift, _) in &placed {
            for stroke in &glyph.strokes {
                let points = stroke
                    .iter()
                    .map(|&(gx, gy)| {
                        let y = gy * height * scale + shift;
                        place(slant(left + offset + gx * width * scale, y), baseline + y)
                    })
                    .collect();
                out.push(Stroke {
                    points,
                    width: style.thickness,
                });
            }
        }
        // One bar over each run of overbarred characters.
        let mut i = 0;
        while i < placed.len() {
            if !placed[i].4 {
                i += 1;
                continue;
            }
            let start = placed[i].0;
            let mut end = start;
            while i < placed.len() && placed[i].4 {
                end = placed[i].0 + placed[i].1.advance * width;
                i += 1;
            }
            let y = -height * OVERBAR_HEIGHT;
            let (a, b) = (
                left + start + OVERBAR_TRIM * width,
                left + end - OVERBAR_TRIM * width,
            );
            out.push(Stroke {
                points: vec![
                    place(slant(a, y), baseline + y),
                    place(slant(b, y), baseline + y),
                ],
                width: style.thickness,
            });
        }
        baseline += interline;
    }
    out
}

#[cfg(test)]
mod tests;
