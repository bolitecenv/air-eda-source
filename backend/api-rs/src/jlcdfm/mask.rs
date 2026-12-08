//! Compare emitted single apertures; keep unverified region geometry ungraded.
//! No board-specific IDs/counts and no inference that JLCDFM accepts a region.
use super::*;
use crate::board::MaskRegion;

const REFERENCE_CLEARANCE_MM: f64 = 0.09;

#[derive(Debug, Default, Serialize)]
pub(crate) struct MaskComparisonScope {
    pub single_aperture_windows: usize,
    pub region_windows: usize,
    pub compound_pad_groups: usize,
    pub overlapping_aperture_windows_unverified: usize,
    pub compared_aperture_windows: usize,
    pub unclassified_aperture_windows: usize,
    pub unclassified_round_copper_pairs: usize,
    pub unresolved_mask_objects: usize,
    pub region_recognition: &'static str,
    pub external_object_match_verified: bool,
}
#[derive(Debug, Serialize)]
pub(crate) struct ReferenceSample {
    pub value_mm: f64,
    pub object_a: String,
    pub object_b: String,
    pub source_kind: String,
    pub mapped_pad: Option<String>,
    pub layer: String,
    pub location: IssueLocation,
}
#[derive(Debug, Serialize)]
pub(crate) struct ReferenceLayer {
    pub layer: String,
    pub measured_count: usize,
    pub truncated: bool,
    pub samples: Vec<ReferenceSample>,
}
#[derive(Debug, Serialize)]
pub(crate) struct ReferenceCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub classification: &'static str,
    pub criterion_mm: f64,
    pub affects_fabrication_gate: bool,
    pub automatic_reroute_required: bool,
    pub total_candidates: usize,
    pub minimum_gap_mm: Option<f64>,
    pub note: &'static str,
    pub layers: Vec<ReferenceLayer>,
}
struct RegionObject {
    id: String,
    kind: &'static str,
    back: bool,
    region: MaskRegion,
}
fn contains(region: &MaskRegion, p: [f64; 2]) -> bool {
    point_in_polygon(p[0], p[1], &region.outline)
        && !region.holes.iter().any(|h| point_in_polygon(p[0], p[1], h))
}
fn touches(region: &MaskRegion, land: Land) -> bool {
    let (s, c) = land.angle.to_radians().sin_cos();
    let dx = land.hx * c.abs() + land.hy * s.abs() + land.r;
    let dy = land.hx * s.abs() + land.hy * c.abs() + land.r;
    if bbox_gap(
        [land.x - dx, land.y - dy, land.x + dx, land.y + dy],
        bounds(&region.outline),
    ) > EPS
    {
        return false;
    }
    let outline = land.contour(0.);
    outline.iter().any(|p| contains(region, *p))
        || std::iter::once(&region.outline)
            .chain(&region.holes)
            .flatten()
            .any(|p| land.point_sdf(p[0], p[1]) <= EPS)
        || region_gap(
            region,
            &MaskRegion {
                outline,
                holes: vec![],
            },
        ) <= EPS
}
fn line_gap(region: &MaskRegion, a: [f64; 2], b: [f64; 2], width: f64) -> f64 {
    if contains(region, a) || contains(region, b) {
        return 0.;
    }
    (std::iter::once(&region.outline)
        .chain(&region.holes)
        .flat_map(|poly| {
            (0..poly.len()).map(move |i| segment_gap(a, b, poly[i], poly[(i + 1) % poly.len()]))
        })
        .fold(f64::INFINITY, f64::min)
        - width / 2.)
        .max(0.)
}
fn finish_reference(points: Vec<ReferenceSample>) -> ReferenceCheck {
    let total_candidates = points.len();
    let minimum_gap_mm = points.iter().map(|p| p.value_mm).reduce(f64::min);
    let mut groups = BTreeMap::<String, Vec<ReferenceSample>>::new();
    for point in points {
        groups.entry(point.layer.clone()).or_default().push(point);
    }
    let layers = groups
        .into_iter()
        .map(|(layer, mut samples)| {
            samples.sort_by(|a, b| {
                a.value_mm
                    .total_cmp(&b.value_mm)
                    .then_with(|| a.object_a.cmp(&b.object_a))
                    .then_with(|| a.object_b.cmp(&b.object_b))
            });
            let measured_count = samples.len();
            samples.truncate(SAMPLE_LIMIT);
            ReferenceLayer {
                layer,
                measured_count,
                truncated: measured_count > SAMPLE_LIMIT,
                samples,
            }
        })
        .collect();
    ReferenceCheck {
        id:"mask_region_clearance", label:"認識未検証の開口・配線距離", classification:"reference_geometry_only",
        criterion_mm:REFERENCE_CLEARANCE_MM, affects_fabrication_gate:false, automatic_reroute_required:false,
        total_candidates, minimum_gap_mm, layers,
        note:"合成・任意図形開口と配線の幾何候補です。JLCDFMの指摘とは未照合であり、NG件数・合格証拠・自動再配線の根拠にしません。距離の実測と対象認識を分けて確認してください。",
    }
}

// Observed on the 2026-10-31 synthetic recognition coupon, not an
// electrical-connectivity test. Never use net names to suppress these distances.
fn recognized_opening(p: &GerberFlash) -> bool {
    matches!(p.shape.as_str(), "roundrect" | "oval" | "circle")
}
// Visibility of the facing copper edge is evaluated before classifying a gap.
// This uses only emitted geometry; schematic net names are not available to CAM.
fn point_line_gap(point: [f64; 2], t: &Track) -> f64 {
    segment_gap(t.a, t.b, point, point) - t.width / 2.
}
fn edge_occluded(point: [f64; 2], target_id: &str, layer: &str, tracks: &[Track]) -> bool {
    tracks
        .iter()
        .any(|t| t.layer == layer && t.id != target_id && point_line_gap(point, t) <= EPS)
}
// Intersection of a moving point origin+unit*s with one copper capsule.
fn capsule_interval(
    origin: [f64; 2],
    unit: [f64; 2],
    lo: f64,
    hi: f64,
    t: &Track,
) -> Option<(f64, f64)> {
    let delta = [t.b[0] - t.a[0], t.b[1] - t.a[1]];
    let len = delta[0].hypot(delta[1]);
    let radius = t.width / 2.;
    if len < EPS || radius <= 0. {
        return None;
    }
    let v = [delta[0] / len, delta[1] / len];
    let n = [-v[1], v[0]];
    let mut spans = vec![];
    let mut range = (lo, hi);
    let mut valid = true;
    for (axis, min, max) in [(v, 0., len), (n, -radius, radius)] {
        let p = (origin[0] - t.a[0]) * axis[0] + (origin[1] - t.a[1]) * axis[1];
        let slope = unit[0] * axis[0] + unit[1] * axis[1];
        if slope.abs() < EPS {
            if p < min - EPS || p > max + EPS {
                valid = false;
                break;
            }
        } else {
            let a = (min - p) / slope;
            let b = (max - p) / slope;
            range.0 = range.0.max(a.min(b));
            range.1 = range.1.min(a.max(b));
        }
    }
    if valid && range.0 <= range.1 + EPS {
        spans.push(range);
    }
    for center in [t.a, t.b] {
        let d = [origin[0] - center[0], origin[1] - center[1]];
        let b = d[0] * unit[0] + d[1] * unit[1];
        let disc = b * b - (d[0] * d[0] + d[1] * d[1] - radius * radius);
        if disc >= -EPS {
            let s = disc.max(0.).sqrt();
            let a = lo.max(-b - s);
            let z = hi.min(-b + s);
            if a <= z + EPS {
                spans.push((a, z));
            }
        }
    }
    if spans.is_empty() {
        None
    } else {
        Some((
            spans.iter().map(|x| x.0).fold(f64::INFINITY, f64::min),
            spans.iter().map(|x| x.1).fold(f64::NEG_INFINITY, f64::max),
        ))
    }
}
fn exposed_interval(
    origin: [f64; 2],
    unit: [f64; 2],
    lo: f64,
    hi: f64,
    target: &Track,
    tracks: &[Track],
) -> bool {
    let mut spans = tracks
        .iter()
        .filter(|t| t.layer == target.layer && t.id != target.id)
        .filter_map(|t| capsule_interval(origin, unit, lo, hi, t))
        .collect::<Vec<_>>();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = lo;
    for (a, b) in spans {
        if a > end + EPS {
            return true;
        }
        end = end.max(b);
        if end >= hi - EPS {
            return false;
        }
    }
    end < hi - EPS
}
fn line_sample(opening: Land, t: &Track, tracks: &[Track]) -> Option<f64> {
    // The recognition coupon classifies strokes shorter than twice their
    // aperture width as pad-like copper, not a mask-to-trace candidate.
    if (t.b[0] - t.a[0]).hypot(t.b[1] - t.a[1]) < 2. * t.width - EPS {
        return None;
    }
    let a = opening.local((t.a[0], t.a[1]));
    let b = opening.local((t.b[0], t.b[1]));
    if opening.hx < EPS || opening.hy < EPS {
        let (center, pad) = opening.line_pair((t.a[0], t.a[1]), (t.b[0], t.b[1]));
        let d = (pad.0 - center.0).hypot(pad.1 - center.1);
        if d < EPS {
            return None;
        }
        let facing = [
            center.0 + (pad.0 - center.0) * t.width / (2. * d),
            center.1 + (pad.1 - center.1) * t.width / (2. * d),
        ];
        return (!edge_occluded(facing, &t.id, &t.layer, tracks))
            .then(|| opening.line_gap(t.a, t.b, t.width));
    }
    let (horizontal, normal, h, lo, hi) = if (a.1 - b.1).abs() < EPS {
        (true, a.1, opening.hx, a.0.min(b.0), a.0.max(b.0))
    } else if (a.0 - b.0).abs() < EPS {
        (false, a.0, opening.hy, a.1.min(b.1), a.1.max(b.1))
    } else {
        return None;
    };
    let normal_half = if horizontal { opening.hy } else { opening.hx };
    let gap = normal.abs() - normal_half - opening.r - t.width / 2.;
    if gap <= EPS {
        return None;
    }
    let face = normal - normal.signum() * t.width / 2.;
    let world = |s: f64| {
        let p = if horizontal {
            opening.world((s, face))
        } else {
            opening.world((face, s))
        };
        [p.0, p.1]
    };
    let wide = t.width >= 2. * (opening.hx.min(opening.hy) + opening.r) - EPS;
    if wide {
        // Observed reconstruction of wide strokes uses its inset body and the
        // oriented opening-edge vertex (Gerber Y is reflected from board Y).
        let anchor = if horizontal {
            -normal.signum() * h
        } else {
            normal.signum() * h
        };
        if anchor < lo + t.width / 2. - EPS || anchor > hi - t.width / 2. + EPS {
            return None;
        }
        return (!edge_occluded(world(anchor), &t.id, &t.layer, tracks)).then_some(gap);
    }
    let lo = lo.max(-h);
    let hi = hi.min(h);
    if hi - lo <= EPS {
        return None;
    }
    let origin = world(0.);
    let p = world(1.);
    let unit = [p[0] - origin[0], p[1] - origin[1]];
    exposed_interval(origin, unit, lo, hi, t, tracks).then_some(gap)
}
fn circle_sample(
    opening: Land,
    center: [f64; 2],
    diameter: f64,
    id: &str,
    layer: &str,
    tracks: &[Track],
) -> Option<f64> {
    if unclassified_round_copper(opening, center, diameter) {
        return None;
    }
    let (p, q) = opening.line_pair((center[0], center[1]), (center[0], center[1]));
    let d = (q.0 - p.0).hypot(q.1 - p.1);
    if d < EPS {
        return None;
    }
    let facing = [
        p.0 + (q.0 - p.0) * diameter / (2. * d),
        p.1 + (q.1 - p.1) * diameter / (2. * d),
    ];
    (!edge_occluded(facing, id, layer, tracks)).then(|| {
        measure::land_round::<MaskOpening, Copper>(opening, center, diameter)
            .signed_gap()
            .canvas()
    })
}
fn unclassified_round_copper(opening: Land, center: [f64; 2], diameter: f64) -> bool {
    // The 16 side/corner probes refute the former diameter cutoff: all eight
    // diameters are recognized on a straight face's centerline, none at the
    // compact roundrect's 45-degree corner. Off-axis circles retain the prior
    // conservative size exclusion; a projected corner-only circle is also
    // unclassified. General off-axis recognition remains an inferred model.
    let (x, y) = opening.local((center[0], center[1]));
    opening.hx > EPS
        && opening.hy > EPS
        && x.abs() > opening.hx + EPS
        && y.abs() > opening.hy + EPS
        && (diameter > 2. * opening.hx.max(opening.hy) + EPS
            || (x.abs() - diameter / 2. > opening.hx + EPS
                && y.abs() - diameter / 2. > opening.hy + EPS))
}

pub(crate) fn evaluate(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[(GerberFlash, bool)],
    tracks: &[Track],
    category: &mut Category,
) -> (MaskComparisonScope, Vec<ReferenceCheck>) {
    let mut scope = MaskComparisonScope {
        region_recognition: "unverified",
        ..Default::default()
    };
    let mut singles = Vec::new();
    let mut regions = Vec::new();
    for back in [false, true] {
        let mut groups = BTreeMap::<(Option<&str>, &str, &str), Vec<&GerberFlash>>::new();
        for (p, side) in pads {
            if p.plated || *side == back {
                groups
                    .entry((p.component_path.as_deref(), &p.refdes, &p.pin))
                    .or_default()
                    .push(p);
            }
        }
        for group in groups.values() {
            let expansion = crate::board::part_mask_expansion(
                &project.board,
                group[0].component_path.as_deref(),
            );
            // Use the exporter's exact merge criterion/union. A merged region has
            // no separately measurable component-flash boundary in the output.
            let merged = if group.len() > 1 {
                crate::export::compound_mask_shapes(group, expansion, &|v| v / 10., &|v| v / 10.)
            } else {
                vec![]
            };
            if !merged.is_empty() && merged.len() < group.len() {
                scope.compound_pad_groups += 1;
                for (i, shape) in merged.into_iter().enumerate() {
                    let mut contours = shape.into_iter().map(|p| {
                        p.into_iter()
                            .map(|q| [q.x as f64 / 1000., q.y as f64 / 1000.])
                            .collect::<Vec<_>>()
                    });
                    let outline = contours.next().unwrap_or_default();
                    regions.push(RegionObject {
                        id: format!(
                            "{}:{}:compound-{i}",
                            group[0]
                                .component_path
                                .as_deref()
                                .unwrap_or(&group[0].refdes),
                            group[0].pin
                        ),
                        kind: "compound_pad_region",
                        back,
                        region: MaskRegion {
                            outline,
                            holes: contours.collect(),
                        },
                    });
                }
            } else {
                for p in group {
                    singles.push((*p, back));
                }
            }
        }
    }
    for g in &project.board.mask_graphics {
        let side = crate::common::board_artwork::physical_layer(
            project,
            g.owner_part_id.as_deref(),
            &g.side,
        );
        let Some(points) = crate::common::board_artwork::mask_points(project, library, g) else {
            scope.unresolved_mask_objects += 1;
            continue;
        };
        if !matches!(side.as_str(), "front" | "back") {
            scope.unresolved_mask_objects += 1;
            continue;
        }
        if (g.filled && points.len() < 3)
            || (!g.filled && (points.len() < 2 || !g.width.is_finite() || g.width <= 0.))
        {
            scope.unresolved_mask_objects += 1;
            continue;
        }
        if g.filled {
            regions.push(RegionObject {
                id: g.id.clone(),
                kind: "authored_mask_region",
                back: side == "back",
                region: MaskRegion {
                    outline: points,
                    holes: vec![],
                },
            });
        } else {
            for (i, ab) in points.windows(2).enumerate() {
                regions.push(RegionObject {
                    id: format!("{}:stroke-{i}", g.id),
                    kind: "authored_mask_stroke",
                    back: side == "back",
                    region: MaskRegion {
                        outline: crate::common::board_artwork::capsule(ab[0], ab[1], g.width),
                        holes: vec![],
                    },
                });
            }
        }
    }
    for text in project.board.texts.iter().filter(|t| !t.hidden) {
        let layer = crate::common::board_artwork::physical_layer(
            project,
            text.owner_part_id.as_deref(),
            &text.layer,
        );
        if !matches!(layer.as_str(), "front_mask" | "back_mask") {
            continue;
        }
        for (i, stroke) in crate::common::board_artwork::text_strokes(project, library, text)
            .iter()
            .enumerate()
        {
            for (j, ab) in stroke.points.windows(2).enumerate() {
                regions.push(RegionObject {
                    id: format!("{}:text-{i}-{j}", text.id),
                    kind: "mask_text_stroke",
                    back: layer == "back_mask",
                    region: MaskRegion {
                        outline: crate::common::board_artwork::capsule(ab[0], ab[1], stroke.width),
                        holes: vec![],
                    },
                });
            }
        }
    }
    scope.single_aperture_windows = singles.len();
    scope.region_windows = regions.len();
    for (p, back) in singles {
        if p.plated || p.npth {
            continue;
        }
        let opening = expanded(
            Land::from_pad(p),
            crate::board::part_mask_expansion(&project.board, p.component_path.as_deref()),
        );
        if regions
            .iter()
            .any(|r| r.back == back && touches(&r.region, opening))
        {
            scope.overlapping_aperture_windows_unverified += 1;
            continue;
        }
        if !recognized_opening(p) {
            scope.unclassified_aperture_windows += 1;
            continue;
        }
        scope.compared_aperture_windows += 1;
        for t in tracks.iter().filter(|t| t.layer == side(back)) {
            let raw_gap = opening.line_gap(t.a, t.b, t.width);
            if raw_gap <= EPS
                || raw_gap > category.search_radius_mm.unwrap_or(f64::INFINITY) * 10. + EPS
            {
                continue;
            }
            let Some(gap) = line_sample(opening, t, tracks) else {
                continue;
            };
            if gap > EPS && gap <= category.search_radius_mm.unwrap_or(f64::INFINITY) * 10. + EPS {
                category.measure(
                    gap,
                    mask_side(back),
                    pad_label(p),
                    Some(t.id.clone()),
                    pad_location(p),
                );
            }
        }
        for v in &project.board.vias {
            let center = [v.x, v.y];
            let raw_gap =
                measure::land_round::<MaskOpening, Copper>(opening, [v.x, v.y], v.diameter)
                    .signed_gap()
                    .canvas();
            if raw_gap <= EPS
                || raw_gap > category.search_radius_mm.unwrap_or(f64::INFINITY) * 10. + EPS
            {
                continue;
            }
            if unclassified_round_copper(opening, center, v.diameter) {
                scope.unclassified_round_copper_pairs += 1;
                continue;
            }
            if let Some(gap) = circle_sample(opening, center, v.diameter, &v.id, side(back), tracks)
            {
                if gap > EPS
                    && gap <= category.search_radius_mm.unwrap_or(f64::INFINITY) * 10. + EPS
                {
                    category.measure(
                        gap,
                        mask_side(back),
                        pad_label(p),
                        Some(v.id.clone()),
                        pad_location(p),
                    );
                }
            }
        }
    }
    let mut points = vec![];
    // References retain actual raw segment IDs; their count is explicitly a
    // region x raw-segment ledger, not a JLCDFM primitive/display count.
    for r in &regions {
        let mut physical = BTreeMap::new();
        for (p, back) in pads {
            if (p.plated || *back == r.back) && touches(&r.region, Land::from_pad(p)) {
                physical
                    .entry((&p.component_path, &p.refdes, &p.pin))
                    .or_insert(p);
            }
        }
        let unique = if physical.len() == 1 {
            physical.values().next().copied()
        } else {
            None
        };
        let net = unique.and_then(|p| p.net.as_ref());
        let mapped_pad = unique.map(pad_label);
        let rb = bounds(&r.region.outline);
        for t in project
            .board
            .traces
            .iter()
            .filter(|t| t.layer == side(r.back))
        {
            if net.is_some() && net == t.net_name.as_ref() {
                continue;
            }
            let a = [t.x1, t.y1];
            let b = [t.x2, t.y2];
            let tb = bounds(&[a, b]);
            if bbox_gap(rb, tb) > REFERENCE_CLEARANCE_MM * 10. + t.width / 2. + EPS {
                continue;
            }
            let value_mm = line_gap(&r.region, a, b, t.width) / 10.;
            if value_mm < REFERENCE_CLEARANCE_MM - EPS {
                points.push(ReferenceSample {
                    value_mm,
                    object_a: r.id.clone(),
                    object_b: t.id.clone(),
                    source_kind: r.kind.into(),
                    mapped_pad: mapped_pad.clone(),
                    layer: mask_side(r.back).into(),
                    location: IssueLocation::default()
                        .with_trace(&t.id)
                        .with_point(a[0], a[1]),
                });
            }
        }
    }
    (scope, vec![finish_reference(points)])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observed_round_end_corner_and_partial_side_witnesses_are_measured() {
        // JLCDFM ver40 rows F32/F41/B32. Exact file hashes and cursor-backed
        // object associations are retained in the 2026-10-31 spatial audit.
        let cases = [
            (
                Land::new(544.25, 187.5, 16.5, 3., "oval", 0., 0.),
                Track {
                    id: "oval".into(),
                    layer: "front_copper".into(),
                    width: 1.6,
                    a: [551.55, 192.5],
                    b: [557.55, 186.5],
                    net: None,
                },
                0.1624442635585407,
            ),
            (
                Land::new(505.2, 135., 5.6, 6.2, "roundrect", 0.25, 0.),
                Track {
                    id: "partial-side".into(),
                    layer: "front_copper".into(),
                    width: 1.5,
                    a: [500., 120.],
                    b: [500., 136.],
                    net: None,
                },
                0.165,
            ),
        ];
        for (land, t, gap) in cases {
            assert!((line_sample(land, &t, &[]).unwrap() / 10. - gap).abs() < 1e-7);
        }
        let land = Land::new(706.75, 115., 8., 9.5, "roundrect", 0.25, 0.);
        assert!(
            (circle_sample(land, [714., 119.4], 3.5, "v", "back_copper", &[]).unwrap() / 10.
                - 0.17531808983532438)
                .abs()
                < 1e-7
        );
    }

    #[test]
    fn negative_mask_hole_is_empty_space_for_aperture_and_trace_measurements() {
        let r = MaskRegion {
            outline: vec![[-10., -10.], [10., -10.], [10., 10.], [-10., 10.]],
            holes: vec![vec![[-5., -5.], [5., -5.], [5., 5.], [-5., 5.]]],
        };
        assert!(!touches(&r, Land::new(0., 0., 3., 3., "circle", 0., 0.)));
        assert!((line_gap(&r, [-2., 0.], [2., 0.], 1.5) - 2.25).abs() < EPS);
        assert_eq!(line_gap(&r, [7., -2.], [7., 2.], 1.5), 0.);
    }
    #[test]
    fn reference_sampling_retains_uncapped_totals_and_has_no_alert_band() {
        let p = (0..130)
            .map(|i| ReferenceSample {
                value_mm: (130 - i) as f64 / 10000.,
                object_a: format!("r{i}"),
                object_b: format!("t{i}"),
                source_kind: "authored_mask_region".into(),
                mapped_pad: None,
                layer: if i % 2 == 0 {
                    "front_mask"
                } else {
                    "back_mask"
                }
                .into(),
                location: IssueLocation::default(),
            })
            .collect();
        let r = finish_reference(p);
        assert_eq!(r.total_candidates, 130);
        assert!(r
            .layers
            .iter()
            .all(|l| l.measured_count == 65 && l.samples.len() == 50 && l.truncated));
        assert_eq!(r.minimum_gap_mm, Some(0.0001));
        assert!(!r.automatic_reroute_required && !r.affects_fabrication_gate);
    }
}
