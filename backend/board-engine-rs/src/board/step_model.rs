//! Reading a part's own STEP file so it can be embedded, unchanged, in the
//! board assembly: a Part 21 tokenizer, the model's root product and shape
//! representation, and a bounding box that never under-states the part.
use std::collections::{BTreeMap, HashMap};

/// One instance: `#id = body ;` with `body` exactly as written.
#[derive(Clone, Debug)]
struct Entity {
    id: usize,
    body: String,
}

#[derive(Clone, Debug)]
pub struct StepModel {
    entities: Vec<Entity>,
    /// The top-level PRODUCT_DEFINITION and its shape representation.
    pub root_definition: usize,
    pub root_representation: usize,
    /// An AXIS2_PLACEMENT_3D among the root representation's items.
    pub root_axis: Option<usize>,
    /// Millimetres per model length unit, when the file states one we know.
    pub unit_mm: Option<f64>,
    /// Conservative bounds in millimetres, in the model's own frame; `None`
    /// when they cannot be bounded safely (an assembly with internal
    /// transforms, or a surface whose extent is not bounded by its edges).
    pub bounds: Option<[[f64; 3]; 2]>,
    /// Why `bounds` is `None`.
    pub bounds_note: Option<String>,
}

/// Split the DATA section into entities, honouring strings and comments.
fn entities(text: &str) -> Result<Vec<Entity>, String> {
    let start = text.find("DATA;").ok_or("no DATA section")? + 5;
    let bytes = text.as_bytes();
    let mut i = start;
    let mut out = Vec::new();
    loop {
        // Skip whitespace and comments to the next `#`, or ENDSEC.
        while i < bytes.len() {
            if bytes[i].is_ascii_whitespace() {
                i += 1;
            } else if text[i..].starts_with("/*") {
                i = text[i..]
                    .find("*/")
                    .map(|e| i + e + 2)
                    .ok_or("unterminated comment")?;
            } else {
                break;
            }
        }
        if i >= bytes.len() {
            return Err("missing ENDSEC".into());
        }
        if text[i..].starts_with("ENDSEC") {
            break;
        }
        if bytes[i] != b'#' {
            return Err(format!("unexpected text at byte {i}"));
        }
        let digits_end = text[i + 1..]
            .find(|c: char| !c.is_ascii_digit())
            .map(|e| i + 1 + e)
            .ok_or("truncated entity")?;
        let id: usize = text[i + 1..digits_end]
            .parse()
            .map_err(|_| "bad entity id")?;
        let eq = text[digits_end..]
            .find('=')
            .map(|e| digits_end + e)
            .ok_or("missing =")?;
        let mut j = eq + 1;
        let mut in_string = false;
        while j < bytes.len() {
            let b = bytes[j];
            if in_string {
                if b == b'\'' {
                    if bytes.get(j + 1) == Some(&b'\'') {
                        j += 1;
                    } else {
                        in_string = false;
                    }
                }
            } else if b == b'\'' {
                in_string = true;
            } else if b == b';' {
                break;
            } else if b == b'/' && bytes.get(j + 1) == Some(&b'*') {
                j = text[j..]
                    .find("*/")
                    .map(|e| j + e + 1)
                    .ok_or("unterminated comment")?;
            }
            j += 1;
        }
        if j >= bytes.len() {
            return Err("unterminated entity".into());
        }
        out.push(Entity {
            id,
            body: text[eq + 1..j].trim().to_string(),
        });
        i = j + 1;
    }
    Ok(out)
}

/// The keyword of a simple instance (`NAME(...)`), or "" for a complex one.
fn keyword(body: &str) -> &str {
    let name = body.split('(').next().unwrap_or("").trim();
    if name.is_empty() {
        ""
    } else {
        name
    }
}

/// Top-level arguments of a simple instance, raw.
fn args(body: &str) -> Vec<&str> {
    let Some(open) = body.find('(') else {
        return vec![];
    };
    let inner = &body[open + 1..body.rfind(')').unwrap_or(body.len())];
    let mut out = Vec::new();
    let (mut depth, mut in_string, mut from) = (0i32, false, 0usize);
    let bytes = inner.as_bytes();
    let mut k = 0;
    while k < bytes.len() {
        let b = bytes[k];
        if in_string {
            if b == b'\'' {
                if bytes.get(k + 1) == Some(&b'\'') {
                    k += 1;
                } else {
                    in_string = false;
                }
            }
        } else {
            match b {
                b'\'' => in_string = true,
                b'(' => depth += 1,
                b')' => depth -= 1,
                b',' if depth == 0 => {
                    out.push(inner[from..k].trim());
                    from = k + 1;
                }
                _ => {}
            }
        }
        k += 1;
    }
    out.push(inner[from..].trim());
    out
}

fn reference(arg: &str) -> Option<usize> {
    arg.trim().strip_prefix('#')?.parse().ok()
}

fn references(list: &str) -> Vec<usize> {
    list.trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .filter_map(reference)
        .collect()
}

fn numbers(list: &str) -> Option<Vec<f64>> {
    list.trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .map(|v| v.trim().parse::<f64>().ok())
        .collect()
}

/// Rewrite every `#n` outside strings through `map`.
fn renumber(body: &str, map: &HashMap<usize, usize>) -> String {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len() + 16);
    let mut in_string = false;
    let mut k = 0;
    while k < bytes.len() {
        let b = bytes[k];
        if in_string {
            out.push(b as char);
            if b == b'\'' {
                if bytes.get(k + 1) == Some(&b'\'') {
                    out.push('\'');
                    k += 1;
                } else {
                    in_string = false;
                }
            }
            k += 1;
            continue;
        }
        if b == b'\'' {
            in_string = true;
            out.push('\'');
            k += 1;
        } else if b == b'#' {
            let end = body[k + 1..]
                .find(|c: char| !c.is_ascii_digit())
                .map(|e| k + 1 + e)
                .unwrap_or(body.len());
            match body[k + 1..end]
                .parse::<usize>()
                .ok()
                .and_then(|n| map.get(&n))
            {
                Some(new) => out.push_str(&format!("#{new}")),
                None => out.push_str(&body[k..end]),
            }
            k = end;
        } else {
            // Copy one UTF-8 character.
            let ch = body[k..].chars().next().unwrap();
            out.push(ch);
            k += ch.len_utf8();
        }
    }
    out
}

impl StepModel {
    pub fn parse(text: &str) -> Result<Self, String> {
        let entities = entities(text)?;
        let by_id: HashMap<usize, &str> =
            entities.iter().map(|e| (e.id, e.body.as_str())).collect();
        let kind = |id: usize| by_id.get(&id).map(|b| keyword(b)).unwrap_or("");

        // Root product definition: one that no assembly usage names as a child.
        let mut definitions = Vec::new();
        let mut children = std::collections::HashSet::new();
        for e in &entities {
            match keyword(&e.body) {
                "PRODUCT_DEFINITION" => definitions.push(e.id),
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE" => {
                    if let Some(child) = args(&e.body).get(4).and_then(|a| reference(a)) {
                        children.insert(child);
                    }
                }
                _ => {}
            }
        }
        let roots: Vec<usize> = definitions
            .into_iter()
            .filter(|d| !children.contains(d))
            .collect();
        let [root_definition] = roots[..] else {
            return Err(format!("{} top-level products (expected one)", roots.len()));
        };
        let shapes: Vec<usize> = entities
            .iter()
            .filter(|e| keyword(&e.body) == "PRODUCT_DEFINITION_SHAPE")
            .filter(|e| args(&e.body).get(2).and_then(|a| reference(a)) == Some(root_definition))
            .map(|e| e.id)
            .collect();
        let root_representation = entities
            .iter()
            .filter(|e| keyword(&e.body) == "SHAPE_DEFINITION_REPRESENTATION")
            .filter_map(|e| {
                let a = args(&e.body);
                shapes
                    .contains(&reference(a.first()?)?)
                    .then(|| reference(a.get(1)?))
                    .flatten()
            })
            .next()
            .ok_or("the root product has no shape representation")?;
        let root_axis = by_id
            .get(&root_representation)
            .and_then(|body| args(body).get(1).map(|list| references(list)))
            .unwrap_or_default()
            .into_iter()
            .find(|&item| kind(item) == "AXIS2_PLACEMENT_3D");

        // Length unit.
        let unit_mm = entities.iter().find_map(|e| {
            let b = e.body.replace(' ', "");
            if !b.contains("LENGTH_UNIT") {
                return None;
            }
            if b.contains("SI_UNIT(.MILLI.,.METRE.)") {
                Some(1.0)
            } else if b.contains("SI_UNIT($,.METRE.)") {
                Some(1000.0)
            } else if b.contains("SI_UNIT(.CENTI.,.METRE.)") {
                Some(10.0)
            } else if b.to_ascii_uppercase().contains("'INCH'") {
                Some(25.4)
            } else {
                None
            }
        });

        let mut model = StepModel {
            entities: entities.clone(),
            root_definition,
            root_representation,
            root_axis,
            unit_mm,
            bounds: None,
            bounds_note: None,
        };
        if let Some(scale) = unit_mm {
            match (Bounder { by_id: &by_id }).representation_tree(root_representation) {
                Ok(Some(b)) => {
                    model.bounds = Some([b[0].map(|v| v * scale), b[1].map(|v| v * scale)]);
                }
                Ok(None) => model.bounds_note = Some("no geometry to bound".into()),
                Err(note) => model.bounds_note = Some(note),
            }
        } else {
            model.bounds_note = Some("the model's length unit is not recognised".into());
        }
        Ok(model)
    }

    /// Entities renumbered to start at `first`; returns the id map's size.
    pub(crate) fn renumbered(&self, first: usize) -> (Vec<(usize, String)>, HashMap<usize, usize>) {
        let map: HashMap<usize, usize> = self
            .entities
            .iter()
            .enumerate()
            .map(|(k, e)| (e.id, first + k))
            .collect();
        let out = self
            .entities
            .iter()
            .map(|e| (map[&e.id], renumber(&e.body, &map)))
            .collect();
        (out, map)
    }
}

type Box3 = [[f64; 3]; 2];
/// A rigid transform: rows of [R | t].
type Affine = [[f64; 4]; 3];
const IDENTITY: Affine = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

fn compose(a: &Affine, b: &Affine) -> Affine {
    let mut out = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            out[i][j] =
                (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>() + if j == 3 { a[i][3] } else { 0.0 };
        }
    }
    out
}

fn inverse(a: &Affine) -> Affine {
    let mut out = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[j][i];
        }
        out[i][3] = -(0..3).map(|k| a[k][i] * a[k][3]).sum::<f64>();
    }
    out
}

fn transform_box(t: &Affine, b: &Box3) -> Box3 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for x in [b[0][0], b[1][0]] {
        for y in [b[0][1], b[1][1]] {
            for z in [b[0][2], b[1][2]] {
                for i in 0..3 {
                    let v = t[i][0] * x + t[i][1] * y + t[i][2] * z + t[i][3];
                    lo[i] = lo[i].min(v);
                    hi[i] = hi[i].max(v);
                }
            }
        }
    }
    [lo, hi]
}

fn union(a: Option<Box3>, b: Box3) -> Option<Box3> {
    Some(match a {
        None => b,
        Some(a) => [
            [0, 1, 2].map(|k| a[0][k].min(b[0][k])),
            [0, 1, 2].map(|k| a[1][k].max(b[1][k])),
        ],
    })
}

/// Conservative bounds from what bounds every face: vertices, spline control
/// points, the full extent of circles, ellipses, spheres and tori, and the
/// full revolution of a swept profile. Assemblies are followed through
/// their placements.
struct Bounder<'a> {
    by_id: &'a HashMap<usize, &'a str>,
}

impl Bounder<'_> {
    fn body(&self, id: usize) -> Option<&str> {
        self.by_id.get(&id).copied()
    }

    fn point(&self, id: usize) -> Option<[f64; 3]> {
        let body = self.body(id)?;
        if keyword(body) != "CARTESIAN_POINT" {
            return None;
        }
        let v = numbers(args(body).get(1)?)?;
        // A 2D point lives in a curve's or surface's parameter space, not
        // in the model.
        (v.len() == 3).then(|| [v[0], v[1], v[2]])
    }

    fn direction(&self, id: Option<usize>, default: [f64; 3]) -> [f64; 3] {
        id.and_then(|id| {
            let v = numbers(args(self.body(id)?).get(1)?)?;
            let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            (n > 0.0 && v.len() == 3).then(|| [v[0] / n, v[1] / n, v[2] / n])
        })
        .unwrap_or(default)
    }

    /// AXIS2_PLACEMENT_3D (or AXIS1_PLACEMENT) as location + Z axis.
    fn axis(&self, id: usize) -> Option<([f64; 3], [f64; 3])> {
        let a = args(self.body(id)?);
        let location = self.point(reference(a.get(1)?)?)?;
        Some((
            location,
            self.direction(a.get(2).and_then(|s| reference(s)), [0.0, 0.0, 1.0]),
        ))
    }

    /// AXIS2_PLACEMENT_3D as a frame.
    fn frame(&self, id: usize) -> Option<Affine> {
        let a = args(self.body(id)?);
        let o = self.point(reference(a.get(1)?)?)?;
        let z = self.direction(a.get(2).and_then(|s| reference(s)), [0.0, 0.0, 1.0]);
        let mut x = self.direction(a.get(3).and_then(|s| reference(s)), [1.0, 0.0, 0.0]);
        let d = x[0] * z[0] + x[1] * z[1] + x[2] * z[2];
        x = [x[0] - d * z[0], x[1] - d * z[1], x[2] - d * z[2]];
        let n = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        if n < 1e-12 {
            x = if z[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let d = x[0] * z[0] + x[1] * z[1] + x[2] * z[2];
            x = [x[0] - d * z[0], x[1] - d * z[1], x[2] - d * z[2]];
        }
        let n = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        let x = x.map(|v| v / n);
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        Some([
            [x[0], y[0], z[0], o[0]],
            [x[1], y[1], z[1], o[1]],
            [x[2], y[2], z[2], o[2]],
        ])
    }

    /// Points whose convex hull holds a swept profile curve.
    fn curve_points(&self, id: usize, out: &mut Vec<[f64; 3]>, depth: usize) -> Result<(), String> {
        let body = self.body(id).ok_or("dangling curve")?;
        let a = args(body);
        let kind = keyword(body);
        match kind {
            "LINE" => Ok(()), // a revolved line is bounded by its edge circles
            "TRIMMED_CURVE" if depth < 8 => self.curve_points(
                reference(a.get(1).ok_or("bad curve")?).ok_or("bad curve")?,
                out,
                depth + 1,
            ),
            "CIRCLE" | "ELLIPSE" => {
                let (c, n) = a
                    .get(1)
                    .and_then(|s| reference(s))
                    .and_then(|i| self.axis(i))
                    .ok_or("bad circle")?;
                let r = a[2..]
                    .iter()
                    .filter_map(|v| v.parse::<f64>().ok())
                    .fold(0.0, f64::max);
                let reach = n.map(|v| r * (1.0 - v * v).max(0.0).sqrt());
                for sx in [-1.0, 1.0] {
                    for sy in [-1.0, 1.0] {
                        for sz in [-1.0, 1.0] {
                            out.push([
                                c[0] + sx * reach[0],
                                c[1] + sy * reach[1],
                                c[2] + sz * reach[2],
                            ]);
                        }
                    }
                }
                Ok(())
            }
            "POLYLINE" => {
                out.extend(
                    a.get(1)
                        .map(|l| references(l))
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|i| self.point(i)),
                );
                Ok(())
            }
            k if k.starts_with("B_SPLINE") || k.is_empty() && body.contains("B_SPLINE") => {
                out.extend(
                    control_points(body)
                        .into_iter()
                        .filter_map(|i| self.point(i)),
                );
                Ok(())
            }
            other => Err(format!(
                "the model revolves a {other}, whose extent is not bounded here"
            )),
        }
    }

    /// Bounds of the geometry reachable from `items`, not crossing into
    /// mapped representations (the tree walk places those).
    fn geometry(&self, items: &[usize]) -> Result<Option<Box3>, String> {
        let mut seen = std::collections::HashSet::new();
        let mut stack: Vec<usize> = items.to_vec();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut add = |p: [f64; 3], reach: [f64; 3]| {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k] - reach[k]);
                hi[k] = hi[k].max(p[k] + reach[k]);
            }
        };
        let ring = |axis: [f64; 3], r: f64| axis.map(|n| r * (1.0 - n * n).max(0.0).sqrt());
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(body) = self.body(id) else { continue };
            let kind = keyword(body);
            if matches!(kind, "MAPPED_ITEM" | "REPRESENTATION_MAP") {
                continue;
            }
            let a = args(body);
            match kind {
                // A face's curves in its surface's (u, v) parameter space:
                // only the surface itself is model geometry.
                "DEFINITIONAL_REPRESENTATION" => continue,
                "PCURVE" => {
                    if let Some(surface) = a.get(1).and_then(|s| reference(s)) {
                        stack.push(surface);
                    }
                    continue;
                }
                "CIRCLE" | "ELLIPSE"
                    if a.get(1)
                        .and_then(|s| reference(s))
                        .and_then(|i| self.body(i))
                        .is_some_and(|b| keyword(b) == "AXIS2_PLACEMENT_2D") =>
                {
                    continue
                }
                "VERTEX_POINT" => {
                    if let Some(p) = a
                        .get(1)
                        .and_then(|s| reference(s))
                        .and_then(|i| self.point(i))
                    {
                        add(p, [0.0; 3]);
                    }
                }
                "CIRCLE" | "ELLIPSE" => {
                    let (c, n) = a
                        .get(1)
                        .and_then(|s| reference(s))
                        .and_then(|i| self.axis(i))
                        .ok_or("bad circle")?;
                    let r = a[2..]
                        .iter()
                        .filter_map(|v| v.parse::<f64>().ok())
                        .fold(0.0, f64::max);
                    add(c, ring(n, r));
                }
                "SPHERICAL_SURFACE" => {
                    let (c, _) = a
                        .get(1)
                        .and_then(|s| reference(s))
                        .and_then(|i| self.axis(i))
                        .ok_or("bad sphere")?;
                    let r: f64 = a.get(2).and_then(|v| v.parse().ok()).ok_or("bad sphere")?;
                    add(c, [r; 3]);
                }
                "TOROIDAL_SURFACE" => {
                    let (c, n) = a
                        .get(1)
                        .and_then(|s| reference(s))
                        .and_then(|i| self.axis(i))
                        .ok_or("bad torus")?;
                    let big: f64 = a.get(2).and_then(|v| v.parse().ok()).ok_or("bad torus")?;
                    let small: f64 = a.get(3).and_then(|v| v.parse().ok()).ok_or("bad torus")?;
                    let planar = ring(n, big + small);
                    add(c, [0, 1, 2].map(|k| planar[k] + small * n[k].abs()));
                }
                "SURFACE_OF_REVOLUTION" => {
                    let curve = a
                        .get(1)
                        .and_then(|s| reference(s))
                        .ok_or("bad revolution")?;
                    let (origin, axis) = a
                        .get(2)
                        .and_then(|s| reference(s))
                        .and_then(|i| self.axis(i))
                        .ok_or("bad revolution")?;
                    let mut points = Vec::new();
                    self.curve_points(curve, &mut points, 0)?;
                    for p in points {
                        let v = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
                        let h = v[0] * axis[0] + v[1] * axis[1] + v[2] * axis[2];
                        let radial = [v[0] - h * axis[0], v[1] - h * axis[1], v[2] - h * axis[2]];
                        let r =
                            (radial[0] * radial[0] + radial[1] * radial[1] + radial[2] * radial[2])
                                .sqrt();
                        add([0, 1, 2].map(|k| origin[k] + h * axis[k]), ring(axis, r));
                    }
                }
                "OFFSET_SURFACE" | "OFFSET_CURVE_3D" | "DEGENERATE_TOROIDAL_SURFACE" => {
                    return Err(format!(
                        "the model uses {kind}, whose extent is not bounded here"
                    ));
                }
                k if k.starts_with("B_SPLINE") || k.is_empty() && body.contains("B_SPLINE") => {
                    for i in control_points(body) {
                        if let Some(p) = self.point(i) {
                            add(p, [0.0; 3]);
                        }
                    }
                }
                "POLYLINE" => {
                    for i in a.get(1).map(|l| references(l)).unwrap_or_default() {
                        if let Some(p) = self.point(i) {
                            add(p, [0.0; 3]);
                        }
                    }
                }
                _ => {}
            }
            stack.extend(control_points(body));
        }
        Ok(lo.iter().all(|v| v.is_finite()).then_some([lo, hi]))
    }

    /// Bounds of a representation and everything placed in it, in its frame.
    fn representation_tree(&self, root: usize) -> Result<Option<Box3>, String> {
        // parent representation -> (child representation, child-to-parent)
        let mut children: HashMap<usize, Vec<(usize, Affine)>> = HashMap::new();
        for (&id, body) in self.by_id.iter() {
            let kind = keyword(body);
            if kind.is_empty() && body.contains("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") {
                let rel =
                    section(body, "REPRESENTATION_RELATIONSHIP(").ok_or("bad relationship")?;
                let ra = args(rel);
                let (child, parent) = (
                    ra.get(2)
                        .and_then(|s| reference(s))
                        .ok_or("bad relationship")?,
                    ra.get(3)
                        .and_then(|s| reference(s))
                        .ok_or("bad relationship")?,
                );
                let with = section(body, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(")
                    .ok_or("bad relationship")?;
                let idt = args(with)
                    .first()
                    .and_then(|s| reference(s))
                    .ok_or("bad relationship")?;
                let ta = args(self.body(idt).ok_or("dangling transformation")?);
                if keyword(self.body(idt).unwrap()) != "ITEM_DEFINED_TRANSFORMATION" {
                    return Err("the model places a part with an unsupported transformation".into());
                }
                let a1 = self
                    .frame(
                        ta.get(2)
                            .and_then(|s| reference(s))
                            .ok_or("bad transformation")?,
                    )
                    .ok_or("bad transformation")?;
                let a2 = self
                    .frame(
                        ta.get(3)
                            .and_then(|s| reference(s))
                            .ok_or("bad transformation")?,
                    )
                    .ok_or("bad transformation")?;
                children
                    .entry(parent)
                    .or_default()
                    .push((child, compose(&a2, &inverse(&a1))));
            } else if kind == "SHAPE_REPRESENTATION_RELATIONSHIP" {
                let a = args(body);
                if let (Some(x), Some(y)) = (
                    a.get(2).and_then(|s| reference(s)),
                    a.get(3).and_then(|s| reference(s)),
                ) {
                    children.entry(x).or_default().push((y, IDENTITY));
                    children.entry(y).or_default().push((x, IDENTITY));
                }
            } else if kind == "MAPPED_ITEM" {
                let _ = id;
            }
        }
        let mut total = None;
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![(root, IDENTITY, 0usize)];
        while let Some((rep, placed, depth)) = stack.pop() {
            if depth > 32
                || !seen.insert((
                    rep,
                    placed
                        .iter()
                        .flatten()
                        .map(|v| (v * 1e6).round() as i64)
                        .collect::<Vec<_>>(),
                ))
            {
                continue;
            }
            let items = self
                .body(rep)
                .and_then(|b| args(b).get(1).map(|l| references(l)))
                .unwrap_or_default();
            if let Some(b) = self.geometry(&items)? {
                total = union(total, transform_box(&placed, &b));
            }
            for &item in &items {
                let Some(body) = self.body(item) else {
                    continue;
                };
                if keyword(body) == "MAPPED_ITEM" {
                    let a = args(body);
                    let map = self
                        .body(
                            a.get(1)
                                .and_then(|s| reference(s))
                                .ok_or("bad mapped item")?,
                        )
                        .ok_or("bad mapped item")?;
                    let ma = args(map);
                    let origin = self
                        .frame(ma.first().and_then(|s| reference(s)).ok_or("bad map")?)
                        .ok_or("bad map")?;
                    let mapped = ma.get(1).and_then(|s| reference(s)).ok_or("bad map")?;
                    let target = self
                        .frame(
                            a.get(2)
                                .and_then(|s| reference(s))
                                .ok_or("bad mapped item")?,
                        )
                        .ok_or("bad mapped item")?;
                    stack.push((
                        mapped,
                        compose(&placed, &compose(&target, &inverse(&origin))),
                        depth + 1,
                    ));
                }
            }
            for (child, t) in children.get(&rep).cloned().unwrap_or_default() {
                stack.push((child, compose(&placed, &t), depth + 1));
            }
        }
        Ok(total)
    }
}

/// The text of one partial instance inside a complex instance, from its
/// keyword through its matching parenthesis.
fn section<'a>(body: &'a str, head: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(k) = body[from..].find(head) {
        let start = from + k;
        // A whole keyword: not the tail of a longer one.
        let prev = body[..start].chars().last();
        if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            from = start + head.len();
            continue;
        }
        let open = start + head.len() - 1;
        let mut depth = 0;
        for (i, ch) in body[open..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&body[start..open + i + 1]);
                    }
                }
                _ => {}
            }
        }
        return None;
    }
    None
}


/// Every `#n` in a spline instance that names a CARTESIAN_POINT (control
/// points); simple and complex instances alike.
fn control_points(body: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut k = 0;
    while k < bytes.len() {
        if bytes[k] == b'#' {
            let end = body[k + 1..]
                .find(|c: char| !c.is_ascii_digit())
                .map(|e| k + 1 + e)
                .unwrap_or(body.len());
            if let Ok(n) = body[k + 1..end].parse() {
                out.push(n);
            }
            k = end;
        } else {
            k += 1;
        }
    }
    out
}

/// Embedded models keyed by id, each parsed once per export.
#[derive(Default)]
pub struct ModelCache {
    pub parsed: BTreeMap<String, Result<StepModel, String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
#1=APPLICATION_CONTEXT('core');\n\
#2=PRODUCT_CONTEXT('',#1,'mechanical');\n\
#3=PRODUCT('R','R;0603 /* not a comment */','',(#2));\n\
#4=PRODUCT_DEFINITION_FORMATION('','',#3);\n\
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
#6=PRODUCT_DEFINITION('design','',#4,#5);\n\
#7=PRODUCT_DEFINITION_SHAPE('','',#6);\n\
#8=SHAPE_DEFINITION_REPRESENTATION(#7,#9);\n\
#9=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#20,#10),#30);\n\
#10=AXIS2_PLACEMENT_3D('',#11,#12,#13);\n\
#11=CARTESIAN_POINT('',(0.,0.,0.));\n\
#12=DIRECTION('',(0.,0.,1.));\n\
#13=DIRECTION('',(1.,0.,0.));\n\
#14=CARTESIAN_POINT('',(-0.8,-0.4,0.));\n\
#15=VERTEX_POINT('',#14);\n\
#16=CARTESIAN_POINT('',(0.8,0.4,0.45));\n\
#17=VERTEX_POINT('',#16);\n\
/* a comment; with a semicolon */\n\
#18=CARTESIAN_POINT('',(0.,0.,0.45));\n\
#19=AXIS2_PLACEMENT_3D('',#18,#12,#13);\n\
#21=CIRCLE('',#19,1.);\n\
#20=MANIFOLD_SOLID_BREP('it''s',#22);\n\
#22=CLOSED_SHELL('',(#15,#17,#21));\n\
#30=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#31)) REPRESENTATION_CONTEXT('',''));\n\
#31=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
ENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn finds_the_root_units_and_safe_bounds() {
        let m = StepModel::parse(MODEL).unwrap();
        assert_eq!(
            (m.root_definition, m.root_representation, m.root_axis),
            (6, 9, Some(10))
        );
        assert_eq!(m.unit_mm, Some(1.0));
        // The horizontal circle reaches ±1 in x and y but adds no height.
        assert_eq!(m.bounds, Some([[-1.0, -1.0, 0.0], [1.0, 1.0, 0.45]]));
    }

    #[test]
    fn renumbering_leaves_strings_alone() {
        let m = StepModel::parse(MODEL).unwrap();
        let (out, map) = m.renumbered(100);
        assert_eq!(map[&1], 100);
        let product = &out.iter().find(|(id, _)| *id == map[&3]).unwrap().1;
        assert_eq!(
            product,
            &format!(
                "PRODUCT('R','R;0603 /* not a comment */','',(#{}))",
                map[&2]
            )
        );
        let solid = &out.iter().find(|(id, _)| *id == map[&20]).unwrap().1;
        assert_eq!(
            solid,
            &format!("MANIFOLD_SOLID_BREP('it''s',#{})", map[&22])
        );
    }

    #[test]
    fn inch_models_scale_and_placed_children_are_followed() {
        let inch = MODEL.replace(
            "SI_UNIT(.MILLI.,.METRE.)",
            "CONVERSION_BASED_UNIT('INCH',#32)",
        );
        let m = StepModel::parse(&inch).unwrap();
        assert_eq!(m.unit_mm, Some(25.4));
        assert_eq!(m.bounds.unwrap()[1][2], 0.45 * 25.4);
        // The root holds nothing itself; a child representation holding the
        // geometry is placed 2 mm up and turned 90° about Z.
        let assembly = MODEL
            .replace("#9=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#20,#10),#30);",
                "#9=SHAPE_REPRESENTATION('',(#10),#30);\n#50=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#20,#10),#30);\n\
#51=CARTESIAN_POINT('',(0.,0.,2.));\n#52=DIRECTION('',(0.,1.,0.));\n#53=AXIS2_PLACEMENT_3D('',#51,#12,#52);\n\
#54=ITEM_DEFINED_TRANSFORMATION('','',#10,#53);\n\
#55=(REPRESENTATION_RELATIONSHIP('','',#50,#9) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#54) SHAPE_REPRESENTATION_RELATIONSHIP());");
        let m = StepModel::parse(&assembly).unwrap();
        assert_eq!(m.bounds_note, None);
        let b = m.bounds.unwrap();
        // x and y swap under the quarter turn; z rises by 2.
        let near = |a: [f64; 3], e: [f64; 3]| a.iter().zip(e).all(|(x, y)| (x - y).abs() < 1e-9);
        assert!(
            near(b[0], [-1.0, -1.0, 2.0]) && near(b[1], [1.0, 1.0, 2.45]),
            "{b:?}"
        );
    }

    #[test]
    fn a_revolved_profile_is_bounded_by_its_full_turn() {
        // A dome profile: a spline from (0,0,5) to (4,0,0) revolved about Z.
        let dome = MODEL.replace(
            "#22=CLOSED_SHELL('',(#15,#17,#21));",
            "#22=CLOSED_SHELL('',(#60));\n#60=ADVANCED_FACE('',(),#61,.T.);\n\
#61=SURFACE_OF_REVOLUTION('',#62,#65);\n#62=B_SPLINE_CURVE_WITH_KNOTS('',1,(#63,#64),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n\
#63=CARTESIAN_POINT('',(0.,0.,5.));\n#64=CARTESIAN_POINT('',(4.,0.,0.));\n#65=AXIS1_PLACEMENT('',#11,#12);",
        );
        let m = StepModel::parse(&dome).unwrap();
        let b = m.bounds.unwrap();
        assert_eq!((b[0][0], b[1][1], b[1][2]), (-4.0, 4.0, 5.0));
    }
}

#[cfg(test)]
mod dump {
    /// Explicit offline check: bounds of every model in a directory, as JSON
    /// lines, for comparison with an external STEP reader.
    #[test]
    #[ignore = "set AIR_EDA_MODEL_DIR and AIR_EDA_MODEL_BOUNDS_OUT"]
    fn model_bounds() {
        let dir = std::env::var("AIR_EDA_MODEL_DIR").expect("models");
        let mut lines = String::new();
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        for path in paths {
            let text = std::fs::read_to_string(&path).unwrap();
            let t = std::time::Instant::now();
            let parsed = super::StepModel::parse(&text);
            let value = match parsed {
                Ok(m) => {
                    serde_json::json!({"file": path.file_name().unwrap().to_string_lossy(), "bounds": m.bounds,
                    "note": m.bounds_note, "unit_mm": m.unit_mm, "ms": t.elapsed().as_secs_f64() * 1e3})
                }
                Err(e) => {
                    serde_json::json!({"file": path.file_name().unwrap().to_string_lossy(), "error": e})
                }
            };
            lines.push_str(&value.to_string());
            lines.push('\n');
        }
        std::fs::write(std::env::var("AIR_EDA_MODEL_BOUNDS_OUT").unwrap(), lines).unwrap();
    }
}
