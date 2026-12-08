use super::*;

fn style() -> Style {
    Style {
        size: [10.0, 10.0],
        thickness: 1.5,
        italic: false,
        mirrored: false,
        angle: 0.0,
        horizontal_justify: -1,
        vertical_justify: -1,
    }
}

fn bounds(strokes: &[Stroke]) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in strokes.iter().flat_map(|s| &s.points) {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    b
}

#[test]
fn both_fonts_load() {
    let glyphs = &fonts().glyphs;
    // Every printable ASCII character comes from Hershey.
    for c in ' '..='~' {
        assert!(glyphs.contains_key(&c), "{c:?}");
    }
    for c in [
        'あ', 'ア', 'ｱ', '電', '源', '漢', '鴎', 'Ω', 'µ', '°', '±', '€', 'Д', '〜', '～', '－',
        '−',
    ] {
        assert!(glyphs.contains_key(&c), "{c:?}");
    }
    assert!(glyphs.len() > 6_800, "{}", glyphs.len());
    assert_eq!(unsupported("USB-C\n電源 5V±5% 10µF Ω"), Vec::<char>::new());
    assert_eq!(unsupported("😀 ok 😀"), vec!['😀']);
}

#[test]
fn a_capital_is_one_text_height_tall_and_sits_on_the_baseline() {
    // Top-left anchored: the baseline is one height below the anchor.
    let s = strokes("H", [100.0, 200.0], &style()).unwrap();
    let b = bounds(&s);
    assert!(
        (b[1] - 200.0).abs() < 1e-9 && (b[3] - 210.0).abs() < 1e-9,
        "{b:?}"
    );
    assert!(s.iter().all(|s| s.width == 1.5));
    // A kanji is about as tall, reaching a little below the baseline.
    let k = bounds(&strokes("電", [0.0, 0.0], &style()).unwrap());
    assert!(
        k[1] > -2.0 && k[1] < 1.0 && k[3] > 9.5 && k[3] < 11.5,
        "{k:?}"
    );
}

#[test]
fn justification_mirroring_and_rotation_turn_about_the_anchor() {
    let centred = Style {
        horizontal_justify: 0,
        vertical_justify: 0,
        ..style()
    };
    let b = bounds(&strokes("HH", [0.0, 0.0], &centred).unwrap());
    assert!(
        (b[0] + b[2]).abs() < 1.0 && (b[1] + b[3]).abs() < 2.5,
        "{b:?}"
    );
    let plain = strokes("Hi", [0.0, 0.0], &style()).unwrap();
    let mirrored = strokes(
        "Hi",
        [0.0, 0.0],
        &Style {
            mirrored: true,
            ..style()
        },
    )
    .unwrap();
    for (a, m) in plain
        .iter()
        .flat_map(|s| &s.points)
        .zip(mirrored.iter().flat_map(|s| &s.points))
    {
        assert_eq!([-a[0], a[1]], [m[0] + 0.0, m[1]]);
    }
    // KiCad's +90° reads bottom to top: the baseline direction points up.
    let turned = strokes(
        "Hi",
        [0.0, 0.0],
        &Style {
            angle: 90.0,
            ..style()
        },
    )
    .unwrap();
    for (a, t) in plain
        .iter()
        .flat_map(|s| &s.points)
        .zip(turned.iter().flat_map(|s| &s.points))
    {
        assert!(
            (t[0] - a[1]).abs() < 1e-5 && (t[1] + a[0]).abs() < 1e-5,
            "{a:?} {t:?}"
        );
    }
}

#[test]
fn lines_are_spaced_and_italic_slants_right() {
    let two = bounds(&strokes("H\nH", [0.0, 0.0], &style()).unwrap());
    assert!(
        (two[3] - (10.0 + 10.0 * 1.68 * 0.9583)).abs() < 1e-4,
        "{two:?}"
    );
    let upright = bounds(&strokes("I", [0.0, 0.0], &style()).unwrap());
    let italic = bounds(
        &strokes(
            "I",
            [0.0, 0.0],
            &Style {
                italic: true,
                ..style()
            },
        )
        .unwrap(),
    );
    assert!(
        (italic[2] - upright[2] - 10.0 / 8.0).abs() < 1e-4,
        "{upright:?} {italic:?}"
    );
}

#[test]
fn unsupported_characters_are_refused_or_replaced() {
    assert_eq!(strokes("a😀", [0.0, 0.0], &style()), Err(vec!['😀']));
    let replaced = strokes_replacing("a😀", [0.0, 0.0], &style(), '?');
    let question = strokes("a?", [0.0, 0.0], &style()).unwrap();
    assert_eq!(replaced, question);
}

/// Draw a sample sheet for a visual check of both fonts.
#[test]
#[ignore = "writes STROKE_TEXT_SVG"]
fn sample_sheet() {
    let path = std::env::var("STROKE_TEXT_SVG").unwrap();
    let lines = [
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789",
        "abcdefghijklmnopqrstuvwxyz !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~",
        "USB-C 電源 5V±5% 10µF 4k7Ω 25°C €",
        "あいうえお アイウエオ ｱｲｳｴｵ 漢字 鴎外 ΑΒΓΔ АБВГД",
    ];
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-10 -10 1100 260" width="1100" height="260"><rect x="-10" y="-10" width="1100" height="260" fill="white"/>"#,
    );
    for (i, line) in lines.iter().enumerate() {
        let st = Style {
            size: [24.0, 24.0],
            thickness: 2.0,
            ..style()
        };
        for s in strokes(line, [0.0, 60.0 * i as f64], &st).unwrap() {
            let pts: Vec<String> = s
                .points
                .iter()
                .map(|p| format!("{:.2},{:.2}", p[0], p[1]))
                .collect();
            svg.push_str(&format!(r#"<polyline points="{}" fill="none" stroke="black" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#, pts.join(" "), s.width));
        }
    }
    svg.push_str("</svg>");
    std::fs::write(path, svg).unwrap();
}

#[test]
fn markup_draws_overbars_and_scripts() {
    let plain = strokes("RESET", [0.0, 0.0], &style()).unwrap();
    let barred = strokes("~{RESET}", [0.0, 0.0], &style()).unwrap();
    assert_eq!(barred.len(), plain.len() + 1);
    assert_eq!(&barred[..plain.len()], &plain[..]);
    let bar = barred.last().unwrap();
    assert_eq!(bar.points.len(), 2);
    // Above the cap height (10 units down from the anchor is the baseline).
    assert!((bar.points[0][1] - (10.0 - 12.3)).abs() < 1e-6, "{bar:?}");
    // A subscript is smaller and lowered; an unclosed group stays literal.
    let sub = bounds(&strokes("V_{CC}", [0.0, 0.0], &style()).unwrap());
    assert!(sub[3] > 10.0, "{sub:?}");
    assert_eq!(
        unsupported("~{RESET} V_{CC} 2^{n} ~{open"),
        Vec::<char>::new()
    );
    let literal = strokes("~{open", [0.0, 0.0], &style()).unwrap();
    assert!(literal.len() > strokes("open", [0.0, 0.0], &style()).unwrap().len());
}
