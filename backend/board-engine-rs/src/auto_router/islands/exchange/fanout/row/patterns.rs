//! Bounded, off-grid fanout patterns. These are candidates, in canvas
//! units, scaled to the local pitch and design rules. A rejected candidate
//! changes neither the fixed prefix nor the working board.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(in super::super) enum Pattern {
    Channel,
    Stagger,
    Corner,
    Inward,
}

// Match opposing rows in a local frame with the first row's pad tips at
// y=0 and the gap in +y. A chain of touching keepouts can leave no raster
// exit even though parallel tracks fit between the rows.
pub(in super::super) fn coupled(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    stage: Pattern,
) -> Vec<Bundle> {
    let c = board_connectivity(p, lib);
    let opens = c
        .open_connections
        .iter()
        .flat_map(|a| [&a.from, &a.to])
        .filter_map(|id| id.rsplit('/').next()?.split_once(':'))
        .collect();
    let pads = resolve_board_pads(p, lib);
    let (routes, _, _) = collect_net_routes(p, lib, None);
    let via = ripup::via_spec_for_routes(p, &routes);
    let r = &p.design_rules;
    propose(&pads, &opens, r, via, stage)
}

fn propose(
    pads: &[BoardPad],
    opens: &BTreeSet<(&str, &str)>,
    r: &DesignRulesConfig,
    via: ViaSpec,
    stage: Pattern,
) -> Vec<Bundle> {
    let spacing = ripup::via_spacing(r, (via.diameter, via.drill), (via.diameter, via.drill));
    let all = rows(pads, opens, spacing);
    let mut out = vec![];
    for a in &all {
        if !a.pins.iter().any(|pin| pin.open) {
            continue;
        }
        let f = a.frame;
        let w = r.min_track_width;
        let mut bundle = (Vec::new(), Vec::new());
        let mut add = |pin: &Pin, path: &[P], hole: bool| {
            let pad = pin.pad;
            if hole {
                let (x, y) = f.world(*path.last().unwrap());
                bundle.1.push(BoardVia {
                    id: String::new(),
                    net_name: pad.net.clone(),
                    diameter: via.diameter,
                    drill: via.drill,
                    x,
                    y,
                    stack: None,
                });
            }
            for pair in path.windows(2) {
                let (x1, y1) = f.world(pair[0]);
                let (x2, y2) = f.world(pair[1]);
                if (x1 - x2).hypot(y1 - y2) > 1e-8 {
                    bundle.0.push(BoardTrace {
                        bulge: 0.0,
                        id: String::new(),
                        net_name: pad.net.clone(),
                        layer: format!("{}_copper", pad.side),
                        width: w,
                        x1,
                        y1,
                        x2,
                        y2,
                    });
                }
            }
        };
        match stage {
            Pattern::Channel => channel(a, &all, r, via, &mut add),
            Pattern::Stagger => stagger(a, r, via, &mut add),
            Pattern::Inward => inward(a, r, via, &mut add),
            Pattern::Corner => corner(a, &all, r, via, &mut add),
        }
        if !bundle.0.is_empty() {
            out.push(bundle)
        }
    }
    out
}

// One representative per contiguous same-net run. Either end of a run
// can leave the row without crossing an adjacent signal.
fn groups(row: &Row) -> Vec<(usize, usize)> {
    let mut g: Vec<(usize, usize)> = vec![];
    for (i, pin) in row.pins.iter().enumerate() {
        if let Some((j, last)) = g.last_mut() {
            if pin.pad.net == row.pins[*j].pad.net {
                *last = i;
                continue;
            }
        }
        g.push((i, i));
    }
    g
}

fn channel(
    a: &Row,
    all: &[Row],
    r: &DesignRulesConfig,
    via: ViaSpec,
    add: &mut impl FnMut(&Pin, &[P], bool),
) {
    let w = r.min_track_width;
    let vr = via.diameter / 2. + r.min_via_pad_clearance;
    let pitch = a.pins[1].pos.0 - a.pins[0].pos.0;
    let f = a.frame;
    let g = groups(a);
    let spacing = ripup::via_spacing(r, (via.diameter, via.drill), (via.diameter, via.drill));
    for b in all {
        if b.frame.normal != (-f.normal.0, -f.normal.1) || b.pins[0].pad.side != a.pins[0].pad.side
        {
            continue;
        }
        let (offset, gap) = f.local(b.frame.origin);
        if gap < 2. * vr
            || gap > 2. * vr + spacing
            || (offset + b.pins[0].pos.0 - a.pins[0].pos.0).abs() > w
        {
            continue;
        }
        let other = groups(b);
        let mid = gap / 2.;
        let lane = w + r.min_clearance;
        // Three lanes on either side, with two central staggered barrels.
        if g.len() != 6
            || other.len() < 2
            || other.len() > 3
            || mid < lane + w / 2. + r.pad_track_clearance(false)
        {
            continue;
        }
        let sep = lane + 0.07 * pitch;
        let ends = [
            a.pins[0].pos.0 - 4. * lane,
            a.pins.last().unwrap().pos.0 + 4. * lane,
        ];
        for (side, sets, dir, edge, dx) in
            [(a, &g[..], 1., 0., 0.), (b, &other[..2], -1., gap, offset)]
        {
            let k = if dir > 0. { 2 } else { 1 };
            for (i, &(first, last)) in sets.iter().enumerate() {
                let pin = &side.pins[if i < k || i == k && dir > 0. {
                    first
                } else {
                    last
                }];
                let x = pin.pos.0 + dx;
                if i == k {
                    let u = if dir > 0. {
                        x - (spacing - pitch - 0.1 * w)
                    } else {
                        x + 0.05
                    };
                    add(
                        pin,
                        &[
                            (x, edge),
                            (u, edge + (x - u).abs() * dir),
                            (u, mid - dir * 0.12 * spacing + 0.044 * pitch),
                        ],
                        true,
                    );
                } else {
                    let left = i < k;
                    let sign = if left { -1. } else { 1. };
                    let index = if dir < 0. {
                        1.
                    } else if left {
                        i as f64 - 1.
                    } else {
                        sets.len() as f64 - i as f64 - 2.
                    };
                    let y = mid + index * sep;
                    let start = edge - dir * 0.116 * pitch;
                    let x = x + sign * 0.18 * w;
                    let end = ends[usize::from(!left)];
                    let mut path = vec![(x, start), (x + sign * (y - start).abs(), y)];
                    if index == 0. {
                        path.push((end, y));
                    } else {
                        let u = end - sign * 0.98 * pitch;
                        path.extend([(u, y), (u + sign * lane, y + index * lane)]);
                    }
                    add(pin, &path, index == 0.);
                }
            }
        }
        break;
    }
}

fn stagger(a: &Row, r: &DesignRulesConfig, via: ViaSpec, add: &mut impl FnMut(&Pin, &[P], bool)) {
    let w = r.min_track_width;
    let vr = via.diameter / 2. + r.min_via_pad_clearance;
    let pitch = a.pins[1].pos.0 - a.pins[0].pos.0;
    let g = groups(a);
    let spacing = ripup::via_spacing(r, (via.diameter, via.drill), (via.diameter, via.drill));
    // Move the middle barrel out of line to fit three consecutive nets.
    for window in g.windows(3) {
        if !a.pins[window[2].0].open {
            continue;
        }
        let first = a.pins[window[0].0].pos.0;
        for (i, &(j, _)) in window.iter().enumerate() {
            let pin = &a.pins[j];
            let reach = if i == 1 {
                2. * vr + 0.08 * pitch
            } else {
                vr + 0.03
            };
            add(
                pin,
                &[
                    (pin.pos.0, -0.4 * w),
                    (first + i as f64 * (spacing - 0.75 * w - 0.005), reach),
                ],
                true,
            )
        }
        break;
    }
}

fn corner(
    a: &Row,
    all: &[Row],
    r: &DesignRulesConfig,
    via: ViaSpec,
    add: &mut impl FnMut(&Pin, &[P], bool),
) {
    let w = r.min_track_width;
    let vr = via.diameter / 2. + r.min_via_pad_clearance;
    let pitch = a.pins[1].pos.0 - a.pins[0].pos.0;
    let f = a.frame;
    // A pin at the end of a row can turn the corner with the end pin of
    // the perpendicular row. Stagger the two barrels across the corner.
    for (first, sign) in [(&a.pins[0], -1.), (a.pins.last().unwrap(), 1.)] {
        if !first.open {
            continue;
        }
        let Some(b) = all.iter().find(|b| {
            b.pins[0].pad.component_id == first.pad.component_id
                && b.frame.normal == (f.normal.1.abs() * sign, f.normal.0.abs() * sign)
        }) else {
            continue;
        };
        let Some(pin) = b.pins.iter().max_by(|a, b| {
            f.local((a.pad.cx, a.pad.cy))
                .1
                .total_cmp(&f.local((b.pad.cx, b.pad.cy)).1)
        }) else {
            continue;
        };
        let (x, y) = f.local((pin.pad.cx, pin.pad.cy));
        let edge = x - sign * pin.pos.1;
        let sx = edge - sign * w / 3.;
        add(
            pin,
            &[
                (sx, y),
                (sx, y + 0.56 * pitch),
                (
                    edge + sign * 0.47 * pitch,
                    y + via.diameter / 2. + r.min_via_track_clearance + w / 2.,
                ),
            ],
            true,
        );
        let h = first.pad.land().world_half_extents();
        let half = if f.normal.0 == 0. { h.0 } else { h.1 };
        let depth = -0.42 * pitch;
        add(
            first,
            &[
                (first.pos.0, depth),
                (first.pos.0 + sign * (half + vr + 0.05), depth),
            ],
            true,
        );
        break;
    }
}

// Long leads also have an exit under the package. Move the adjacent
// barrel back by one keepout radius, then take the stranded lead through
// the opening between the next pair of barrels.
fn inward(a: &Row, r: &DesignRulesConfig, via: ViaSpec, add: &mut impl FnMut(&Pin, &[P], bool)) {
    let w = r.min_track_width;
    let reach = via.diameter + w / 2.;
    for pair in a.pins.windows(2) {
        let (pin, other) = (&pair[0], &pair[1]);
        let pitch = other.pos.0 - pin.pos.0;
        if !pin.open || pin.pad.net == other.pad.net || -2. * pin.pos.1 < 2. * pitch {
            continue;
        }
        let x = pin.pos.0;
        let edge = 2. * pin.pos.1;
        let shift = pitch - w / 6.;
        add(
            other,
            &[
                (x + pitch, edge + 0.3 * w),
                (x + 0.424 * pitch, edge - reach),
            ],
            true,
        );
        add(
            pin,
            &[
                (x + 0.1, edge + 0.1),
                (x - shift, edge - shift),
                (x - shift, edge - 2. * reach),
            ],
            true,
        );
        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank(name: &str, tip: f64, dir: f64, paired: bool) -> Vec<BoardPad> {
        (0..6)
            .map(|i| BoardPad {
                component_id: name.into(),
                pin: i.to_string(),
                net: Some(format!("{name}-{}", if paired { i / 2 } else { i })),
                side: "back".into(),
                shape: "rect".into(),
                w: 2.5,
                h: 8.5,
                cx: 60. + 5. * i as f64,
                cy: tip - dir * 4.25,
                part_cx: 72.5,
                part_cy: tip - dir * 20.,
                component_path: None,
                angle: 0.,
                refdes: name.into(),
                roundrect_rratio: 0.,
                plated: false,
                round: false,
            })
            .collect()
    }
    fn patterns(pads: &[BoardPad], which: Pattern) -> Vec<Bundle> {
        let rules = DesignRulesConfig {
            min_clearance: 1.5,
            min_track_width: 1.5,
            min_via_pad_clearance: 2.,
            min_via_track_clearance: 2.,
            min_via_clearance: 2.,
            ..Default::default()
        };
        propose(
            pads,
            &BTreeSet::from([("a", "2")]),
            &rules,
            ViaSpec {
                diameter: 6.,
                drill: 3.,
                ..Default::default()
            },
            which,
        )
    }
    #[test]
    fn opposing_rows_need_room_for_two_barrels_and_three_lanes() {
        let mut pads = bank("a", 60., 1., false);
        assert!(patterns(&pads, Pattern::Channel).is_empty());
        pads.extend(bank("b", 72.5, -1., true));
        let (ts, vs) = patterns(&pads, Pattern::Channel).pop().unwrap();
        assert_eq!(vs.len(), 4);
        assert!(ts.iter().all(|t| t.layer == "back_copper"));
        for pad in &mut pads[6..] {
            pad.cy -= 5.;
        }
        assert!(patterns(&pads, Pattern::Channel).is_empty());
    }
    #[test]
    fn staggered_exit_rotates_with_the_row() {
        let mut pads = bank("a", 90., 1., false);
        let (_, before) = patterns(&pads, Pattern::Stagger).pop().unwrap();
        assert_eq!(before.len(), 3);
        for pad in &mut pads {
            std::mem::swap(&mut pad.cx, &mut pad.cy);
            std::mem::swap(&mut pad.part_cx, &mut pad.part_cy);
            std::mem::swap(&mut pad.w, &mut pad.h);
        }
        let (_, after) = patterns(&pads, Pattern::Stagger).pop().unwrap();
        for (a, b) in before.iter().zip(after) {
            assert_eq!((a.x, a.y), (b.y, b.x));
        }
    }

    #[test]
    fn inward_pair_leaves_the_outer_edge_free() {
        let mut pads = bank("a", 90., 1., false);
        assert!(patterns(&pads, Pattern::Inward).is_empty());
        for p in &mut pads {
            p.h = 14.75;
        }
        let (ts, vs) = patterns(&pads, Pattern::Inward).pop().unwrap();
        assert_eq!(vs.len(), 2);
        assert_eq!(ts.len(), 3);
        assert!(vs.iter().all(|v| v.y < pads[2].cy - pads[2].h / 2.));
        assert!((vs[0].x - vs[1].x).hypot(vs[0].y - vs[1].y) >= 8.);
        for t in [&ts[0], &ts[1]] {
            let pad = pads.iter().find(|p| p.net == t.net_name).unwrap();
            assert!(pad.land().point_sdf(t.x1, t.y1) <= 0.);
        }
    }

    #[test]
    fn corner_needs_a_perpendicular_row_on_the_same_package() {
        let mut pads = bank("a", 60., 1., false);
        let mut left = bank("b", 60., 1., false);
        for p in &mut left {
            p.cy = p.cx - 35.;
            p.cx = 53.;
            p.part_cx = 72.5;
            p.part_cy = 40.;
            std::mem::swap(&mut p.w, &mut p.h);
            p.pin = format!("other-{}", p.pin);
        }
        pads.extend(left);
        let rules = DesignRulesConfig::default();
        let generate = |pads: &[BoardPad]| {
            propose(
                pads,
                &BTreeSet::from([("a", "0")]),
                &rules,
                ViaSpec::default(),
                Pattern::Corner,
            )
        };
        assert!(generate(&pads).is_empty());
        for p in &mut pads[6..] {
            p.component_id = "a".into();
        }
        let (ts, vs) = generate(&pads).pop().unwrap();
        assert_eq!(vs.len(), 2);
        assert_eq!(ts.len(), 3);
        assert_eq!(vs[0].net_name, pads.last().unwrap().net);
        assert_eq!(vs[1].net_name, pads[0].net);
    }
}
