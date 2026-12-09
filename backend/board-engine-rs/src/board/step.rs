//! A small ISO 10303-21 (STEP AP214) writer for exact extruded solids and
//! the assembly structure that places them. Everything is in millimetres in
//! a right-handed frame with +Z up. Output is deterministic: the same input
//! always yields the same bytes, so a file can be identified by its hash.

/// A planar profile edge in millimetres (Y up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge2 {
    Line {
        a: [f64; 2],
        b: [f64; 2],
    },
    /// Circular arc from `a` to `b` about `center`, counter-clockwise when
    /// `ccw`. A full circle is two arcs, never one edge with `a == b`.
    Arc {
        a: [f64; 2],
        b: [f64; 2],
        center: [f64; 2],
        ccw: bool,
    },
}

impl Edge2 {
    pub fn start(&self) -> [f64; 2] {
        match *self {
            Edge2::Line { a, .. } | Edge2::Arc { a, .. } => a,
        }
    }
    pub fn end(&self) -> [f64; 2] {
        match *self {
            Edge2::Line { b, .. } | Edge2::Arc { b, .. } => b,
        }
    }
    pub fn reversed(&self) -> Self {
        match *self {
            Edge2::Line { a, b } => Edge2::Line { a: b, b: a },
            Edge2::Arc { a, b, center, ccw } => Edge2::Arc {
                a: b,
                b: a,
                center,
                ccw: !ccw,
            },
        }
    }
    /// Counter-clockwise sweep of an arc in radians, in (0, 2π].
    fn sweep(center: [f64; 2], a: [f64; 2], b: [f64; 2], ccw: bool) -> f64 {
        let start = (a[1] - center[1]).atan2(a[0] - center[0]);
        let end = (b[1] - center[1]).atan2(b[0] - center[0]);
        let mut sweep = if ccw { end - start } else { start - end };
        while sweep <= 1e-12 {
            sweep += std::f64::consts::TAU;
        }
        sweep
    }
    /// Points along the edge (excluding the end point), for area, bounds and
    /// containment estimates. Exact geometry is written separately.
    pub fn sample(&self, out: &mut Vec<[f64; 2]>) {
        match *self {
            Edge2::Line { a, .. } => out.push(a),
            Edge2::Arc { a, b, center, ccw } => {
                let r = (a[0] - center[0]).hypot(a[1] - center[1]);
                let sweep = Self::sweep(center, a, b, ccw);
                let steps = ((sweep / std::f64::consts::TAU) * 256.0).ceil().max(4.0) as usize;
                let start = (a[1] - center[1]).atan2(a[0] - center[0]);
                let sign = if ccw { 1.0 } else { -1.0 };
                for i in 0..steps {
                    let t = start + sign * sweep * i as f64 / steps as f64;
                    out.push([center[0] + r * t.cos(), center[1] + r * t.sin()]);
                }
            }
        }
    }
    /// Exact axis-aligned bounds: end points plus any cardinal extreme the
    /// arc sweeps through.
    pub fn extend_bounds(&self, min: &mut [f64; 2], max: &mut [f64; 2]) {
        let mut add = |p: [f64; 2]| {
            min[0] = min[0].min(p[0]);
            min[1] = min[1].min(p[1]);
            max[0] = max[0].max(p[0]);
            max[1] = max[1].max(p[1]);
        };
        add(self.start());
        add(self.end());
        if let Edge2::Arc { a, b, center, ccw } = *self {
            let r = (a[0] - center[0]).hypot(a[1] - center[1]);
            let start = (a[1] - center[1]).atan2(a[0] - center[0]);
            let sweep = Self::sweep(center, a, b, ccw);
            for k in 0..4 {
                let angle = k as f64 * std::f64::consts::FRAC_PI_2;
                let offset = if ccw { angle - start } else { start - angle }
                    .rem_euclid(std::f64::consts::TAU);
                if offset < sweep {
                    add([center[0] + r * angle.cos(), center[1] + r * angle.sin()]);
                }
            }
        }
    }
}

/// A closed loop of consecutive edges.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop2(pub Vec<Edge2>);

impl Loop2 {
    pub fn polygon(&self) -> Vec<[f64; 2]> {
        let mut points = Vec::new();
        for edge in &self.0 {
            edge.sample(&mut points);
        }
        points
    }
    /// Signed area (positive when counter-clockwise), from a fine sampling.
    pub fn signed_area(&self) -> f64 {
        let p = self.polygon();
        let n = p.len();
        (0..n)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % n]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            / 2.0
    }
    pub fn reversed(&self) -> Self {
        Loop2(self.0.iter().rev().map(Edge2::reversed).collect())
    }
    fn oriented(&self, ccw: bool) -> Self {
        if (self.signed_area() > 0.0) == ccw {
            self.clone()
        } else {
            self.reversed()
        }
    }
    /// A circle as two half arcs, counter-clockwise.
    pub fn circle(center: [f64; 2], r: f64) -> Self {
        let a = [center[0] + r, center[1]];
        let b = [center[0] - r, center[1]];
        Loop2(vec![
            Edge2::Arc {
                a,
                b,
                center,
                ccw: true,
            },
            Edge2::Arc {
                a: b,
                b: a,
                center,
                ccw: true,
            },
        ])
    }
    /// A slot (stadium): `length` is the overall long-axis length, `width`
    /// the drill diameter, `angle` the long axis in radians.
    pub fn slot(center: [f64; 2], length: f64, width: f64, angle: f64) -> Self {
        let r = width / 2.0;
        let half = ((length - width) / 2.0).max(0.0);
        if half <= 1e-9 {
            return Self::circle(center, r);
        }
        let (c, s) = (angle.cos(), angle.sin());
        let at = |u: f64, v: f64| [center[0] + u * c - v * s, center[1] + u * s + v * c];
        let (p1, p2, p3, p4) = (at(half, -r), at(half, r), at(-half, r), at(-half, -r));
        Loop2(vec![
            Edge2::Arc {
                a: p1,
                b: p2,
                center: at(half, 0.0),
                ccw: true,
            },
            Edge2::Line { a: p2, b: p3 },
            Edge2::Arc {
                a: p3,
                b: p4,
                center: at(-half, 0.0),
                ccw: true,
            },
            Edge2::Line { a: p4, b: p1 },
        ])
    }
    pub fn rect(min: [f64; 2], max: [f64; 2]) -> Self {
        let (a, b, c, d) = (min, [max[0], min[1]], max, [min[0], max[1]]);
        Loop2(vec![
            Edge2::Line { a, b },
            Edge2::Line { a: b, b: c },
            Edge2::Line { a: c, b: d },
            Edge2::Line { a: d, b: a },
        ])
    }

    /// A rectangle with rounded corners of radius `radius`, counter-clockwise.
    pub fn rounded_rect(min: [f64; 2], max: [f64; 2], radius: f64) -> Self {
        let w = max[0] - min[0];
        let h = max[1] - min[1];
        let r = radius.min(w * 0.49).min(h * 0.49);
        if r <= 1e-4 {
            return Self::rect(min, max);
        }
        let (x0, y0, x1, y1) = (min[0], min[1], max[0], max[1]);
        let mut edges = Vec::with_capacity(8);
        let push_line = |edges: &mut Vec<Edge2>, a: [f64; 2], b: [f64; 2]| {
            if (b[0] - a[0]).hypot(b[1] - a[1]) > 1e-6 {
                edges.push(Edge2::Line { a, b });
            }
        };
        push_line(&mut edges, [x0 + r, y0], [x1 - r, y0]);
        edges.push(Edge2::Arc {
            a: [x1 - r, y0],
            b: [x1, y0 + r],
            center: [x1 - r, y0 + r],
            ccw: true,
        });
        push_line(&mut edges, [x1, y0 + r], [x1, y1 - r]);
        edges.push(Edge2::Arc {
            a: [x1, y1 - r],
            b: [x1 - r, y1],
            center: [x1 - r, y1 - r],
            ccw: true,
        });
        push_line(&mut edges, [x1 - r, y1], [x0 + r, y1]);
        edges.push(Edge2::Arc {
            a: [x0 + r, y1],
            b: [x0, y1 - r],
            center: [x0 + r, y1 - r],
            ccw: true,
        });
        push_line(&mut edges, [x0, y1 - r], [x0, y0 + r]);
        edges.push(Edge2::Arc {
            a: [x0, y0 + r],
            b: [x0 + r, y0],
            center: [x0 + r, y0 + r],
            ccw: true,
        });
        Loop2(edges)
    }

    /// Mirror this loop across the X axis (negating Y).
    pub fn mirror_y(&self) -> Self {
        Loop2(
            self.0
                .iter()
                .map(|e| match *e {
                    Edge2::Line { a, b } => Edge2::Line {
                        a: [a[0], -a[1]],
                        b: [b[0], -b[1]],
                    },
                    Edge2::Arc { a, b, center, ccw } => Edge2::Arc {
                        a: [a[0], -a[1]],
                        b: [b[0], -b[1]],
                        center: [center[0], -center[1]],
                        ccw: !ccw,
                    },
                })
                .collect(),
        )
    }
}

/// RGB in 0..1.
pub type Rgb = [f64; 3];

/// Entity ids of one product (part definition) in the file.
#[derive(Clone, Copy, Debug)]
pub struct ProductRef {
    pub definition: usize,
    pub representation: usize,
    /// The identity placement inside `representation`.
    pub origin: usize,
}

/// A rigid placement: `x` and `z` are the images of the local X and Z axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub origin: [f64; 3],
    pub z: [f64; 3],
    pub x: [f64; 3],
}

pub struct StepWriter {
    data: String,
    next: usize,
    context: usize,
    product_context: usize,
    definition_context: usize,
    styled: Vec<usize>,
}

/// A STEP real: always with a decimal point, no exponent, no negative zero.
pub fn real(value: f64) -> String {
    let value = if value.abs() < 5e-10 { 0.0 } else { value };
    let mut text = format!("{value:.9}");
    while text.ends_with('0') {
        text.pop();
    }
    text
}

/// A STEP string: quotes and backslashes escaped, non-ASCII as \X2\…\X0\.
pub fn string(value: &str) -> String {
    let mut out = String::from("'");
    let mut wide = String::new();
    let flush = |out: &mut String, wide: &mut String| {
        if !wide.is_empty() {
            out.push_str("\\X2\\");
            out.push_str(wide);
            out.push_str("\\X0\\");
            wide.clear();
        }
    };
    for ch in value.chars() {
        if ch.is_ascii() && !ch.is_ascii_control() {
            flush(&mut out, &mut wide);
            match ch {
                '\'' => out.push_str("''"),
                '\\' => out.push_str("\\\\"),
                _ => out.push(ch),
            }
        } else if ch.is_ascii_control() {
            flush(&mut out, &mut wide);
            out.push(' ');
        } else {
            let mut units = [0u16; 2];
            for unit in ch.encode_utf16(&mut units) {
                wide.push_str(&format!("{unit:04X}"));
            }
        }
    }
    flush(&mut out, &mut wide);
    out.push('\'');
    out
}

fn bool(value: bool) -> &'static str {
    if value {
        ".T."
    } else {
        ".F."
    }
}

impl Default for StepWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl StepWriter {
    pub fn new() -> Self {
        let mut w = StepWriter {
            data: String::new(),
            next: 1,
            context: 0,
            product_context: 0,
            definition_context: 0,
            styled: Vec::new(),
        };
        let app =
            w.add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')");
        w.add(&format!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
        ));
        w.product_context = w.add(&format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
        w.definition_context = w.add(&format!(
            "PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"
        ));
        let mm = w.add("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))");
        let rad = w.add("(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))");
        let sr = w.add("(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT())");
        let unc = w.add(&format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#{mm},'distance_accuracy_value','confusion accuracy')"
        ));
        w.context = w.add(&format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad},#{sr})) REPRESENTATION_CONTEXT('Context #1','3D Context with UNIT and UNCERTAINTY'))"
        ));
        w
    }

    pub fn add(&mut self, entity: &str) -> usize {
        let id = self.next;
        self.next += 1;
        self.data.push('#');
        self.data.push_str(&id.to_string());
        self.data.push('=');
        self.data.push_str(entity);
        self.data.push_str(";\n");
        id
    }

    pub fn point(&mut self, p: [f64; 3]) -> usize {
        self.add(&format!(
            "CARTESIAN_POINT('',({},{},{}))",
            real(p[0]),
            real(p[1]),
            real(p[2])
        ))
    }

    pub fn direction(&mut self, d: [f64; 3]) -> usize {
        self.add(&format!(
            "DIRECTION('',({},{},{}))",
            real(d[0]),
            real(d[1]),
            real(d[2])
        ))
    }

    pub fn axis(&mut self, origin: [f64; 3], z: [f64; 3], x: [f64; 3]) -> usize {
        let (p, z, x) = (self.point(origin), self.direction(z), self.direction(x));
        self.add(&format!("AXIS2_PLACEMENT_3D('',#{p},#{z},#{x})"))
    }

    fn vertex(&mut self, p: [f64; 3]) -> usize {
        let p = self.point(p);
        self.add(&format!("VERTEX_POINT('',#{p})"))
    }

    fn edge(&mut self, from: usize, to: usize, curve: usize, same_sense: bool) -> usize {
        self.add(&format!(
            "EDGE_CURVE('',#{from},#{to},#{curve},{})",
            bool(same_sense)
        ))
    }

    fn line(&mut self, origin: [f64; 3], direction: [f64; 3]) -> usize {
        let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
        let unit = direction.map(|v| v / length);
        let p = self.point(origin);
        let d = self.direction(unit);
        let v = self.add(&format!("VECTOR('',#{d},{})", real(length)));
        self.add(&format!("LINE('',#{p},#{v})"))
    }

    fn loop_of(&mut self, edges: &[(usize, bool)]) -> usize {
        let oriented: Vec<String> = edges
            .iter()
            .map(|&(edge, sense)| {
                format!(
                    "#{}",
                    self.add(&format!("ORIENTED_EDGE('',*,*,#{edge},{})", bool(sense)))
                )
            })
            .collect();
        self.add(&format!("EDGE_LOOP('',({}))", oriented.join(",")))
    }

    /// An exact solid: `outer` extruded from `z0` to `z1`, with `holes` cut
    /// through. Holes must lie strictly inside `outer` and not touch each
    /// other; callers check that. Returns the MANIFOLD_SOLID_BREP id.
    pub fn prism(&mut self, name: &str, outer: &Loop2, holes: &[Loop2], z0: f64, z1: f64) -> usize {
        let mut loops = vec![outer.oriented(true)];
        loops.extend(holes.iter().map(|h| h.oriented(false)));
        let mut faces = Vec::new();
        let mut top_loops = Vec::new();
        let mut bottom_loops = Vec::new();
        for profile in &loops {
            let edges = &profile.0;
            let n = edges.len();
            let bottom_v: Vec<usize> = edges
                .iter()
                .map(|e| self.vertex([e.start()[0], e.start()[1], z0]))
                .collect();
            let top_v: Vec<usize> = edges
                .iter()
                .map(|e| self.vertex([e.start()[0], e.start()[1], z1]))
                .collect();
            let mut vertical = Vec::with_capacity(n);
            for (i, e) in edges.iter().enumerate() {
                let p = e.start();
                let line = self.line([p[0], p[1], z0], [0.0, 0.0, z1 - z0]);
                vertical.push(self.edge(bottom_v[i], top_v[i], line, true));
            }
            let mut bottom_e = Vec::with_capacity(n);
            let mut top_e = Vec::with_capacity(n);
            for (i, e) in edges.iter().enumerate() {
                let j = (i + 1) % n;
                for (z, verts, out) in [(z0, &bottom_v, &mut bottom_e), (z1, &top_v, &mut top_e)] {
                    let id = match *e {
                        Edge2::Line { a, b } => {
                            let curve = self.line([a[0], a[1], z], [b[0] - a[0], b[1] - a[1], 0.0]);
                            self.edge(verts[i], verts[j], curve, true)
                        }
                        Edge2::Arc { a, center, ccw, .. } => {
                            let r = (a[0] - center[0]).hypot(a[1] - center[1]);
                            let axis = self.axis(
                                [center[0], center[1], z],
                                [0.0, 0.0, 1.0],
                                [1.0, 0.0, 0.0],
                            );
                            let curve = self.add(&format!("CIRCLE('',#{axis},{})", real(r)));
                            self.edge(verts[i], verts[j], curve, ccw)
                        }
                    };
                    out.push(id);
                }
            }
            for (i, e) in edges.iter().enumerate() {
                let j = (i + 1) % n;
                let (surface, same_sense) = match *e {
                    Edge2::Line { a, b } => {
                        let d = [b[0] - a[0], b[1] - a[1]];
                        let len = d[0].hypot(d[1]);
                        let d = [d[0] / len, d[1] / len];
                        // Material lies left of every directed edge, so the
                        // outward normal is the right-hand perpendicular.
                        let axis =
                            self.axis([a[0], a[1], z0], [d[1], -d[0], 0.0], [d[0], d[1], 0.0]);
                        (self.add(&format!("PLANE('',#{axis})")), true)
                    }
                    Edge2::Arc { a, center, ccw, .. } => {
                        let r = (a[0] - center[0]).hypot(a[1] - center[1]);
                        let axis =
                            self.axis([center[0], center[1], z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
                        (
                            self.add(&format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(r))),
                            ccw,
                        )
                    }
                };
                let lp = self.loop_of(&[
                    (bottom_e[i], true),
                    (vertical[j], true),
                    (top_e[i], false),
                    (vertical[i], false),
                ]);
                let bound = self.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
                faces.push(self.add(&format!(
                    "ADVANCED_FACE('',(#{bound}),#{surface},{})",
                    bool(same_sense)
                )));
            }
            let top: Vec<(usize, bool)> = top_e.iter().map(|&e| (e, true)).collect();
            // The bottom face looks down (-Z): its loops run the other way.
            let bottom: Vec<(usize, bool)> = bottom_e.iter().rev().map(|&e| (e, false)).collect();
            top_loops.push(self.loop_of(&top));
            bottom_loops.push(self.loop_of(&bottom));
        }
        for (z, loops, sense) in [(z1, &top_loops, true), (z0, &bottom_loops, false)] {
            let bounds: Vec<String> = loops
                .iter()
                .enumerate()
                .map(|(k, &lp)| {
                    let kind = if k == 0 {
                        "FACE_OUTER_BOUND"
                    } else {
                        "FACE_BOUND"
                    };
                    format!("#{}", self.add(&format!("{kind}('',#{lp},.T.)")))
                })
                .collect();
            let axis = self.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let plane = self.add(&format!("PLANE('',#{axis})"));
            faces.push(self.add(&format!(
                "ADVANCED_FACE('',({}),#{plane},{})",
                bounds.join(","),
                bool(sense)
            )));
        }
        let shell = self.add(&format!(
            "CLOSED_SHELL('',({}))",
            faces
                .iter()
                .map(|f| format!("#{f}"))
                .collect::<Vec<_>>()
                .join(",")
        ));
        self.add(&format!("MANIFOLD_SOLID_BREP({},#{shell})", string(name)))
    }

    /// Colour a solid (or any representation item) for presentation.
    pub fn colour(&mut self, item: usize, rgb: Rgb) {
        let c = self.add(&format!(
            "COLOUR_RGB('',{},{},{})",
            real(rgb[0]),
            real(rgb[1]),
            real(rgb[2])
        ));
        let fill = self.add(&format!("FILL_AREA_STYLE_COLOUR('',#{c})"));
        let area = self.add(&format!("FILL_AREA_STYLE('',(#{fill}))"));
        let surface = self.add(&format!("SURFACE_STYLE_FILL_AREA(#{area})"));
        let side = self.add(&format!("SURFACE_SIDE_STYLE('',(#{surface}))"));
        let usage = self.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{side})"));
        let assignment = self.add(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{usage}))"));
        let styled = self.add(&format!("STYLED_ITEM('color',(#{assignment}),#{item})"));
        self.styled.push(styled);
    }

    fn product(&mut self, id: &str, name: &str) -> (usize, usize) {
        let product = self.add(&format!(
            "PRODUCT({},{},'',(#{}))",
            string(id),
            string(name),
            self.product_context
        ));
        self.add(&format!(
            "PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{product}))"
        ));
        let formation = self.add(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        let definition = self.add(&format!(
            "PRODUCT_DEFINITION('design','',#{formation},#{})",
            self.definition_context
        ));
        let shape = self.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
        (definition, shape)
    }

    /// A part whose shape is the given solids.
    pub fn solid_product(&mut self, id: &str, name: &str, solids: &[usize]) -> ProductRef {
        let (definition, shape) = self.product(id, name);
        let origin = self.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let items: Vec<String> = solids
            .iter()
            .map(|s| format!("#{s}"))
            .chain([format!("#{origin}")])
            .collect();
        let representation = self.add(&format!(
            "ADVANCED_BREP_SHAPE_REPRESENTATION({},({}),#{})",
            string(name),
            items.join(","),
            self.context
        ));
        self.add(&format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation})"
        ));
        ProductRef {
            definition,
            representation,
            origin,
        }
    }

    /// An assembly holding `children`, each placed by a rigid transform and
    /// named by its instance name (e.g. a reference designator).
    pub fn assembly(
        &mut self,
        id: &str,
        name: &str,
        children: &[(ProductRef, Placement, String)],
    ) -> ProductRef {
        let (definition, shape) = self.product(id, name);
        let origin = self.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let placements: Vec<usize> = children
            .iter()
            .map(|(_, p, _)| self.axis(p.origin, p.z, p.x))
            .collect();
        let items: Vec<String> = std::iter::once(origin)
            .chain(placements.iter().copied())
            .map(|i| format!("#{i}"))
            .collect();
        let representation = self.add(&format!(
            "SHAPE_REPRESENTATION({},({}),#{})",
            string(name),
            items.join(","),
            self.context
        ));
        self.add(&format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation})"
        ));
        for ((child, _, instance), placement) in children.iter().zip(placements) {
            let transform = self.add(&format!(
                "ITEM_DEFINED_TRANSFORMATION('','',#{},#{placement})",
                child.origin
            ));
            let relation = self.add(&format!(
                "(REPRESENTATION_RELATIONSHIP('','',#{},#{representation}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{transform}) SHAPE_REPRESENTATION_RELATIONSHIP())",
                child.representation
            ));
            let usage = self.add(&format!(
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE({},{},'',#{definition},#{},$)",
                string(instance),
                string(instance),
                child.definition
            ));
            let usage_shape = self.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{usage})"));
            self.add(&format!(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{relation},#{usage_shape})"
            ));
        }
        ProductRef {
            definition,
            representation,
            origin,
        }
    }

    /// Copy a part's own STEP model in, renumbered; it keeps its products,
    /// colours and units. Returns its root product for placing.
    pub fn embed(&mut self, model: &super::step_model::StepModel) -> ProductRef {
        let (entities, map) = model.renumbered(self.next);
        for (id, body) in &entities {
            debug_assert_eq!(*id, self.next);
            self.data.push('#');
            self.data.push_str(&id.to_string());
            self.data.push('=');
            self.data.push_str(body);
            self.data.push_str(";\n");
            self.next += 1;
        }
        let origin = match model.root_axis {
            Some(axis) => map[&axis],
            None => self.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        };
        ProductRef {
            definition: map[&model.root_definition],
            representation: map[&model.root_representation],
            origin,
        }
    }

    /// The complete Part 21 file.
    pub fn finish(mut self, file_name: &str, description: &str) -> String {
        if !self.styled.is_empty() {
            let styled: Vec<String> = self.styled.iter().map(|s| format!("#{s}")).collect();
            let context = self.context;
            self.add(&format!(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({}),#{context})",
                styled.join(",")
            ));
        }
        format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(({}),'2;1');\nFILE_NAME({},'2000-01-01T00:00:00',(''),(''),'AIR-eda','AIR-eda','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            string(description),
            string(file_name),
            self.data
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn references_resolve(text: &str) {
        let defined: std::collections::BTreeSet<usize> = text
            .lines()
            .filter_map(|l| l.strip_prefix('#'))
            .filter_map(|l| l.split('=').next()?.parse().ok())
            .collect();
        for line in text.lines().filter(|l| l.starts_with('#')) {
            let body = line.split_once('=').unwrap().1;
            let mut rest = body;
            while let Some(i) = rest.find('#') {
                rest = &rest[i + 1..];
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty() {
                    assert!(
                        defined.contains(&digits.parse().unwrap()),
                        "dangling #{digits} in {line}"
                    );
                }
            }
        }
    }

    #[test]
    fn reals_and_strings_follow_part_21() {
        assert_eq!(real(1.0), "1.");
        assert_eq!(real(-0.0), "0.");
        assert_eq!(real(1e-12), "0.");
        assert_eq!(real(-2.5), "-2.5");
        assert_eq!(real(0.1 + 0.2), "0.3");
        assert_eq!(string("R1"), "'R1'");
        assert_eq!(string("it's"), "'it''s'");
        assert_eq!(string("a\\b"), "'a\\\\b'");
        assert_eq!(string("基板"), "'\\X2\\57FA677F\\X0\\'");
    }

    #[test]
    fn a_holed_prism_closes_and_every_edge_is_used_twice() {
        let mut w = StepWriter::new();
        let outer = Loop2(vec![
            Edge2::Line {
                a: [0.0, 0.0],
                b: [10.0, 0.0],
            },
            Edge2::Arc {
                a: [10.0, 0.0],
                b: [12.0, 2.0],
                center: [10.0, 2.0],
                ccw: true,
            },
            Edge2::Line {
                a: [12.0, 2.0],
                b: [12.0, 8.0],
            },
            Edge2::Line {
                a: [12.0, 8.0],
                b: [0.0, 8.0],
            },
            Edge2::Line {
                a: [0.0, 8.0],
                b: [0.0, 0.0],
            },
        ]);
        let holes = [
            Loop2::circle([3.0, 4.0], 1.0),
            Loop2::slot([8.0, 4.0], 3.0, 1.0, 0.3),
        ];
        let solid = w.prism("board", &outer, &holes, 0.0, 1.6);
        w.colour(solid, [0.1, 0.4, 0.1]);
        let part = w.solid_product("PCB", "PCB", &[solid]);
        let placement = Placement {
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
        };
        w.assembly("board", "board", &[(part, placement, "PCB".into())]);
        let text = w.finish("board.step", "test");
        references_resolve(&text);
        // Every EDGE_CURVE is used by exactly two ORIENTED_EDGEs, once each way.
        let mut uses = std::collections::BTreeMap::<String, (usize, usize)>::new();
        for line in text.lines().filter(|l| l.contains("ORIENTED_EDGE")) {
            let args = line.split("ORIENTED_EDGE('',*,*,").nth(1).unwrap();
            let (edge, sense) = args.trim_end_matches(");").split_once(',').unwrap();
            let entry = uses.entry(edge.to_string()).or_default();
            if sense == ".T." {
                entry.0 += 1
            } else {
                entry.1 += 1
            }
        }
        let edges = text.matches("EDGE_CURVE(").count();
        assert_eq!(uses.len(), edges);
        assert!(uses.values().all(|&(t, f)| t == 1 && f == 1), "{uses:?}");
        // 5 + 2 + 4 side faces, top and bottom.
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 13);
    }

    #[test]
    fn bounds_include_arc_extremes_and_loops_orient() {
        let circle = Loop2::circle([1.0, 2.0], 3.0);
        let (mut min, mut max) = ([f64::MAX; 2], [f64::MIN; 2]);
        for e in &circle.0 {
            e.extend_bounds(&mut min, &mut max);
        }
        assert!((min[0] + 2.0).abs() < 1e-12 && (max[1] - 5.0).abs() < 1e-12);
        assert!(circle.signed_area() > 0.0);
        assert!((circle.signed_area() - std::f64::consts::PI * 9.0).abs() < 0.01);
        assert!(circle.reversed().signed_area() < 0.0);
    }
}

#[cfg(test)]
mod sample {
    use super::*;

    /// Explicit offline check: write a sample holed board for an external
    /// STEP reader (SolidCraft, FreeCAD, OCCT) to measure.
    #[test]
    #[ignore = "set AIR_EDA_STEP_SAMPLE to an output path"]
    fn write_sample_board() {
        let path = std::env::var("AIR_EDA_STEP_SAMPLE").expect("output path");
        let mut w = StepWriter::new();
        // 40 x 30 mm, one 3 mm fillet corner, a Ø3 hole and a 4 x 1.5 mm slot.
        let outer = Loop2(vec![
            Edge2::Line {
                a: [0.0, 0.0],
                b: [37.0, 0.0],
            },
            Edge2::Arc {
                a: [37.0, 0.0],
                b: [40.0, 3.0],
                center: [37.0, 3.0],
                ccw: true,
            },
            Edge2::Line {
                a: [40.0, 3.0],
                b: [40.0, 30.0],
            },
            Edge2::Line {
                a: [40.0, 30.0],
                b: [0.0, 30.0],
            },
            Edge2::Line {
                a: [0.0, 30.0],
                b: [0.0, 0.0],
            },
        ]);
        let holes = [
            Loop2::circle([5.0, 5.0], 1.5),
            Loop2::slot([20.0, 15.0], 4.0, 1.5, 0.0),
        ];
        let solid = w.prism("PCB", &outer, &holes, 0.0, 1.6);
        w.colour(solid, [0.05, 0.35, 0.15]);
        let pcb = w.solid_product("PCB", "PCB", &[solid]);
        let body = w.prism("box", &Loop2::rect([-1.0, -0.5], [1.0, 0.5]), &[], 0.0, 1.0);
        let part = w.solid_product("R_0603", "R_0603", &[body]);
        let identity = Placement {
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
        };
        let top = Placement {
            origin: [10.0, 20.0, 1.6],
            z: [0.0, 0.0, 1.0],
            x: [0.0, 1.0, 0.0],
        };
        let bottom = Placement {
            origin: [30.0, 20.0, 0.0],
            z: [0.0, 0.0, -1.0],
            x: [-1.0, 0.0, 0.0],
        };
        w.assembly(
            "sample",
            "sample",
            &[
                (pcb, identity, "PCB".into()),
                (part, top, "R1".into()),
                (part, bottom, "R2".into()),
            ],
        );
        std::fs::write(path, w.finish("sample.step", "AIR-eda sample")).unwrap();
    }
}
