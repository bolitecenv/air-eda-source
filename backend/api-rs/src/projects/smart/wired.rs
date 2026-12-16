//! Compact empty channels without changing the order of terminals or junctions.
//! Route shortcuts may remove detours but cannot gain or lose contact points.
use super::*;
use crate::sheet::{connectivity::on_wire, router::Point, Sheet};

#[derive(Default)]
struct Axis(Vec<(f64, f64)>);
impl Axis {
    fn reserve(&mut self, lo: f64, hi: f64) {
        self.0.push((lo, hi));
    }
    fn finish(&mut self) {
        self.0.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut last = None;
        let mut cuts = vec![];
        for (lo, hi) in &self.0 {
            if let Some(end) = last {
                let shrink: f64 = (*lo - end - 80.) / 20.;
                if shrink >= 1. {
                    cuts.push((*lo, shrink.floor() * 20.));
                }
            }
            last = Some(last.map_or(*hi, |x: f64| x.max(*hi)));
        }
        self.0 = cuts;
    }
    fn map(&self, x: f64) -> f64 {
        x - self
            .0
            .iter()
            .filter(|(start, _)| *start <= x)
            .map(|(_, cut)| cut)
            .sum::<f64>()
    }
}

fn length(w: &SchematicWire) -> f64 {
    w.points
        .windows(2)
        .map(|p| (p[0].x - p[1].x).abs() + (p[0].y - p[1].y).abs())
        .sum()
}
fn point(p: WirePoint) -> Point {
    Point { x: p.x, y: p.y }
}
fn spans(a: f64, b: f64, c: f64, d: f64) -> bool {
    a.min(b) < c.max(d) && c.min(d) < a.max(b)
}
fn crosses(a: &[WirePoint], b: &[WirePoint]) -> bool {
    let (p, q, r, s) = (a[0], a[1], b[0], b[1]);
    if p.x == q.x && r.y == s.y {
        return p.x > r.x.min(s.x)
            && p.x < r.x.max(s.x)
            && r.y > p.y.min(q.y)
            && r.y < p.y.max(q.y);
    }
    if p.y == q.y && r.x == s.x {
        return crosses(b, a);
    }
    false
}
fn crossing_count(wires: &[SchematicWire]) -> usize {
    let mut count = 0;
    for (i, w) in wires.iter().enumerate() {
        for a in w.points.windows(2) {
            for b in wires[..i].iter().flat_map(|w| w.points.windows(2)) {
                count += usize::from(crosses(a, b))
            }
        }
    }
    count
}

fn shortcut(
    index: usize,
    wires: &[SchematicWire],
    pins: &[Point],
    boxes: &[(f64, f64, f64, f64)],
) -> Option<SchematicWire> {
    let w = &wires[index];
    if w.points.len() < 3 {
        return None;
    }
    let a = *w.points.first()?;
    let b = *w.points.last()?;
    if a == b {
        return None;
    }
    let mut options = vec![];
    if a.x == b.x || a.y == b.y {
        options.push(vec![a, b])
    } else {
        options.push(vec![a, WirePoint { x: a.x, y: b.y }, b]);
        options.push(vec![a, WirePoint { x: b.x, y: a.y }, b]);
    }
    let other = || {
        wires
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, v)| v)
    };
    let touches = |p: Point, c: &SchematicWire| on_wire(p, w) == on_wire(p, c);
    'path: for points in options {
        let c = SchematicWire {
            id: w.id.clone(),
            points,
        };
        if c.points.len() >= w.points.len() || length(&c) >= length(w) {
            continue;
        }
        if pins.iter().any(|p| !touches(*p, &c)) {
            continue;
        }
        for line in other() {
            if line.points.iter().any(|p| !touches(point(*p), &c)) {
                continue 'path;
            }
            for p in &w.points {
                if on_wire(point(*p), line) && !on_wire(point(*p), &c) {
                    continue 'path;
                }
            }
        }
        for pair in c.points.windows(2) {
            let (p, q) = (pair[0], pair[1]);
            for &(l, t, r, d) in boxes {
                // Symbol cells include their pin stubs. An exit already
                // traversed by the original wire may be reused, but no new
                // segment may be introduced inside the cell.
                let horizontal = p.y == q.y;
                let interval = if horizontal && p.y > t && p.y < d {
                    Some((p.x.min(q.x).max(l), p.x.max(q.x).min(r)))
                } else if !horizontal && p.x > l && p.x < r {
                    Some((p.y.min(q.y).max(t), p.y.max(q.y).min(d)))
                } else {
                    None
                };
                if let Some((lo, hi)) = interval {
                    if hi > lo
                        && !w.points.windows(2).any(|orig| {
                            let (u, v) = (orig[0], orig[1]);
                            if horizontal {
                                u.y == p.y && v.y == p.y && u.x.min(v.x) <= lo && u.x.max(v.x) >= hi
                            } else {
                                u.x == p.x && v.x == p.x && u.y.min(v.y) <= lo && u.y.max(v.y) >= hi
                            }
                        })
                    {
                        continue 'path;
                    }
                }
            }
            for run in other().flat_map(|v| v.points.windows(2)) {
                let (r, s) = (run[0], run[1]);
                if crosses(pair, run)
                    || (p.x == q.x && p.x == r.x && p.x == s.x && spans(p.y, q.y, r.y, s.y))
                    || (p.y == q.y && p.y == r.y && p.y == s.y && spans(p.x, q.x, r.x, s.x))
                {
                    continue 'path;
                }
            }
        }
        return Some(c);
    }
    None
}

pub(super) fn plan_wires(
    m: &SchematicModule,
    h: &HierarchySheetDto,
    sheet: &Sheet,
    mut tiles: Vec<Tile>,
    mut report: Value,
) -> Result<(Value, Option<ChangeSetOperation>), String> {
    let l = &m.layout;
    let mut x = Axis::default();
    let mut y = Axis::default();
    let mut pins = vec![];
    let mut boxes = vec![];
    for (a, b, c, d) in sheet
        .components
        .iter()
        .filter_map(|c| c.bounds.map(|b| (b.left, b.top, b.right, b.bottom)))
        .chain(
            h.instances
                .iter()
                .map(|i| (i.x, i.y, i.x + i.width, i.y + i.height)),
        )
    {
        x.reserve(a - 20., c + 20.);
        y.reserve(b - 40., d + 20.);
        boxes.push((a, b, c, d));
    }
    // Origins of rotated symbols can lie outside their visible bounds.
    for p in l.components.values() {
        x.reserve(p.x, p.x);
        y.reserve(p.y, p.y);
    }
    for p in &sheet.pins {
        pins.push(Point { x: p.x, y: p.y })
    }
    for i in &h.instances {
        for p in &i.ports {
            pins.push(Point { x: p.x, y: p.y })
        }
    }
    for t in &h.terminals {
        pins.push(Point { x: t.x, y: t.y })
    }
    for n in &h.net_labels {
        pins.push(Point { x: n.x, y: n.y });
        let extent = text(&n.net);
        if l.label_mirrors.contains(&n.key) {
            x.reserve(n.x - extent, n.x)
        } else {
            x.reserve(n.x, n.x + extent)
        }
    }
    for p in &pins {
        x.reserve(p.x, p.x);
        y.reserve(p.y, p.y)
    }
    // Anchored notes and frames stay exactly where drawn.
    for note in l.annotations.values() {
        match note {
            SheetAnnotation::Rect {
                x: a,
                y: b,
                width,
                height,
                ..
            } => {
                x.reserve(f64::NEG_INFINITY, *a + width);
                y.reserve(f64::NEG_INFINITY, *b + height);
            }
            SheetAnnotation::Text {
                x: a,
                y: b,
                font_size,
                text,
                ..
            } => {
                x.reserve(
                    f64::NEG_INFINITY,
                    *a + font_size * text.chars().count() as f64,
                );
                y.reserve(f64::NEG_INFINITY, *b + font_size);
            }
            SheetAnnotation::Wire { points, .. } => {
                for p in points {
                    x.reserve(f64::NEG_INFINITY, p.x);
                    y.reserve(f64::NEG_INFINITY, p.y);
                }
            }
        }
    }
    let mut wires = l.wires.clone();
    if wires.iter().any(|w| {
        w.points
            .windows(2)
            .any(|p| p[0].x != p[1].x && p[0].y != p[1].y)
    }) {
        report["skipped"] = json!("diagonal wire");
        return Ok((report, None));
    }
    for i in 0..wires.len() {
        if let Some(new) = shortcut(i, &wires, &pins, &boxes) {
            wires[i] = new;
        }
    }
    for p in wires.iter().flat_map(|w| &w.points) {
        x.reserve(p.x, p.x);
        y.reserve(p.y, p.y)
    }
    x.finish();
    y.finish();
    let mut layout = l.clone();
    for p in layout.components.values_mut() {
        p.x = x.map(p.x);
        p.y = y.map(p.y)
    }
    for p in layout.instances.values_mut() {
        p.x = x.map(p.x);
        p.y = y.map(p.y)
    }
    for t in &h.terminals {
        layout
            .labels
            .insert(t.key.clone(), WirePoint { x: t.x, y: t.y });
    }
    for (k, p) in &mut layout.labels {
        if !k.starts_with("instance-port:") {
            p.x = x.map(p.x);
            p.y = y.map(p.y)
        }
    }
    for p in wires.iter_mut().flat_map(|w| &mut w.points) {
        p.x = x.map(p.x);
        p.y = y.map(p.y)
    }
    for t in &mut tiles {
        t.x = x.map(t.x);
        t.y = y.map(t.y)
    }
    let stats = |lines: &[SchematicWire]| json!({"length":lines.iter().map(length).sum::<f64>(),"vertices":lines.iter().map(|l|l.points.len()).sum::<usize>(),"crossings":crossing_count(lines)});
    report["routing_before"] = stats(&l.wires);
    report["routing_after"] = stats(&wires);
    report["after"] = metrics(&tiles, l.page.as_ref());
    if wires
        .iter()
        .zip(&l.wires)
        .all(|(a, b)| a.points == b.points)
        && x.0.is_empty()
        && y.0.is_empty()
    {
        report["skipped"] = json!("no safe wire improvement");
        return Ok((report, None));
    }
    Ok((
        report,
        Some(ChangeSetOperation::PatchModuleLayout {
            module_id: m.id.clone(),
            components: Some(layout.components),
            instances: Some(layout.instances),
            labels: Some(layout.labels),
            wires: Some(wires),
            page: None,
            label_nets: None,
            label_mirrors: None,
            annotations: None,
            routes: None,
            wire_links: None,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(points: &[(f64, f64)]) -> SchematicWire {
        SchematicWire {
            id: "a".into(),
            points: points.iter().map(|&(x, y)| WirePoint { x, y }).collect(),
        }
    }
    #[test]
    fn removes_detour_but_keeps_taps_and_avoids_unrelated_pins() {
        let w = wire(&[(0., 0.), (0., 40.), (120., 40.), (120., 0.)]);
        assert_eq!(
            shortcut(0, std::slice::from_ref(&w), &[], &[])
                .unwrap()
                .points
                .len(),
            2
        );
        assert!(shortcut(0, std::slice::from_ref(&w), &[Point { x: 40., y: 0. }], &[]).is_none());
        assert!(shortcut(0, &[w, wire(&[(60., 40.), (60., 80.)])], &[], &[]).is_none());
    }
    #[test]
    fn reuses_pin_exits_and_keeps_a_mid_segment_branch() {
        let wires = [
            wire(&[
                (0., 0.),
                (40., 0.),
                (40., 80.),
                (80., 80.),
                (80., 0.),
                (120., 0.),
                (160., 0.),
            ]),
            wire(&[(120., 0.), (120., 60.)]),
        ];
        let boxes = [(-40., -20., 20., 20.), (140., -20., 200., 20.)];
        let result = shortcut(0, &wires, &[], &boxes).unwrap();
        assert_eq!(result.points.len(), 2);
        assert!(on_wire(Point { x: 120., y: 0. }, &result));
        assert!(shortcut(0, &wires, &[], &[(50., -10., 70., 20.)]).is_none());
    }
    #[test]
    fn compact_only_clear_channels() {
        let mut axis = Axis::default();
        axis.reserve(0., 140.);
        axis.reserve(500., 640.);
        axis.finish();
        assert_eq!(axis.map(140.), 140.);
        assert_eq!(axis.map(500.), 220.);
        assert_eq!(axis.map(640.), 360.);
    }
}
