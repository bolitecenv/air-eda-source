//! Deterministic sheet packing. Electrical geometry is re-solved on an isolated
//! snapshot before either preview or publication. Never infer a connection from a bus name.
use super::*;
mod wired;
use crate::sheet::arrange::{component_zones, Zone};
use crate::sheet::{hierarchy::HierarchySheetDto, sheet_response_dto};
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct Request {
    #[serde(default)]
    apply: bool,
    expected_preview: Option<String>,
    module_id: Option<String>,
}

#[derive(Clone, Serialize, Debug)]
struct Tile {
    id: String,
    name: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    #[serde(skip)]
    pad: f64,
    #[serde(skip)]
    right: f64,
    #[serde(skip)]
    zone: Option<Zone>,
    #[serde(skip)]
    nets: BTreeSet<String>,
}
fn grid(n: f64) -> f64 {
    (n / 20.).ceil() * 20.
}
fn text(s: &str) -> f64 {
    grid(
        20. + s
            .chars()
            .map(|c| if c.is_ascii() { 8. } else { 15. })
            .sum::<f64>(),
    )
}

fn natural(name: &str) -> String {
    let mut out = String::new();
    let mut it = name.chars().peekable();
    while let Some(c) = it.next() {
        if c.is_ascii_digit() {
            let mut digits = c.to_string();
            while let Some(d) = it.next_if(char::is_ascii_digit) {
                digits.push(d)
            }
            out.push_str(&format!("{digits:0>12}"));
        } else {
            out.push(c)
        }
    }
    out
}

fn interface(name: &str) -> String {
    let upper = name.to_ascii_uppercase();
    let n = upper.trim_start_matches("SM_");
    for (prefix, title) in [
        ("EBI", "DDR"),
        ("DDR", "DDR"),
        ("LPDDR", "DDR"),
        ("SDC", "SDC"),
        ("SDIO", "SDIO"),
        ("EMMC", "eMMC"),
        ("USB", "USB"),
        ("UART", "UART"),
        ("I2C", "I²C"),
        ("SPI", "SPI"),
        ("MIPI", "MIPI"),
        ("CSI", "CSI"),
        ("DSI", "DSI"),
        ("PCIE", "PCIe"),
        ("GPIO", "GPIO"),
        ("BOOT_CONFIG", "BOOT"),
        ("VREG", "Power"),
        ("VDD", "Power"),
        ("VBAT", "Power"),
        ("GND", "Ground"),
    ] {
        if let Some(s) = n.strip_prefix(prefix) {
            let idx: String = s.chars().take_while(char::is_ascii_digit).collect();
            return format!("{title}{idx}");
        }
    }
    let stem = n
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches('_');
    for suffix in ["_DP", "_DM", "_P", "_N", "_M"] {
        if let Some(base) = stem.strip_suffix(suffix) {
            return base.to_owned();
        }
    }
    if stem.is_empty() {
        upper
    } else {
        stem.to_owned()
    }
}

// Use actual endpoint identities for adjacency, independent of interface naming.
fn groups(m: &SchematicModule, h: &HierarchySheetDto) -> Vec<Value> {
    h.instances
        .iter()
        .map(|i| {
            let mut groups = BTreeMap::<String, Vec<Value>>::new();
            let mut ordered: Vec<_> = i.ports.iter().collect();
            ordered.sort_by_key(|p| natural(&p.port.name));
            for p in ordered {
                let mut links = vec![];
                for net in &m.nets {
                    let attached = net.endpoints.iter().any(|e| {
                        matches!(e,
                            NetEndpoint::InstancePort { instance_id, port_id, .. }
                            if *instance_id == i.id && *port_id == p.port.id
                        )
                    });
                    if attached {
                        let peers: BTreeSet<_> = net
                            .endpoints
                            .iter()
                            .filter_map(|e| match e {
                                NetEndpoint::InstancePort { instance_id, .. }
                                    if *instance_id != i.id =>
                                {
                                    Some(instance_id)
                                }
                                NetEndpoint::ComponentPin { component_id, .. } => {
                                    Some(component_id)
                                }
                                _ => None,
                            })
                            .collect();
                        links.push(json!({"net": net.name, "peers": peers}));
                    }
                }
                groups
                    .entry(interface(&p.port.name))
                    .or_default()
                    .push(json!({
                        "port": p.port.name, "id": p.port.id, "links": links
                    }));
            }
            json!({"id": i.id, "name": i.name, "refdes": i.refdes, "groups": groups})
        })
        .collect()
}

fn metrics(tiles: &[Tile], page: Option<&SchematicPage>) -> Value {
    let mut collisions = 0;
    let mut outside = 0;
    let mut area = 0.;
    for (k, t) in tiles.iter().enumerate() {
        area += t.w * t.h;
        if page.is_some_and(|p| {
            t.x < 0.
                || t.y < 0.
                || t.x + t.w > p.width_mm * 20. / 2.54
                || t.y + t.h > p.height_mm * 20. / 2.54
        }) {
            outside += 1
        }
        for b in &tiles[..k] {
            if t.x < b.x + b.w && b.x < t.x + t.w && t.y < b.y + b.h && b.y < t.y + t.h {
                collisions += 1
            }
        }
    }
    json!({"page":page,"area":area,"overlaps":collisions,"outside":outside,"tiles":tiles})
}

// Skyline heights in grid units. Prefer close neighbours on shared local signals.
// Multiple stable orderings avoid one tall part forcing an extra paper size.
fn rank(t: &Tile) -> usize {
    match t.zone {
        Some(Zone::Ic) => 0,
        Some(Zone::Decoupling) => 1,
        _ => 2,
    }
}
fn gap(a: &Tile, b: &Tile) -> f64 {
    (a.x - b.x - b.w)
        .max(b.x - a.x - a.w)
        .max(0.)
        .hypot((a.y - b.y - b.h).max(b.y - a.y - a.h).max(0.))
}
fn cap_distance(t: &Tile, placed: &[Tile]) -> f64 {
    if t.zone != Some(Zone::Decoupling) {
        return 0.;
    }
    placed
        .iter()
        .filter(|b| b.zone == Some(Zone::Ic))
        .map(|b| gap(t, b))
        .min_by(f64::total_cmp)
        .unwrap_or(0.)
}
fn pack(tiles: &[Tile], terminals: usize, root: bool) -> Option<(Vec<Tile>, SchematicPage)> {
    for (name, w, h) in [
        ("A4", 297., 210.),
        ("A3", 420., 297.),
        ("A2", 594., 420.),
        ("A1", 841., 594.),
        ("A0", 1189., 841.),
    ] {
        if root && name == "A4" {
            continue;
        }
        let cols = (w / 2.54_f64).floor() as usize;
        let rows = (h / 2.54_f64).floor() as usize;
        let lanes = terminals.div_ceil((rows - 13) / 2);
        let start = 3 + lanes * 20;
        if start >= cols - 3 {
            continue;
        }
        let mut best = None;
        let mut best_cost = f64::INFINITY;
        for order in 0..4 {
            let mut sorted = tiles.to_vec();
            sorted.sort_by(|a, b| match order {
                0 => b.h.total_cmp(&a.h).then(b.w.total_cmp(&a.w)),
                1 => (b.h * b.w).total_cmp(&(a.h * a.w)),
                2 => rank(a).cmp(&rank(b)).then(b.h.total_cmp(&a.h)),
                _ => a
                    .nets
                    .iter()
                    .next()
                    .cmp(&b.nets.iter().next())
                    .then(a.id.cmp(&b.id)),
            });
            let mut skyline = vec![3; cols - 3];
            let mut placed: Vec<Tile> = vec![];
            let mut score = 0.;
            for mut t in sorted {
                let width = ((t.pad + t.right + t.w) / 20.).ceil() as usize + 1;
                let height = (t.h / 20.).ceil() as usize + if t.zone.is_none() { 2 } else { 4 };
                if width > skyline.len() - start {
                    break;
                }
                let mut cost = f64::INFINITY;
                let mut pos = None;
                let adjacent: Vec<_> = placed
                    .iter()
                    .filter(|b| !b.nets.is_disjoint(&t.nets))
                    .collect();
                for x in start..=skyline.len() - width {
                    let y = *skyline[x..x + width].iter().max().unwrap();
                    if y + height > rows - 7 {
                        continue;
                    }
                    let link = adjacent
                        .iter()
                        .map(|b| {
                            ((x as f64 - b.x / 20.).abs() + (y as f64 - b.y / 20.).abs()).min(90.)
                        })
                        .sum::<f64>();
                    let holes = skyline[x..x + width].iter().map(|v| y - v).sum::<usize>();
                    t.x = (x + 1) as f64 * 20. + t.pad;
                    t.y = (y + 2) as f64 * 20.;
                    let value = cap_distance(&t, &placed) * 0.8
                        + y as f64
                        + holes as f64 * 0.12
                        + link * 0.12;
                    if value < cost {
                        cost = value;
                        pos = Some((x, y))
                    }
                }
                let Some((x, y)) = pos else { break };
                skyline[x..x + width].fill(y + height);
                t.x = (x + 1) as f64 * 20. + t.pad;
                t.y = (y + if t.zone.is_none() { 1 } else { 2 }) as f64 * 20.;
                placed.push(t);
                score += cost;
            }
            score += placed
                .iter()
                .filter(|t| cap_distance(t, &placed) > 240.)
                .count() as f64
                * 100000.;
            if placed.len() == tiles.len() && score < best_cost {
                best_cost = score;
                best = Some(placed)
            }
        }
        if let Some(result) = best {
            return Some((
                result,
                SchematicPage {
                    name: name.into(),
                    width_mm: w,
                    height_mm: h,
                },
            ));
        }
    }
    None
}
type PointKey = (i64, i64);
fn key(x: f64, y: f64) -> PointKey {
    ((x * 100.).round() as i64, (y * 100.).round() as i64)
}
fn plan(
    project: &Project,
    id: &str,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Result<(Value, Option<ChangeSetOperation>), String> {
    let m = &project.schematic.modules[id];
    let l = &m.layout;
    let sheet = build_module_sheet(project, id, graphics).ok_or("Sheet unavailable")?;
    let h = build_module_hierarchy_sheet(project, id, graphics, SCHEMATIC_WIDTH)
        .ok_or("Hierarchy unavailable")?;
    let view = checks::module_view(project, id);
    let zones = component_zones(&view, graphics);
    let mut tiles = vec![];
    let mut anchors: BTreeMap<PointKey, (String, f64, f64, bool)> = BTreeMap::new();
    let mut offsets = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    let mut reason = "";
    for i in &h.instances {
        let mut families = BTreeMap::<String, Vec<_>>::new();
        // One labelled rail per horizontal edge. Extra rails stay grouped on
        // the sides so dense supplies never compete for the same text space.
        let mut vertical = [None, None];
        for port in &i.ports {
            let lane = match port.port.signal_type {
                SignalType::Power => Some(0),
                SignalType::Ground => Some(1),
                _ => None,
            };
            if let Some(edge) = lane {
                if vertical[edge].is_none() && text(&port.port.name) <= 180. {
                    vertical[edge] = Some(port);
                    continue;
                }
            }
            families
                .entry(interface(&port.port.name))
                .or_default()
                .push(port);
        }
        // Allocate whole bidirectional families, largest first. Do not split
        // DDR data lanes simply because the other side has fewer pins.
        let mut families: Vec<_> = families.into_values().collect();
        families.sort_by_key(|v| std::cmp::Reverse(v.len()));
        let mut sides = [Vec::new(), Vec::new()];
        for mut ports in families {
            ports.sort_by_key(|p| natural(&p.port.name));
            let free_side = usize::from(sides[0].len() > sides[1].len());
            for p in ports {
                let side = match p.port.direction {
                    PortDirection::Input => 0,
                    PortDirection::Output => 1,
                    _ => free_side,
                };
                sides[side].push(p);
            }
        }
        let half = sides.each_ref().map(|s| {
            s.iter()
                .map(|p| {
                    grid(
                        20. + p
                            .port
                            .name
                            .chars()
                            .take(14)
                            .map(|c| if c.is_ascii() { 6.2 } else { 11. })
                            .sum::<f64>(),
                    )
                })
                .fold(40., f64::max)
        });
        let width = (half[0] + half[1] + 20.)
            .max(text(&i.name) + text(&i.refdes) + 20.)
            .max(180.);
        let header = if vertical[0].is_some() { 60. } else { 40. };
        let height = (sides[0].len().max(sides[1].len()) as f64 * 20. + header + 20.).max(80.);
        for (index, port) in vertical.iter().enumerate() {
            if let Some(p) = port {
                let x = grid(width / 2.);
                let y = if index == 0 { 0. } else { height };
                offsets.insert(
                    format!("instance-port:{}:{}", i.id, p.port.id),
                    WirePoint { x, y },
                );
                anchors.insert(key(p.x, p.y), (i.id.clone(), x, y, false));
            }
        }
        for (side, ports) in sides.iter().enumerate() {
            for (row, p) in ports.iter().enumerate() {
                let x = if side == 0 { 0. } else { width };
                let y = header + 20. * row as f64;
                offsets.insert(
                    format!("instance-port:{}:{}", i.id, p.port.id),
                    WirePoint { x, y },
                );
                anchors.insert(key(p.x, p.y), (i.id.clone(), x, y, side == 0));
            }
        }
        sizes.insert(i.id.clone(), (width, height));
        tiles.push(Tile {
            id: i.id.clone(),
            name: i.name.clone(),
            x: i.x,
            y: i.y,
            w: i.width,
            h: i.height,
            pad: 20.,
            right: 20.,
            zone: None,
            nets: BTreeSet::new(),
        });
    }
    for c in &sheet.components {
        let Some(b) = &c.bounds else {
            reason = "unplaced symbol";
            continue;
        };
        let Some(p) = l.components.get(&c.view_id) else {
            reason = "missing placement";
            continue;
        };
        if p.rotation.rem_euclid(180.) != 0. && (b.left - p.x).abs() > 0.5 {
            reason = "fixed rotated symbol"
        }
        if sizes.contains_key(&c.view_id) {
            reason = "ambiguous identifier"
        }
        tiles.push(Tile {
            id: c.view_id.clone(),
            name: c.refdes.clone(),
            x: p.x,
            y: p.y,
            w: grid(b.right - b.left),
            h: grid(b.bottom - b.top),
            pad: 40.,
            right: 40.,
            zone: zones.get(&c.id).cloned(),
            nets: BTreeSet::new(),
        });
    }
    for p in sheet_response_dto(&sheet, None).pin_anchors {
        let pos = &l.components.get(&p.view_id);
        if let Some(pos) = pos {
            let dx = p.x - pos.x;
            let dy = p.y - pos.y;
            anchors.insert(key(p.x, p.y), (p.view_id, dx, dy, false));
        }
    }
    let mut report = json!({
        "id": id, "name": m.name, "before": metrics(&tiles,l.page.as_ref()),
        "interfaces": groups(m,&h), "wires": sheet.wires.len(), "labels": h.net_labels.len()
    });
    macro_rules! skip {
        ($why:expr) => {{
            report["skipped"] = json!($why);
            return Ok((report, None));
        }};
    }
    if !l.wires.is_empty() {
        return wired::plan_wires(m, &h, &sheet, tiles, report);
    }
    if !reason.is_empty() {
        skip!(reason)
    }
    if !sheet.wires.is_empty() || !l.annotations.is_empty() {
        skip!("legacy wires or fixed annotations")
    }
    if tiles.is_empty() {
        skip!("no placed symbols")
    }
    let mut attached = vec![];
    for n in &h.net_labels {
        if h.terminals.iter().any(|t| key(t.x, t.y) == key(n.x, n.y)) {
            continue;
        }
        let Some((owner, x, y, left)) = anchors.get(&key(n.x, n.y)) else {
            skip!("unattached net label")
        };
        let Some(t) = tiles.iter_mut().find(|t| t.id == *owner) else {
            skip!("missing label owner")
        };
        let left = if sizes.contains_key(owner) {
            *left
        } else {
            l.label_mirrors.contains(&n.key)
        };
        let margin = if left { &mut t.pad } else { &mut t.right };
        *margin = (*margin).max(text(&n.net));
        if n.net != "GND" {
            t.nets.insert(n.net.clone());
        }
        attached.push((n.key.clone(), owner.clone(), *x, *y, left));
    }
    for t in &mut tiles {
        if let Some((w, h)) = sizes.get(&t.id) {
            t.w = *w;
            t.h = *h
        }
    }
    let Some((packed, page)) = pack(
        &tiles,
        h.terminals.len(),
        id == project.schematic.top_module_id,
    ) else {
        skip!("no page fits")
    };
    let mut labels = l.labels.clone();
    labels.extend(offsets);
    let mut mirrors = l.label_mirrors.clone();
    let mut comps = l.components.clone();
    let mut inst = l.instances.clone();
    for t in &packed {
        if sizes.contains_key(&t.id) {
            inst.insert(
                t.id.clone(),
                ModuleInstancePlacement {
                    x: t.x,
                    y: t.y,
                    width: t.w,
                    height: t.h,
                },
            );
        } else if let Some(p) = comps.get_mut(&t.id) {
            p.x = t.x;
            p.y = t.y;
        }
        for (k, _, dx, dy, left) in attached.iter().filter(|a| a.1 == t.id) {
            labels.insert(
                k.clone(),
                WirePoint {
                    x: t.x + dx,
                    y: t.y + dy,
                },
            );
            if sizes.contains_key(&t.id) {
                if *left {
                    mirrors.insert(k.clone());
                } else {
                    mirrors.remove(k);
                }
            }
        }
    }
    let per = ((page.height_mm / 2.54).floor() as usize - 13) / 2;
    for (idx, t) in h.terminals.iter().enumerate() {
        let p = WirePoint {
            x: 220. + 400. * (idx / per) as f64,
            y: 100. + 40. * (idx % per) as f64,
        };
        labels.insert(t.key.clone(), p);
        for n in h
            .net_labels
            .iter()
            .filter(|n| key(n.x, n.y) == key(t.x, t.y))
        {
            labels.insert(n.key.clone(), p);
            if t.side == "left" {
                mirrors.insert(n.key.clone());
            } else {
                mirrors.remove(&n.key);
            }
        }
    }
    report["after"] = metrics(&packed, Some(&page));
    Ok((
        report,
        Some(ChangeSetOperation::PatchModuleLayout {
            module_id: id.into(),
            components: Some(comps),
            instances: Some(inst),
            labels: Some(labels),
            label_mirrors: Some(mirrors),
            page: Some(Some(page)),
            routes: None,
            label_nets: None,
            annotations: None,
            wire_links: None,
            wires: None,
        }),
    ))
}

fn prepare(
    mut candidate: Project,
    state: &AppState,
    module_id: Option<&str>,
) -> Result<(Project, ChangeSet, Value), String> {
    let graphics = project_symbol_graphics(state, &candidate);
    let original = candidate.clone();
    let mut reports = Vec::new();
    let mut operations = Vec::new();
    for id in candidate
        .schematic
        .modules
        .keys()
        .filter(|k| module_id.is_none_or(|id| id == *k))
    {
        let (report, op) = plan(&candidate, id, &graphics)?;
        reports.push(report);
        operations.extend(op);
    }
    if reports.is_empty() {
        return Err("No matching sheet".into());
    }
    let cs = ChangeSet {
        id: "smart-layout".into(),
        author: "smart-layout".into(),
        operations,
        rationale: Some("Pack schematic sheets without changing connections".into()),
        created_at: String::new(),
    };
    if !cs.operations.is_empty() {
        apply_changeset(&mut candidate, &cs).map_err(|e| e.to_string())?;
        refresh_geometric_nets(&mut candidate, &graphics);
    }
    let mut regressed = false;
    for report in &mut reports {
        let id = report["id"].as_str().unwrap().to_owned();
        let before = review(&original, &id, &graphics)?;
        let after = review(&candidate, &id, &graphics)?;
        let worse = after
            .iter()
            .any(|(code, n)| *n > before.get(code).copied().unwrap_or_default());
        report["issues_before"] = json!(before);
        report["issues_after"] = json!(after);
        report["regressed"] = json!(worse);
        regressed |= worse;
    }
    let changed: Vec<_> = original
        .schematic
        .modules
        .iter()
        .filter(|(id, m)| !same_hierarchical_nets(&m.nets, &candidate.schematic.modules[*id].nets))
        .map(|(k, _)| k)
        .collect();
    let same_pcb = serde_json::to_vec(&original.board).map_err(|e| e.to_string())?
        == serde_json::to_vec(&candidate.board).map_err(|e| e.to_string())?;
    let safe = !regressed && changed.is_empty() && !cs.operations.is_empty() && same_pcb;
    let fingerprint = crate::project_archive::hash(
        &serde_json::to_vec(&(crate::project_revision(&original), &cs))
            .map_err(|e| e.to_string())?,
    );
    let report = json!({
        "preview_id": fingerprint, "safe": safe, "same_pcb": same_pcb,
        "changed_connections": changed, "count": cs.operations.len(),
        "top": original.schematic.top_module_id, "sheets": reports
    });
    Ok((candidate, cs, report))
}

pub(crate) async fn smart_layout(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<Request>,
) -> impl IntoResponse {
    let Some(original) = state.projects.read().await.get(&id).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let worker = state.clone();
    let source = original.clone();
    let (mut candidate, cs, mut report) = match tokio::task::spawn_blocking(move || {
        prepare(source, &worker, req.module_id.as_deref())
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(error)) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorResponse { error }),
            )
                .into_response()
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if req.apply {
        let mut projects = state.projects.write().await;
        let Some(p) = projects.get_mut(&id) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        if report["safe"] != true
            || req.expected_preview.is_none()
            || req.expected_preview.as_deref() != report["preview_id"].as_str()
            || crate::project_revision(p) != crate::project_revision(&original)
        {
            return (
                StatusCode::CONFLICT,
                Json(ErrorResponse {
                    error: "Stale or unsafe schematic preview; inspect again".into(),
                }),
            )
                .into_response();
        }
        if !state.store_project(&mut candidate) {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        *p = candidate;
        state
            .project_history
            .write()
            .await
            .entry(id)
            .or_default()
            .record(original, p.clone(), cs);
        state.announce_revision(p);
        report["applied"] = json!(true);
    }
    Json(report).into_response()
}

fn review(
    p: &Project,
    id: &str,
    g: &HashMap<String, SymbolGraphic>,
) -> Result<BTreeMap<String, usize>, String> {
    let mut sheet = build_module_sheet(p, id, g).ok_or("missing sheet")?;
    let h = build_module_hierarchy_sheet(p, id, g, SCHEMATIC_WIDTH);
    prepare_sheet_for_review(&mut sheet, &p.schematic.modules[id], h.as_ref());
    let mut issues = crate::sheet::check::run_sheet_check(&sheet);
    issues.extend(crate::sheet::check::run_readability_check(
        &checks::module_view(p, id),
        g,
        &sheet,
    ));
    let mut counts = BTreeMap::new();
    // Free-standing net names have a fixed monospace advance. Their first
    // ten units belong to the lead, not the text. Count label-label clashes
    // independently from the symbol/route checks.
    if let Some(h) = h {
        let mut rows = BTreeMap::<i64, Vec<(f64, f64)>>::new();
        for n in &h.net_labels {
            let len = n
                .net
                .chars()
                .take(20)
                .map(|c| if c.is_ascii() { 7.25 } else { 12. })
                .sum::<f64>();
            let right = p.schematic.modules[id]
                .layout
                .label_mirrors
                .contains(&n.key);
            let x = if right { n.x - 10. - len } else { n.x + 10. };
            let y = n.y.round() as i64;
            for (_, spans) in rows.range(y.saturating_sub(13)..=y.saturating_add(13)) {
                if spans.iter().any(|(a, b)| x < *b && x + len > *a) {
                    *counts.entry("SCH_NET_LABEL_OVERLAP".into()).or_default() += 1;
                }
            }
            rows.entry(y).or_default().push((x, x + len));
        }
    }
    for issue in issues {
        *counts.entry(issue.code).or_default() += 1;
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_memory_channels_and_sorts_lanes() {
        assert_eq!(interface("EBI0_DQ11"), "DDR0");
        assert_eq!(interface("EBI1_DQ2"), "DDR1");
        assert_eq!(interface("SM_USB0_HS_DP"), interface("SM_USB0_HS_DM"));
        assert!(natural("DQ2") < natural("DQ11"));
    }
    #[test]
    fn pack_reserves_terminal_lanes_and_keeps_tiles_apart() {
        let tiles: Vec<_> = (0..30)
            .map(|n| Tile {
                id: n.to_string(),
                name: n.to_string(),
                x: 0.,
                y: 0.,
                w: 180.,
                h: 160.,
                pad: 60.,
                right: 80.,
                nets: BTreeSet::new(),
                zone: None,
            })
            .collect();
        let (packed, page) = pack(&tiles, 15, true).unwrap();
        assert_eq!(page.name, "A3");
        for (k, a) in packed.iter().enumerate() {
            assert!(a.x - a.pad >= 460.);
            for b in &packed[..k] {
                assert!(
                    a.x - a.pad >= b.x + b.w + b.right
                        || b.x - b.pad >= a.x + a.w + a.right
                        || a.y >= b.y + b.h
                        || b.y >= a.y + a.h
                )
            }
        }
        assert_eq!(metrics(&packed, Some(&page))["outside"], 0);
    }
}
