//! Modified nodal analysis: circuit assembly, Newton iteration, and the
//! operating point, DC sweep, AC and transient analyses.
use crate::devices::{Bjt, Diode, Mos};
use crate::models::{BjtModel, DiodeModel, MosModel};
use crate::parse::{Analysis, Card, Netlist, Waveform};
use crate::solve::{solve_complex, solve_real, C64};
use crate::{Raw, Values, Vector};
use std::collections::HashMap;

pub const RELTOL: f64 = 1e-3;
const VNTOL: f64 = 1e-6;
pub const ABSTOL: f64 = 1e-12;
const CHGTOL: f64 = 1e-14;
/// Truncation-error tolerance factor. ngspice uses 7; 2 keeps oscillators
/// on frequency at coarse steps (the BFO metal detector at 0.2 µs: ngspice
/// at TRTOL 7 is several kHz off, this engine at 2 is within 1 Hz on the beat).
const TRTOL: f64 = 2.0;
/// Newton iterations for a DC solution and for one time point.
const ITL1: usize = 100;
const ITL4: usize = 10;
/// The most points one run may produce.
pub const MAX_POINTS: usize = 2_000_000;

/// One Newton iterate's assembly: the matrix (row/column 0 is ground and is
/// ignored), the right-hand side, and what devices need to know.
pub struct Load<'a> {
    pub x: &'a [f64],
    size: usize,
    g: &'a mut [f64],
    rhs: &'a mut [f64],
    pub init_junction: bool,
    pub limit: bool,
    pub noncon: bool,
    /// Integration coefficient (0 in DC), and whether trapezoidal.
    a0: f64,
    trap: bool,
    states: &'a mut States,
}

impl Load<'_> {
    pub fn add(&mut self, r: usize, c: usize, v: f64) {
        if r != 0 && c != 0 && v != 0.0 {
            self.g[r * self.size + c] += v;
        }
    }
    /// Conductance between two nodes.
    pub fn conductance(&mut self, a: usize, b: usize, g: f64) {
        self.add(a, a, g);
        self.add(b, b, g);
        self.add(a, b, -g);
        self.add(b, a, -g);
    }
    /// A current `i` flowing from `a` to `b` through the element.
    pub fn current(&mut self, a: usize, b: usize, i: f64) {
        self.inject(a, -i);
        self.inject(b, i);
    }
    /// Current injected into a node.
    pub fn inject(&mut self, n: usize, i: f64) {
        if n != 0 {
            self.rhs[n] += i;
        }
    }
    pub fn charges(&self) -> bool {
        self.a0 != 0.0
    }
    pub fn a0(&self) -> f64 {
        self.a0
    }
    /// The current dq/dt of a charge state and its conductance a0 * c.
    pub fn charge(&mut self, slot: usize, q: f64, c: f64) -> (f64, f64) {
        let s = &mut self.states;
        s.q[slot] = q;
        let i = self.a0 * (q - s.q_prev[slot]) - if self.trap { s.i_prev[slot] } else { 0.0 };
        s.i[slot] = i;
        (i, self.a0 * c)
    }
}

/// Charge states (capacitor charges, inductor fluxes, device charges) and
/// their accepted history for integration and truncation-error control.
#[derive(Clone, Default)]
pub struct States {
    q: Vec<f64>,
    i: Vec<f64>,
    q_prev: Vec<f64>,
    i_prev: Vec<f64>,
    /// Charges at the three accepted points before the previous one.
    q_old: [Vec<f64>; 3],
}

impl States {
    fn new(n: usize) -> Self {
        Self {
            q: vec![0.0; n],
            i: vec![0.0; n],
            q_prev: vec![0.0; n],
            i_prev: vec![0.0; n],
            q_old: [vec![0.0; n], vec![0.0; n], vec![0.0; n]],
        }
    }
    fn accept(&mut self) {
        let [a, b, c] = &mut self.q_old;
        std::mem::swap(c, b);
        std::mem::swap(b, a);
        a.copy_from_slice(&self.q_prev);
        self.q_prev.copy_from_slice(&self.q);
        self.i_prev.copy_from_slice(&self.i);
    }
}

enum Elem {
    R {
        name: String,
        a: usize,
        b: usize,
        g: f64,
        i: f64,
    },
    C {
        name: String,
        a: usize,
        b: usize,
        c: f64,
        slot: usize,
        i: f64,
    },
    L {
        name: String,
        a: usize,
        b: usize,
        l: f64,
        br: usize,
        slot: usize,
    },
    V {
        name: String,
        p: usize,
        n: usize,
        br: usize,
        wave: Waveform,
        ac: f64,
    },
    I {
        name: String,
        p: usize,
        n: usize,
        wave: Waveform,
        ac: f64,
        i: f64,
    },
    D(Box<Diode>),
    Q(Box<Bjt>),
    M(Box<Mos>),
}

impl Waveform {
    pub fn at(&self, t: f64) -> f64 {
        match self {
            Waveform::Dc(v) => *v,
            Waveform::Pulse {
                v1,
                v2,
                delay,
                rise,
                fall,
                width,
                period,
            } => {
                if t < *delay {
                    return *v1;
                }
                let mut tp = t - delay;
                if *period > 0.0 {
                    tp %= period;
                }
                if tp < *rise {
                    v1 + (v2 - v1) * tp / rise
                } else if tp < rise + width {
                    *v2
                } else if tp < rise + width + fall {
                    v2 + (v1 - v2) * (tp - rise - width) / fall
                } else {
                    *v1
                }
            }
            Waveform::Sine {
                offset,
                amplitude,
                frequency,
                delay,
            } => {
                if t < *delay {
                    *offset
                } else {
                    offset
                        + amplitude * (2.0 * std::f64::consts::PI * frequency * (t - delay)).sin()
                }
            }
            Waveform::Pwl(points) => {
                if t <= points[0].0 {
                    return points[0].1;
                }
                for w in points.windows(2) {
                    if t <= w[1].0 {
                        let span = w[1].0 - w[0].0;
                        return if span > 0.0 {
                            w[0].1 + (w[1].1 - w[0].1) * (t - w[0].0) / span
                        } else {
                            w[1].1
                        };
                    }
                }
                points.last().unwrap().1
            }
        }
    }

    /// Times at which the waveform has a corner, up to `stop`.
    fn breakpoints(&self, stop: f64, out: &mut Vec<f64>) {
        match self {
            Waveform::Pulse {
                delay,
                rise,
                fall,
                width,
                period,
                ..
            } => {
                let mut base = *delay;
                loop {
                    for t in [
                        base,
                        base + rise,
                        base + rise + width,
                        base + rise + width + fall,
                    ] {
                        if t <= stop {
                            out.push(t);
                        }
                    }
                    if *period <= 0.0 || base > stop || out.len() > MAX_POINTS {
                        break;
                    }
                    base += period;
                }
            }
            Waveform::Pwl(points) => out.extend(points.iter().map(|p| p.0).filter(|t| *t <= stop)),
            Waveform::Sine { delay, .. } if *delay > 0.0 => out.push(*delay),
            _ => {}
        }
    }
}

pub struct Circuit {
    /// Node names; index 0 is ground.
    nodes: Vec<String>,
    /// Unknowns: nodes 1..=external then internal nodes, then branch currents.
    size: usize,
    /// Unknown index -> is a node voltage (true) or a branch current.
    is_voltage: Vec<bool>,
    external_nodes: usize,
    elems: Vec<Elem>,
    states: States,
    gshunt: f64,
    srcfact: f64,
    time: f64,
}

impl Circuit {
    pub fn build(net: &Netlist) -> Result<Self, String> {
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut nodes = vec!["0".to_string()];
        index.insert("0".into(), 0);
        index.insert("gnd".into(), 0);
        let mut node = |name: &str, nodes: &mut Vec<String>| -> usize {
            *index.entry(name.to_string()).or_insert_with(|| {
                nodes.push(name.to_string());
                nodes.len() - 1
            })
        };
        // Register external nodes first, in netlist order.
        let mut ids: Vec<Vec<usize>> = Vec::new();
        for card in &net.cards {
            let names: Vec<&String> = match card {
                Card::Resistor { nodes, .. }
                | Card::Capacitor { nodes, .. }
                | Card::Inductor { nodes, .. } => nodes.iter().collect(),
                Card::Voltage { nodes, .. }
                | Card::Current { nodes, .. }
                | Card::Diode { nodes, .. } => nodes.iter().collect(),
                Card::Bjt { nodes, .. } => nodes.iter().collect(),
                Card::Mosfet { nodes, .. } => nodes.iter().collect(),
            };
            ids.push(names.iter().map(|n| node(n, &mut nodes)).collect());
        }
        let external_nodes = nodes.len() - 1;
        let mut size = nodes.len();
        let internal = |size: &mut usize, wanted: bool, outer: usize| {
            if wanted {
                *size += 1;
                *size - 1
            } else {
                outer
            }
        };
        let mut slots = 0usize;
        let mut slot = |n: usize| {
            slots += n;
            slots - n
        };
        let model = |name: &str| {
            net.models
                .get(name)
                .ok_or_else(|| format!("model {name} is not defined"))
        };
        let mut elems = Vec::new();
        let mut branches = Vec::new();
        for (card, ids) in net.cards.iter().zip(&ids) {
            elems.push(match card {
                Card::Resistor { name, value, .. } => {
                    if *value == 0.0 {
                        return Err(format!("{name}: zero resistance"));
                    }
                    Elem::R {
                        name: name.clone(),
                        a: ids[0],
                        b: ids[1],
                        g: 1.0 / value,
                        i: 0.0,
                    }
                }
                Card::Capacitor { name, value, .. } => Elem::C {
                    name: name.clone(),
                    a: ids[0],
                    b: ids[1],
                    c: *value,
                    slot: slot(1),
                    i: 0.0,
                },
                Card::Inductor { name, value, .. } => {
                    branches.push(elems.len());
                    Elem::L {
                        name: name.clone(),
                        a: ids[0],
                        b: ids[1],
                        l: *value,
                        br: 0,
                        slot: slot(1),
                    }
                }
                Card::Voltage { name, wave, ac, .. } => {
                    branches.push(elems.len());
                    Elem::V {
                        name: name.clone(),
                        p: ids[0],
                        n: ids[1],
                        br: 0,
                        wave: wave.clone(),
                        ac: *ac,
                    }
                }
                Card::Current { name, wave, ac, .. } => Elem::I {
                    name: name.clone(),
                    p: ids[0],
                    n: ids[1],
                    wave: wave.clone(),
                    ac: *ac,
                    i: 0.0,
                },
                Card::Diode { name, model: m, .. } => {
                    let card = model(m)?;
                    if card.kind != "d" {
                        return Err(format!("{name}: model {m} is not a diode model"));
                    }
                    let model = DiodeModel::from(card, m)?;
                    let inner = internal(&mut size, model.rs > 0.0, ids[0]);
                    Elem::D(Box::new(Diode::new(
                        name.clone(),
                        ids[0],
                        ids[1],
                        inner,
                        model,
                        slot(1),
                    )))
                }
                Card::Bjt { name, model: m, .. } => {
                    let model = BjtModel::from(model(m)?, m)?;
                    let ci = internal(&mut size, model.rc > 0.0, ids[0]);
                    let bi = internal(&mut size, model.rb > 0.0, ids[1]);
                    let ei = internal(&mut size, model.re > 0.0, ids[2]);
                    Elem::Q(Box::new(Bjt::new(
                        name.clone(),
                        [ids[0], ids[1], ids[2], ci, bi, ei],
                        model,
                        [slot(1), slot(1)],
                    )))
                }
                Card::Mosfet { name, model: m, .. } => {
                    let model = MosModel::from(model(m)?, m)?;
                    let di = internal(&mut size, model.rd > 0.0, ids[0]);
                    let si = internal(&mut size, model.rs > 0.0, ids[2]);
                    Elem::M(Box::new(Mos::new(
                        name.clone(),
                        [ids[0], ids[1], ids[2], ids[3], di, si],
                        model,
                        [slot(1), slot(1), slot(1), slot(1), slot(1)],
                    )))
                }
            });
        }
        let first_branch = size;
        for (k, &e) in branches.iter().enumerate() {
            match &mut elems[e] {
                Elem::L { br, .. } | Elem::V { br, .. } => *br = first_branch + k,
                _ => unreachable!(),
            }
        }
        size += branches.len();
        let is_voltage = (0..size).map(|i| i < first_branch).collect();
        Ok(Self {
            nodes,
            size,
            is_voltage,
            external_nodes,
            elems,
            states: States::new(slots),
            gshunt: 0.0,
            srcfact: 1.0,
            time: 0.0,
        })
    }

    /// Assemble the system at iterate `x` and solve it.
    fn iterate(
        &mut self,
        x: &[f64],
        init_junction: bool,
        limit: bool,
        a0: f64,
        trap: bool,
    ) -> Result<(Vec<f64>, bool), String> {
        let n = self.size;
        let mut g = vec![0.0; n * n];
        let mut rhs = vec![0.0; n];
        let noncon = self.assemble(x, &mut g, &mut rhs, init_junction, limit, a0, trap);
        // Solve the system without the ground row and column.
        let m = n - 1;
        let mut a = vec![0.0; m * m];
        for r in 1..n {
            a[(r - 1) * m..r * m].copy_from_slice(&g[r * n + 1..(r + 1) * n]);
        }
        let mut b = rhs[1..].to_vec();
        if !solve_real(&mut a, &mut b, m) {
            return Err("singular matrix: check for floating nodes or loops of voltage sources and inductors".into());
        }
        let mut out = vec![0.0; n];
        out[1..].copy_from_slice(&b);
        Ok((out, noncon))
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(
        &mut self,
        x: &[f64],
        g: &mut [f64],
        rhs: &mut [f64],
        init_junction: bool,
        limit: bool,
        a0: f64,
        trap: bool,
    ) -> bool {
        let n = self.size;
        let (time, srcfact, gshunt) = (self.time, self.srcfact, self.gshunt);
        let mut l = Load {
            x,
            size: n,
            g,
            rhs,
            init_junction,
            limit,
            noncon: false,
            a0,
            trap,
            states: &mut self.states,
        };
        for k in 1..n {
            if self_is_node(k, &self.is_voltage) {
                l.add(k, k, gshunt);
            }
        }
        for e in &mut self.elems {
            match e {
                Elem::R { a, b, g, i, .. } => {
                    l.conductance(*a, *b, *g);
                    *i = *g * (x[*a] - x[*b]);
                }
                Elem::C {
                    a, b, c, slot, i, ..
                } => {
                    let v = x[*a] - x[*b];
                    let (ic, gc) = l.charge(*slot, *c * v, *c);
                    *i = ic;
                    if l.charges() {
                        l.conductance(*a, *b, gc);
                        l.current(*a, *b, ic - gc * v);
                    }
                }
                Elem::L {
                    a,
                    b,
                    l: ind,
                    br,
                    slot,
                    ..
                } => {
                    l.add(*a, *br, 1.0);
                    l.add(*b, *br, -1.0);
                    l.add(*br, *a, 1.0);
                    l.add(*br, *b, -1.0);
                    // v = d(L i)/dt; a DC inductor is a short.
                    let (v, gl) = l.charge(*slot, *ind * x[*br], *ind);
                    if l.charges() {
                        l.add(*br, *br, -gl);
                        l.inject(*br, v - gl * x[*br]);
                    }
                }
                Elem::V { p, n, br, wave, .. } => {
                    l.add(*p, *br, 1.0);
                    l.add(*n, *br, -1.0);
                    l.add(*br, *p, 1.0);
                    l.add(*br, *n, -1.0);
                    l.inject(*br, wave.at(time) * srcfact);
                }
                Elem::I { p, n, wave, i, .. } => {
                    *i = wave.at(time) * srcfact;
                    l.current(*p, *n, *i);
                }
                Elem::D(d) => d.load(&mut l),
                Elem::Q(q) => q.load(&mut l),
                Elem::M(m) => m.load(&mut l),
            }
        }
        l.noncon
    }

    /// SPICE's per-device test: each junction's current, predicted from the
    /// last linearisation, agrees with its last current.
    fn devices_converged(&self, x: &[f64]) -> bool {
        self.elems.iter().all(|e| match e {
            Elem::D(d) => d.converged(x),
            Elem::Q(q) => q.converged(x),
            Elem::M(m) => m.converged(x),
            _ => true,
        })
    }

    fn converged(&self, old: &[f64], new: &[f64]) -> bool {
        (1..self.size).all(|k| {
            let tol = RELTOL * old[k].abs().max(new[k].abs())
                + if self.is_voltage[k] { VNTOL } else { ABSTOL };
            (new[k] - old[k]).abs() <= tol
        })
    }

    /// Newton iteration from `x`. `init` starts junctions at their critical
    /// voltages, as SPICE does for a cold start.
    fn newton(
        &mut self,
        x: &mut Vec<f64>,
        max: usize,
        init: bool,
        a0: f64,
        trap: bool,
    ) -> Result<bool, String> {
        for iter in 0..max {
            let (new, noncon) = self.iterate(x, init && iter == 0, iter > 0 || !init, a0, trap)?;
            let done =
                iter > 0 && !noncon && self.converged(x, &new) && self.devices_converged(&new);
            *x = new;
            if done {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The DC solution at the present time, with SPICE's gmin and source
    /// stepping when plain Newton iteration fails.
    fn dc_solution(&mut self, x: &mut Vec<f64>, cold: bool) -> Result<(), String> {
        let start = x.clone();
        if self.newton(x, ITL1, cold, 0.0, false).unwrap_or(false) {
            return Ok(());
        }
        // Gmin stepping: a shunt to ground on every node, removed gradually.
        *x = start.clone();
        let mut ok = true;
        let mut first = true;
        for exp in (3..=12).map(|e| 10f64.powi(-e)) {
            self.gshunt = exp;
            if !self
                .newton(x, ITL1, cold && first, 0.0, false)
                .unwrap_or(false)
            {
                ok = false;
                break;
            }
            first = false;
        }
        self.gshunt = 0.0;
        if ok && self.newton(x, ITL1, false, 0.0, false).unwrap_or(false) {
            return Ok(());
        }
        // Source stepping: ramp every source from zero.
        *x = vec![0.0; self.size];
        let mut factor: f64 = 0.0;
        let mut step: f64 = 0.1;
        let mut cold_start = true;
        while factor < 1.0 {
            let next = (factor + step).min(1.0);
            self.srcfact = next;
            let saved = x.clone();
            if self
                .newton(x, ITL1, cold_start, 0.0, false)
                .unwrap_or(false)
            {
                factor = next;
                cold_start = false;
                step = (step * 1.5).min(0.25);
            } else {
                *x = saved;
                step /= 4.0;
                if step < 1e-6 {
                    self.srcfact = 1.0;
                    return Err(
                        "the operating point did not converge (gmin and source stepping failed)"
                            .into(),
                    );
                }
            }
        }
        self.srcfact = 1.0;
        Ok(())
    }

    fn voltage_vectors(&self) -> Vec<(String, &'static str, usize)> {
        let mut v: Vec<(String, &'static str, usize)> = (1..=self.external_nodes)
            .map(|k| (self.nodes[k].clone(), "voltage", k))
            .collect();
        for e in &self.elems {
            match e {
                Elem::V { name, br, .. } | Elem::L { name, br, .. } => {
                    v.push((format!("{name}#branch"), "current", *br))
                }
                _ => {}
            }
        }
        v
    }

    /// Device currents for an operating point with `savecurrents`.
    fn device_currents(&self) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        for e in &self.elems {
            match e {
                Elem::R { name, i, .. } => out.push((format!("@{name}[i]"), *i)),
                Elem::C { name, i, .. } => out.push((format!("@{name}[i]"), *i)),
                Elem::L { .. } | Elem::V { .. } => {}
                Elem::I { name, i, .. } => out.push((format!("@{name}[current]"), *i)),
                Elem::D(d) => out.push((format!("@{}[id]", d.name), d.id)),
                Elem::Q(q) => {
                    out.push((format!("@{}[ib]", q.name), q.ib));
                    out.push((format!("@{}[ic]", q.name), q.ic));
                    out.push((format!("@{}[ie]", q.name), -q.ib - q.ic - q.isub));
                    out.push((format!("@{}[is]", q.name), q.isub));
                }
                Elem::M(m) => {
                    out.push((format!("@{}[id]", m.name), m.id));
                    out.push((format!("@{}[ig]", m.name), 0.0));
                    out.push((format!("@{}[is]", m.name), -m.id - m.ib));
                    out.push((format!("@{}[ib]", m.name), m.ib));
                }
            }
        }
        out
    }

    pub fn operating_point(&mut self, save_currents: bool) -> Result<Raw, String> {
        let mut x = vec![0.0; self.size];
        self.dc_solution(&mut x, true)?;
        // One more assembly at the solution, so device currents describe it.
        let _ = self.iterate(&x, false, false, 0.0, false)?;
        let mut data: Vec<Vector> = self
            .voltage_vectors()
            .into_iter()
            .map(|(name, kind, k)| Vector::real(name, kind, vec![x[k]]))
            .collect();
        if save_currents {
            for (name, value) in self.device_currents() {
                data.push(Vector::real(name, "current", vec![value]));
            }
        }
        Ok(Raw::new("Operating Point", false, data))
    }

    fn source_mut(&mut self, name: &str) -> Option<&mut Waveform> {
        self.elems.iter_mut().find_map(|e| match e {
            Elem::V { name: n, wave, .. } | Elem::I { name: n, wave, .. } if n == name => {
                Some(wave)
            }
            _ => None,
        })
    }

    pub fn dc_sweep(
        &mut self,
        source: &str,
        start: f64,
        stop: f64,
        step: f64,
    ) -> Result<Raw, String> {
        if step == 0.0 || (stop - start) * step < 0.0 {
            return Err("DC sweep step must move from start towards stop".into());
        }
        let count = ((stop - start) / step + 1e-9).floor() as usize + 1;
        if count > MAX_POINTS {
            return Err(format!(
                "the DC sweep has {count} points (the limit is {MAX_POINTS})"
            ));
        }
        let is_current = source.starts_with('i');
        if self.source_mut(source).is_none() {
            return Err(format!("DC sweep source {source} is not in the netlist"));
        }
        let vectors = self.voltage_vectors();
        let mut sweep = Vec::with_capacity(count);
        let mut values: Vec<Vec<f64>> = vec![Vec::with_capacity(count); vectors.len()];
        let mut x = vec![0.0; self.size];
        for k in 0..count {
            let value = start + step * k as f64;
            *self.source_mut(source).unwrap() = Waveform::Dc(value);
            self.dc_solution(&mut x, k == 0)?;
            sweep.push(value);
            for (j, (_, _, idx)) in vectors.iter().enumerate() {
                values[j].push(x[*idx]);
            }
        }
        let mut data = vec![Vector::real(
            if is_current { "i-sweep" } else { "v-sweep" }.into(),
            if is_current { "current" } else { "voltage" },
            sweep,
        )];
        data.extend(
            vectors
                .into_iter()
                .zip(values)
                .map(|((name, kind, _), v)| Vector::real(name, kind, v)),
        );
        Ok(Raw::new("DC transfer characteristic", false, data))
    }

    pub fn ac(&mut self, points_per_decade: u32, start: f64, stop: f64) -> Result<Raw, String> {
        if !(start > 0.0 && stop >= start && points_per_decade > 0) {
            return Err("AC sweep needs 0 < start <= stop and points per decade > 0".into());
        }
        let mut x = vec![0.0; self.size];
        self.dc_solution(&mut x, true)?;
        let n = self.size;
        // Linearise at the operating point: G from a DC assembly, C from the
        // change of the Jacobian when charges integrate with a0 = 1.
        let mut g0 = vec![0.0; n * n];
        let mut rhs = vec![0.0; n];
        self.assemble(&x, &mut g0, &mut rhs, false, false, 0.0, false);
        self.states.q_prev.copy_from_slice(&self.states.q);
        let mut g1 = vec![0.0; n * n];
        let mut rhs1 = vec![0.0; n];
        self.assemble(&x, &mut g1, &mut rhs1, false, false, 1.0, false);
        let mut b0 = vec![C64::default(); n];
        for e in &self.elems {
            match e {
                Elem::V { br, ac, .. } => b0[*br].re += ac,
                Elem::I { p, n, ac, .. } => {
                    b0[*p].re -= ac;
                    b0[*n].re += ac;
                }
                _ => {}
            }
        }
        let decades = (stop / start).log10();
        let count = (decades * points_per_decade as f64 + 1e-9).floor() as usize + 1;
        if count > MAX_POINTS {
            return Err(format!(
                "the AC sweep has {count} points (the limit is {MAX_POINTS})"
            ));
        }
        let vectors = self.voltage_vectors();
        let mut freq = Vec::with_capacity(count);
        let mut values: Vec<Vec<C64>> = vec![Vec::with_capacity(count); vectors.len()];
        let m = n - 1;
        for k in 0..count {
            let f = start * 10f64.powf(k as f64 / points_per_decade as f64);
            let w = 2.0 * std::f64::consts::PI * f;
            let mut a = vec![C64::default(); m * m];
            for r in 1..n {
                for c in 1..n {
                    let (gv, cv) = (g0[r * n + c], g1[r * n + c] - g0[r * n + c]);
                    a[(r - 1) * m + (c - 1)] = C64::new(gv, w * cv);
                }
            }
            let mut b = b0[1..].to_vec();
            if !solve_complex(&mut a, &mut b, m) {
                return Err("singular matrix in the AC analysis".into());
            }
            freq.push(C64::new(f, 0.0));
            for (j, (_, _, idx)) in vectors.iter().enumerate() {
                values[j].push(b[idx - 1]);
            }
        }
        let mut data = vec![Vector {
            name: "frequency".into(),
            kind: "frequency",
            values: Values::complex(freq),
        }];
        data.extend(
            vectors
                .into_iter()
                .zip(values)
                .map(|((name, kind, _), v)| Vector {
                    name,
                    kind,
                    values: Values::complex(v),
                }),
        );
        Ok(Raw::new("AC Analysis", true, data))
    }

    /// Truncation-error timestep for the step just solved (SPICE's CKTterr):
    /// the largest next step that keeps every charge's local error within
    /// tolerance. `h` holds the latest steps, newest first.
    fn truncation_step(&self, h: &[f64; 4], order: usize) -> f64 {
        let s = &self.states;
        let factor = if order == 1 { 0.5 } else { 1.0 / 12.0 };
        let mut best = f64::INFINITY;
        for k in 0..s.q.len() {
            let hist = [s.q[k], s.q_prev[k], s.q_old[0][k], s.q_old[1][k]];
            let volttol = ABSTOL + RELTOL * s.i[k].abs().max(s.i_prev[k].abs());
            let chargetol = RELTOL * s.q[k].abs().max(s.q_prev[k].abs()).max(CHGTOL) / h[0];
            let tol = volttol.max(chargetol);
            // Divided differences of order + 1.
            let mut diff = hist;
            let mut span = [h[0], h[1], h[2], h[3]];
            for j in 0..=order {
                for i in 0..=order - j {
                    diff[i] = (diff[i] - diff[i + 1]) / span[i];
                }
                for i in 0..order - j {
                    span[i] += h[i + j + 1];
                }
            }
            let del = TRTOL * tol / (factor * diff[0].abs()).max(ABSTOL);
            let step = if order == 1 { del } else { del.sqrt() };
            best = best.min(step);
        }
        best
    }

    pub fn transient(&mut self, tstep: f64, tstop: f64, tstart: f64) -> Result<Raw, String> {
        if !(tstep > 0.0 && tstop > 0.0 && tstart >= 0.0 && tstart < tstop) {
            return Err("transient needs step > 0 and 0 <= start < stop".into());
        }
        let tmax = tstep.min((tstop - tstart) / 50.0);
        let hmin = 1e-9 * tmax.min(tstop / 1e6).max(1e-18);
        // Operating point at t = 0 (sources at their initial values).
        self.time = 0.0;
        let mut x = vec![0.0; self.size];
        self.dc_solution(&mut x, true)?;
        // Charges of the operating point start the history.
        let _ = self.iterate(&x, false, false, 1.0, false)?;
        let q0 = self.states.q.clone();
        self.states.q_prev.copy_from_slice(&q0);
        for old in &mut self.states.q_old {
            old.copy_from_slice(&q0);
        }
        self.states.i_prev.fill(0.0);
        let mut breaks = Vec::new();
        for e in &self.elems {
            if let Elem::V { wave, .. } | Elem::I { wave, .. } = e {
                wave.breakpoints(tstop, &mut breaks);
            }
        }
        breaks.push(tstop);
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() <= hmin);
        let vectors = self.voltage_vectors();
        let mut time = Vec::new();
        let mut values: Vec<Vec<f64>> = vec![Vec::new(); vectors.len()];
        let record = |t: f64, x: &[f64], time: &mut Vec<f64>, values: &mut Vec<Vec<f64>>| {
            time.push(t);
            for (j, (_, _, idx)) in vectors.iter().enumerate() {
                values[j].push(x[*idx]);
            }
        };
        if tstart == 0.0 {
            record(0.0, &x, &mut time, &mut values);
        }
        let mut t = 0.0;
        let mut h = tstep.min(tstop / 100.0) / 10.0;
        let mut steps = [h; 4];
        let mut order = 1;
        let mut next_break = 0;
        while t < tstop * (1.0 - 1e-12) {
            while next_break < breaks.len() && breaks[next_break] <= t + hmin {
                next_break += 1;
            }
            let mut hit_break = false;
            if let Some(&bp) = breaks.get(next_break) {
                if t + h >= bp - hmin {
                    h = bp - t;
                    hit_break = true;
                } else if t + 2.0 * h > bp {
                    // Avoid a sliver step just before the corner.
                    h = (bp - t) / 2.0;
                }
            }
            h = h.min(tmax);
            if h < hmin {
                return Err(format!(
                    "timestep too small at t = {t:e} s; the circuit may not converge"
                ));
            }
            self.time = t + h;
            let a0 = if order == 1 { 1.0 / h } else { 2.0 / h };
            let mut trial = x.clone();
            let converged = self.newton(&mut trial, ITL4, false, a0, order == 2)?;
            if !converged {
                h /= 8.0;
                order = 1;
                continue;
            }
            let hist = [h, steps[0], steps[1], steps[2]];
            let new_h = self.truncation_step(&hist, order);
            if new_h < 0.9 * h && h > hmin * 10.0 {
                h = new_h.max(h / 8.0);
                continue;
            }
            // Accept.
            t += h;
            x = trial;
            self.states.accept();
            steps = hist;
            if t >= tstart * (1.0 - 1e-12) {
                record(t, &x, &mut time, &mut values);
                if time.len() > MAX_POINTS {
                    return Err(format!("the transient run exceeds {MAX_POINTS} points"));
                }
            }
            if hit_break {
                order = 1;
                h = (new_h.min(2.0 * h)).min(tstep.min(tmax) / 10.0);
            } else {
                order = 2;
                h = new_h.min(2.0 * h);
            }
        }
        let mut data = vec![Vector::real("time".into(), "time", time)];
        data.extend(
            vectors
                .into_iter()
                .zip(values)
                .map(|((name, kind, _), v)| Vector::real(name, kind, v)),
        );
        Ok(Raw::new("Transient Analysis", false, data))
    }
}

fn self_is_node(k: usize, is_voltage: &[bool]) -> bool {
    is_voltage[k]
}

pub fn run(net: &Netlist) -> Result<Raw, String> {
    let mut circuit = Circuit::build(net)?;
    match &net.analysis {
        Analysis::Op => circuit.operating_point(net.save_currents),
        Analysis::Dc {
            source,
            start,
            stop,
            step,
        } => circuit.dc_sweep(source, *start, *stop, *step),
        Analysis::Ac {
            points_per_decade,
            start,
            stop,
        } => circuit.ac(*points_per_decade, *start, *stop),
        Analysis::Tran { step, stop, start } => circuit.transient(*step, *stop, *start),
    }
}
