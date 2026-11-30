//! Device equations: diode, bipolar transistor (Gummel-Poon without excess
//! phase or quasi-saturation) and level 1 MOSFET, in SPICE's formulation.
//! Each `load` stamps the linearised companion model (conductances and
//! equivalent currents) for the present Newton iterate.
use crate::engine::Load;
use crate::models::{BjtModel, DiodeModel, MosModel, VT};

/// Leakage conductance across every junction, as in SPICE.
pub const GMIN: f64 = 1e-12;

/// SPICE's junction voltage limiting between Newton iterations.
pub fn pnjlim(vnew: f64, vold: f64, vt: f64, vcrit: f64) -> (f64, bool) {
    if vnew > vcrit && (vnew - vold).abs() > vt + vt {
        let v = if vold > 0.0 {
            let arg = 1.0 + (vnew - vold) / vt;
            if arg > 0.0 {
                vold + vt * arg.ln()
            } else {
                vcrit
            }
        } else {
            vt * (vnew / vt).ln()
        };
        (v, true)
    } else if vnew < 0.0 && vold > 0.0 && vnew < -(vold + 1.0) {
        // A large step into reverse bias: approach it gradually.
        (2.0 * vold - 1.0, true)
    } else {
        (vnew, false)
    }
}

/// SPICE's limiting of a FET gate voltage step.
fn fetlim(vnew: f64, vold: f64, vto: f64) -> f64 {
    let vtsthi = (2.0 * (vold - vto)).abs() + 2.0;
    let vtstlo = vtsthi / 2.0 + 2.0;
    let vtox = vto + 3.5;
    let delv = vnew - vold;
    let mut v = vnew;
    if vold >= vto {
        if vold >= vtox {
            if delv <= 0.0 {
                if vnew >= vtox {
                    if -delv > vtstlo {
                        v = vold - vtstlo;
                    }
                } else {
                    v = v.max(vto + 2.0);
                }
            } else if delv >= vtsthi {
                v = vold + vtsthi;
            }
        } else if delv <= 0.0 {
            v = v.max(vto - 0.5);
        } else {
            v = v.min(vto + 4.0);
        }
    } else if delv <= 0.0 {
        if -delv > vtsthi {
            v = vold - vtsthi;
        }
    } else {
        let vtemp = vto + 0.5;
        if vnew <= vtemp {
            if delv > vtstlo {
                v = vold + vtstlo;
            }
        } else {
            v = vtemp;
        }
    }
    v
}

/// SPICE's limiting of a FET drain-source voltage step.
fn limvds(vnew: f64, vold: f64) -> f64 {
    if vold >= 3.5 {
        if vnew > vold {
            vnew.min(3.0 * vold + 2.0)
        } else if vnew < 3.5 {
            vnew.max(2.0)
        } else {
            vnew
        }
    } else if vnew > vold {
        vnew.min(4.0)
    } else {
        vnew.max(-0.5)
    }
}

/// Junction current and conductance with SPICE's reverse-bias smoothing and
/// optional breakdown.
fn junction(v: f64, is: f64, vte: f64, breakdown: Option<(f64, f64)>) -> (f64, f64) {
    if v >= -3.0 * vte {
        let e = (v / vte).min(80.0).exp();
        (is * (e - 1.0) + GMIN * v, is * e / vte + GMIN)
    } else if breakdown.is_none_or(|(bv, _)| v >= -bv) {
        let arg = 3.0 * vte / (v * std::f64::consts::E);
        let arg = arg * arg * arg;
        (-is * (1.0 + arg) + GMIN * v, is * 3.0 * arg / v + GMIN)
    } else {
        let (bv, vtebrk) = breakdown.unwrap();
        let e = (-(bv + v) / vtebrk).min(80.0).exp();
        (-is * e + GMIN * v, is * e / vtebrk + GMIN)
    }
}

/// Depletion charge and capacitance of a junction (SPICE, linearised above
/// `fc * vj`).
pub fn depletion(v: f64, cj0: f64, vj: f64, m: f64, fc: f64) -> (f64, f64) {
    if cj0 == 0.0 {
        return (0.0, 0.0);
    }
    if v < fc * vj {
        let arg = 1.0 - v / vj;
        let sarg = (-m * arg.ln()).exp();
        (vj * cj0 * (1.0 - arg * sarg) / (1.0 - m), cj0 * sarg)
    } else {
        let f1 = vj * (1.0 - (1.0 - fc).powf(1.0 - m)) / (1.0 - m);
        let f2 = (1.0 - fc).powf(1.0 + m);
        let f3 = 1.0 - fc * (1.0 + m);
        let czof2 = cj0 / f2;
        let q =
            cj0 * f1 + czof2 * (f3 * (v - fc * vj) + m / (2.0 * vj) * (v * v - (fc * vj).powi(2)));
        (q, czof2 * (f3 + m * v / vj))
    }
}

pub struct Diode {
    pub name: String,
    pub anode: usize,
    pub cathode: usize,
    /// Internal anode behind the series resistance (== anode when RS = 0).
    pub inner: usize,
    pub model: DiodeModel,
    pub vte: f64,
    pub vcrit: f64,
    pub breakdown: Option<(f64, f64)>,
    pub slot: usize,
    pub vd: f64,
    /// Diode current (including the charge current in a transient).
    pub id: f64,
    /// Conductance of the last load, for the convergence test.
    pub gd: f64,
}

/// SPICE's device convergence test: the current predicted by the last
/// linearisation at the new voltages must agree with the last current.
fn close(predicted: f64, last: f64) -> bool {
    (predicted - last).abs()
        <= crate::engine::RELTOL * predicted.abs().max(last.abs()) + crate::engine::ABSTOL
}

impl Diode {
    pub fn converged(&self, x: &[f64]) -> bool {
        let dv = x[self.inner] - x[self.cathode] - self.vd;
        close(self.id + self.gd * dv, self.id)
    }

    pub fn new(
        name: String,
        anode: usize,
        cathode: usize,
        inner: usize,
        model: DiodeModel,
        slot: usize,
    ) -> Self {
        let vte = VT * model.n;
        let vcrit = vte * (vte / (std::f64::consts::SQRT_2 * model.is)).ln();
        let breakdown = model.breakdown().map(|bv| (bv, vte));
        Self {
            name,
            anode,
            cathode,
            inner,
            model,
            vte,
            vcrit,
            breakdown,
            slot,
            vd: 0.0,
            id: 0.0,
            gd: 0.0,
        }
    }

    pub fn load(&mut self, l: &mut Load) {
        let raw = l.x[self.inner] - l.x[self.cathode];
        let vd = if l.init_junction {
            self.vcrit
        } else if l.limit {
            let (v, limited) = pnjlim(raw, self.vd, self.vte, self.vcrit);
            l.noncon |= limited;
            v
        } else {
            raw
        };
        self.vd = vd;
        let (mut id, mut gd) = junction(vd, self.model.is, self.vte, self.breakdown);
        if l.charges() && (self.model.cjo > 0.0 || self.model.tt > 0.0) {
            let (qd, cd) = depletion(
                vd,
                self.model.cjo,
                self.model.vj,
                self.model.m,
                self.model.fc,
            );
            let q = self.model.tt * id + qd;
            let c = self.model.tt * gd + cd;
            let (i, g) = l.charge(self.slot, q, c);
            id += i;
            gd += g;
        }
        self.id = id;
        self.gd = gd;
        l.conductance(self.inner, self.cathode, gd);
        l.current(self.inner, self.cathode, id - gd * vd);
        if self.model.rs > 0.0 {
            l.conductance(self.anode, self.inner, 1.0 / self.model.rs);
        }
    }
}

pub struct Bjt {
    pub name: String,
    /// External collector, base, emitter and their internal nodes.
    pub c: usize,
    pub b: usize,
    pub e: usize,
    pub ci: usize,
    pub bi: usize,
    pub ei: usize,
    pub model: BjtModel,
    pub vcrit_be: f64,
    pub vcrit_bc: f64,
    /// Charge slots for base-emitter and base-collector.
    pub slots: [usize; 2],
    pub vbe: f64,
    pub vbc: f64,
    pub ic: f64,
    pub ib: f64,
    /// Substrate junction current (substrate -> collector for NPN, -> base
    /// for PNP), as SPICE's `[is]`.
    pub isub: f64,
    /// Small-signal parameters of the last load (normalised polarity).
    lin: [f64; 6],
}

impl Bjt {
    pub fn converged(&self, x: &[f64]) -> bool {
        let t = self.model.polarity;
        let dvbe = t * (x[self.bi] - x[self.ei]) - self.vbe;
        let dvbc = t * (x[self.bi] - x[self.ci]) - self.vbc;
        let [cc, cb, gm, go, gpi, gmu] = self.lin;
        close(cc + (gm + go) * dvbe - (go + gmu) * dvbc, cc)
            && close(cb + gpi * dvbe + gmu * dvbc, cb)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(name: String, nodes: [usize; 6], model: BjtModel, slots: [usize; 2]) -> Self {
        let crit = |n: f64| {
            let vt = VT * n;
            vt * (vt / (std::f64::consts::SQRT_2 * model.is)).ln()
        };
        let (vcrit_be, vcrit_bc) = (crit(model.nf), crit(model.nr));
        let [c, b, e, ci, bi, ei] = nodes;
        Self {
            name,
            c,
            b,
            e,
            ci,
            bi,
            ei,
            model,
            vcrit_be,
            vcrit_bc,
            slots,
            vbe: 0.0,
            vbc: 0.0,
            ic: 0.0,
            ib: 0.0,
            isub: 0.0,
            lin: [0.0; 6],
        }
    }

    pub fn load(&mut self, l: &mut Load) {
        let m = &self.model;
        let t = m.polarity;
        let (vtf, vtr) = (VT * m.nf, VT * m.nr);
        let (mut vbe, mut vbc) = (
            t * (l.x[self.bi] - l.x[self.ei]),
            t * (l.x[self.bi] - l.x[self.ci]),
        );
        if l.init_junction {
            vbe = self.vcrit_be;
            vbc = 0.0;
        } else if l.limit {
            let (a, la) = pnjlim(vbe, self.vbe, vtf, self.vcrit_be);
            let (b, lb) = pnjlim(vbc, self.vbc, vtr, self.vcrit_bc);
            vbe = a;
            vbc = b;
            l.noncon |= la || lb;
        }
        self.vbe = vbe;
        self.vbc = vbc;
        // As in SPICE, the junction leakage GMIN belongs to the base
        // (non-ideal) currents, not to the transport currents.
        let ideal = |v: f64, is: f64, vt: f64| {
            let (c, g) = junction(v, is, vt, None);
            (c - GMIN * v, g - GMIN)
        };
        let leak = |v: f64, is: f64, n: f64| {
            let (c, g) = if is > 0.0 {
                ideal(v, is, VT * n)
            } else {
                (0.0, 0.0)
            };
            (c + GMIN * v, g + GMIN)
        };
        let (cbe, gbe) = ideal(vbe, m.is, vtf);
        let (cben, gben) = leak(vbe, m.ise, m.ne);
        let (cbc, gbc) = ideal(vbc, m.is, vtr);
        let (cbcn, gbcn) = leak(vbc, m.isc, m.nc);
        let (oiva, oivb) = (1.0 / m.vaf, 1.0 / m.var);
        let (oik, oikr) = (1.0 / m.ikf, 1.0 / m.ikr);
        let q1 = 1.0 / (1.0 - oiva * vbc - oivb * vbe);
        let (qb, dqbdve, dqbdvc) = if oik == 0.0 && oikr == 0.0 {
            (q1, q1 * q1 * oivb, q1 * q1 * oiva)
        } else {
            let q2 = oik * cbe + oikr * cbc;
            let arg = (1.0 + 4.0 * q2).max(0.0);
            let sqarg = if arg != 0.0 { arg.sqrt() } else { 1.0 };
            let qb = q1 * (1.0 + sqarg) / 2.0;
            (
                qb,
                q1 * (qb * oivb + oik * gbe / sqarg),
                q1 * (qb * oiva + oikr * gbc / sqarg),
            )
        };
        let mut cc = (cbe - cbc) / qb - cbc / m.br - cbcn;
        let mut cb = cbe / m.bf + cben + cbc / m.br + cbcn;
        let mut gpi = gbe / m.bf + gben;
        let mut gmu = gbc / m.br + gbcn;
        let go = (gbc + (cbe - cbc) * dqbdvc / qb) / qb;
        let gm = (gbe - (cbe - cbc) * dqbdve / qb) / qb - go;
        let mut geqcb = 0.0;
        if l.charges() {
            // Base-emitter: diffusion (TF) and depletion charge.
            let (mut cbe_t, mut gbe_t) = (cbe, gbe);
            let mut dqbe_dvbc = 0.0;
            if m.tf != 0.0 && vbe > 0.0 {
                cbe_t = cbe / qb;
                gbe_t = (gbe - cbe_t * dqbdve) / qb;
                dqbe_dvbc = m.tf * (-cbe_t * dqbdvc) / qb;
            }
            let (qdep_be, cdep_be) = depletion(vbe, m.cje, m.vje, m.mje, m.fc);
            let qbe = m.tf * cbe_t + qdep_be;
            let capbe = m.tf * gbe_t + cdep_be;
            let (qdep_bc, cdep_bc) = depletion(vbc, m.cjc, m.vjc, m.mjc, m.fc);
            let qbc = m.tr * cbc + qdep_bc;
            let capbc = m.tr * gbc + cdep_bc;
            let (ibe, gbe_c) = l.charge(self.slots[0], qbe, capbe);
            let (ibc, gbc_c) = l.charge(self.slots[1], qbc, capbc);
            geqcb = dqbe_dvbc * l.a0();
            gpi += gbe_c;
            gmu += gbc_c;
            cb += ibe + ibc;
            cc -= ibc;
        }
        self.ic = t * cc;
        self.ib = t * cb;
        self.lin = [cc, cb, gm, go, gpi, gmu];
        let gx = if m.rb > 0.0 { 1.0 / m.rb } else { 0.0 };
        let gcpr = if m.rc > 0.0 { 1.0 / m.rc } else { 0.0 };
        let gepr = if m.re > 0.0 { 1.0 / m.re } else { 0.0 };
        let ceqbe = t * (cc + cb - vbe * (gm + go + gpi) + vbc * (go - geqcb));
        let ceqbc = t * (-cc + vbe * (gm + go) - vbc * (gmu + go));
        let (c, b, e, ci, bi, ei) = (self.c, self.b, self.e, self.ci, self.bi, self.ei);
        l.add(c, c, gcpr);
        l.add(b, b, gx);
        l.add(e, e, gepr);
        l.add(ci, ci, gmu + go + gcpr);
        l.add(bi, bi, gx + gpi + gmu + geqcb);
        l.add(ei, ei, gpi + gepr + gm + go);
        l.add(c, ci, -gcpr);
        l.add(b, bi, -gx);
        l.add(e, ei, -gepr);
        l.add(ci, c, -gcpr);
        l.add(ci, bi, -gmu + gm);
        l.add(ci, ei, -gm - go);
        l.add(bi, b, -gx);
        l.add(bi, ci, -gmu - geqcb);
        l.add(bi, ei, -gpi);
        l.add(ei, e, -gepr);
        l.add(ei, ci, -go + geqcb);
        l.add(ei, bi, -gpi - gm - geqcb);
        l.inject(bi, -ceqbe - ceqbc);
        l.inject(ci, ceqbc);
        l.inject(ei, ceqbe);
        // Substrate junction (grounded substrate): to the collector of a
        // vertical NPN, to the base of a lateral PNP, as SPICE's defaults.
        // Its saturation current ISS defaults to 0; GMIN leaks across it.
        let (subs, con) = if t > 0.0 { (1.0, ci) } else { (-1.0, bi) };
        let vsub = t * subs * (0.0 - l.x[con]);
        let (csub, gsub) = if m.iss > 0.0 {
            junction(vsub, m.iss, VT * m.ns, None)
        } else {
            (GMIN * vsub, GMIN)
        };
        self.isub = t * subs * csub;
        l.conductance(0, con, gsub);
        l.current(0, con, t * subs * (csub - gsub * vsub));
    }
}

pub struct Mos {
    pub name: String,
    pub d: usize,
    pub g: usize,
    pub s: usize,
    pub b: usize,
    pub di: usize,
    pub si: usize,
    pub model: MosModel,
    /// Charge slots: bulk-drain, bulk-source, gate-source, gate-drain, gate-bulk.
    pub slots: [usize; 5],
    pub vgs: f64,
    pub vds: f64,
    pub vbs: f64,
    pub id: f64,
    pub ib: f64,
    /// Drain current (normalised polarity, signed by orientation) and its
    /// derivatives of the last load: [cd, gm, gds, gmbs, gbd, normal].
    lin: [f64; 6],
}

/// SPICE's default channel width, for the overlap capacitances.
const DEFAULT_W: f64 = 1e-4;

impl Mos {
    pub fn new(name: String, nodes: [usize; 6], model: MosModel, slots: [usize; 5]) -> Self {
        let [d, g, s, b, di, si] = nodes;
        Self {
            name,
            d,
            g,
            s,
            b,
            di,
            si,
            model,
            slots,
            vgs: 0.0,
            vds: 0.0,
            vbs: 0.0,
            id: 0.0,
            ib: 0.0,
            lin: [0.0; 6],
        }
    }

    pub fn converged(&self, x: &[f64]) -> bool {
        let t = self.model.polarity;
        let vbs = t * (x[self.b] - x[self.si]);
        let vgs = t * (x[self.g] - x[self.si]);
        let vds = t * (x[self.di] - x[self.si]);
        let (dvbs, dvgs, dvds) = (vbs - self.vbs, vgs - self.vgs, vds - self.vds);
        let dvbd = dvbs - dvds;
        let [cd, gm, gds, gmbs, gbd, normal] = self.lin;
        let predicted = if normal > 0.0 {
            cd - gbd * dvbd + gmbs * dvbs + gm * dvgs + gds * dvds
        } else {
            cd - (gbd - gmbs) * dvbd - gm * (dvgs - dvds) + gds * dvds
        };
        close(predicted, cd)
    }

    pub fn load(&mut self, l: &mut Load) {
        let m = &self.model;
        let t = m.polarity;
        let (di, si, g, b) = (self.di, self.si, self.g, self.b);
        let mut vbs = t * (l.x[b] - l.x[si]);
        let mut vgs = t * (l.x[g] - l.x[si]);
        let mut vds = t * (l.x[di] - l.x[si]);
        let von0 = t * m.vto;
        if l.init_junction {
            vbs = -1.0;
            vgs = t * m.vto;
            vds = 0.0;
        } else if l.limit {
            let (old_vgs, old_vds, old_vbs) = (self.vgs, self.vds, self.vbs);
            let old_vgd = old_vgs - old_vds;
            if old_vds >= 0.0 {
                vgs = fetlim(vgs, old_vgs, von0);
                vds = limvds(vds, old_vds);
            } else {
                let vgd = fetlim(vgs - vds, old_vgd, von0);
                vds = vgs - vgd;
                vds = -limvds(-vds, -old_vds);
            }
            let vcrit = VT * (VT / (std::f64::consts::SQRT_2 * m.is)).ln();
            if vds >= 0.0 {
                let (v, lim) = pnjlim(vbs, old_vbs, VT, vcrit);
                vbs = v;
                l.noncon |= lim;
            } else {
                let (v, lim) = pnjlim(vbs - vds, old_vbs - old_vds, VT, vcrit);
                vbs = v + vds;
                l.noncon |= lim;
            }
        }
        self.vbs = vbs;
        self.vgs = vgs;
        self.vds = vds;
        let vbd = vbs - vds;
        let vgd = vgs - vds;
        // Bulk junctions.
        let bulk = |v: f64| junction(v, m.is, VT, None);
        let (mut cbs, mut gbs) = bulk(vbs);
        let (mut cbd, mut gbd) = bulk(vbd);
        // Drain current in the normal (vds >= 0) or reversed orientation.
        let normal = vds >= 0.0;
        let (vb, vg, vd) = if normal {
            (vbs, vgs, vds)
        } else {
            (vbd, vgd, -vds)
        };
        let sphi = m.phi.sqrt();
        let sarg = if vb <= 0.0 {
            (m.phi - vb).sqrt()
        } else {
            (sphi / (1.0 + 0.5 * vb / m.phi)).max(0.0)
        };
        let von = t * m.vto + m.gamma * (sarg - sphi);
        let vgst = vg - von;
        let beta = m.kp;
        let arg = if sarg > 0.0 {
            m.gamma / (2.0 * sarg)
        } else {
            0.0
        };
        let (cdrain, gm, gds, gmbs) = if vgst <= 0.0 {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            let betap = beta * (1.0 + m.lambda * vd);
            if vgst <= vd {
                let gm = betap * vgst;
                (
                    betap * vgst * vgst * 0.5,
                    gm,
                    m.lambda * beta * vgst * vgst * 0.5,
                    gm * arg,
                )
            } else {
                let gm = betap * vd;
                (
                    betap * vd * (vgst - 0.5 * vd),
                    gm,
                    betap * (vgst - vd) + m.lambda * beta * vd * (vgst - 0.5 * vd),
                    gm * arg,
                )
            }
        };
        // Charges: junction depletion and constant overlap capacitances.
        let (mut cgs_i, mut cgd_i, mut cgb_i) = (0.0, 0.0, 0.0);
        let (mut gcgs, mut gcgd, mut gcgb) = (0.0, 0.0, 0.0);
        if l.charges() {
            let (qbd, capbd) = depletion(vbd, m.cbd, m.pb, 0.5, m.fc);
            let (qbs, capbs) = depletion(vbs, m.cbs, m.pb, 0.5, m.fc);
            let (ibd, gbd_c) = l.charge(self.slots[0], qbd, capbd);
            let (ibs, gbs_c) = l.charge(self.slots[1], qbs, capbs);
            cbd += ibd;
            gbd += gbd_c;
            cbs += ibs;
            gbs += gbs_c;
            let (cgso, cgdo, cgbo) = (m.cgso * DEFAULT_W, m.cgdo * DEFAULT_W, m.cgbo * 1e-4);
            (cgs_i, gcgs) = l.charge(self.slots[2], cgso * vgs, cgso);
            (cgd_i, gcgd) = l.charge(self.slots[3], cgdo * vgd, cgdo);
            (cgb_i, gcgb) = l.charge(self.slots[4], cgbo * (vgs - vbs), cgbo);
        }
        // Terminal currents into drain and bulk (overlap charge currents excluded).
        let _ = (cgs_i, cgd_i, cgb_i);
        self.id = t * (if normal { cdrain } else { -cdrain } - cbd);
        self.ib = t * (cbd + cbs);
        let cd_signed = if normal { cdrain } else { -cdrain } - cbd;
        self.lin = [
            cd_signed,
            gm,
            gds,
            gmbs,
            gbd,
            if normal { 1.0 } else { -1.0 },
        ];
        let ceqbs = t * (cbs - gbs * vbs);
        let ceqbd = t * (cbd - gbd * vbd);
        let cdreq = if normal {
            t * (cdrain - gds * vds - gm * vgs - gmbs * vbs)
        } else {
            -t * (cdrain - gds * (-vds) - gm * vgd - gmbs * vbd)
        };
        let (xnrm, xrev) = if normal { (1.0, 0.0) } else { (0.0, 1.0) };
        let gd = if m.rd > 0.0 { 1.0 / m.rd } else { 0.0 };
        let gs = if m.rs > 0.0 { 1.0 / m.rs } else { 0.0 };
        let (d, s) = (self.d, self.s);
        l.add(d, d, gd);
        l.add(s, s, gs);
        l.add(b, b, gbd + gbs);
        l.add(di, di, gd + gds + gbd + xrev * (gm + gmbs));
        l.add(si, si, gs + gds + gbs + xnrm * (gm + gmbs));
        l.add(d, di, -gd);
        l.add(s, si, -gs);
        l.add(b, di, -gbd);
        l.add(b, si, -gbs);
        l.add(di, d, -gd);
        l.add(di, g, (xnrm - xrev) * gm);
        l.add(di, b, -gbd + (xnrm - xrev) * gmbs);
        l.add(di, si, -gds - xnrm * (gm + gmbs));
        l.add(si, g, -(xnrm - xrev) * gm);
        l.add(si, s, -gs);
        l.add(si, b, -gbs - (xnrm - xrev) * gmbs);
        l.add(si, di, -gds - xrev * (gm + gmbs));
        l.inject(b, -(ceqbs + ceqbd));
        l.inject(di, ceqbd - cdreq);
        l.inject(si, cdreq + ceqbs);
        // Overlap capacitors as linear two-terminal elements (polarity-free).
        for (a, c, i, gc, v) in [
            (g, si, cgs_i, gcgs, vgs),
            (g, di, cgd_i, gcgd, vgd),
            (g, b, cgb_i, gcgb, vgs - vbs),
        ] {
            if gc != 0.0 || i != 0.0 {
                l.conductance(a, c, gc);
                l.current(a, c, t * (i - gc * v));
            }
        }
    }
}
