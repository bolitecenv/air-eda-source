//! Device model parameters with SPICE defaults, at the nominal temperature
//! (27 °C). Parameters the engine does not implement are refused, except
//! temperature parameters, which have no effect at the nominal temperature.
use crate::parse::ModelCard;

/// Boltzmann constant over the electron charge, V/K, from the same CODATA
/// 2014 values as ngspice (1.38064852e-23 J/K, 1.6021766208e-19 C).
pub const K_OVER_Q: f64 = 1.380_648_52e-23 / 1.602_176_620_8e-19;
/// SPICE's nominal temperature, 27 °C.
pub const T_NOMINAL: f64 = 300.15;
/// Thermal voltage at the nominal temperature.
pub const VT: f64 = K_OVER_Q * T_NOMINAL;

/// Accepted without effect at the nominal temperature (or documentation only).
const NEUTRAL: &[&str] = &[
    "tnom", "xti", "eg", "xtb", "trs1", "trs2", "tbv1", "tbv2", "kf", "af", "level", "iave", "vpk",
    "mfg", "type",
];

fn take(card: &ModelCard, known: &[&str], name: &str) -> Result<(), String> {
    for key in card.params.keys() {
        if !known.contains(&key.as_str()) && !NEUTRAL.contains(&key.as_str()) {
            return Err(format!(
                "model {name}: parameter {key} is not supported by the AIR-eda circuit simulator"
            ));
        }
    }
    Ok(())
}

fn get(card: &ModelCard, key: &str, default: f64) -> f64 {
    card.params.get(key).copied().unwrap_or(default)
}

#[derive(Clone, Debug)]
pub struct DiodeModel {
    pub is: f64,
    pub n: f64,
    pub rs: f64,
    pub cjo: f64,
    pub vj: f64,
    pub m: f64,
    pub fc: f64,
    pub tt: f64,
    /// Breakdown voltage, if any, and the current at it.
    pub bv: Option<f64>,
    pub ibv: f64,
}

impl DiodeModel {
    pub fn from(card: &ModelCard, name: &str) -> Result<Self, String> {
        take(
            card,
            &[
                "is", "n", "rs", "cjo", "cj0", "vj", "m", "fc", "tt", "bv", "ibv",
            ],
            name,
        )?;
        Ok(Self {
            is: get(card, "is", 1e-14),
            n: get(card, "n", 1.0),
            rs: get(card, "rs", 0.0),
            cjo: card
                .params
                .get("cjo")
                .or(card.params.get("cj0"))
                .copied()
                .unwrap_or(0.0),
            vj: get(card, "vj", 1.0),
            m: get(card, "m", 0.5),
            fc: get(card, "fc", 0.5),
            tt: get(card, "tt", 0.0),
            bv: card.params.get("bv").copied().filter(|v| *v > 0.0),
            ibv: get(card, "ibv", 1e-3),
        })
    }

    /// The breakdown voltage adjusted so the current at `bv` equals `ibv`
    /// (SPICE's `tBrkdwnV`).
    pub fn breakdown(&self) -> Option<f64> {
        let bv = self.bv?;
        let vt = VT * self.n;
        let cbv = self.ibv;
        if cbv < self.is * bv / vt {
            return Some(bv);
        }
        let tol = 1e-3 * cbv;
        let mut xbv = bv - vt * (1.0 + cbv / self.is).ln();
        for _ in 0..25 {
            xbv = bv - vt * (cbv / self.is + 1.0 - xbv / vt).ln();
            let xcbv = self.is * ((bv - xbv) / vt).exp() - 1.0 + xbv / vt;
            if (xcbv - cbv).abs() <= tol {
                break;
            }
        }
        Some(xbv)
    }
}

#[derive(Clone, Debug)]
pub struct BjtModel {
    /// +1 for NPN, -1 for PNP.
    pub polarity: f64,
    pub is: f64,
    pub bf: f64,
    pub nf: f64,
    pub vaf: f64,
    pub ikf: f64,
    pub ise: f64,
    pub ne: f64,
    pub br: f64,
    pub nr: f64,
    pub var: f64,
    pub ikr: f64,
    pub isc: f64,
    pub nc: f64,
    pub rb: f64,
    pub re: f64,
    pub rc: f64,
    pub cje: f64,
    pub vje: f64,
    pub mje: f64,
    pub tf: f64,
    pub cjc: f64,
    pub vjc: f64,
    pub mjc: f64,
    pub tr: f64,
    pub fc: f64,
    /// Substrate junction saturation current and emission coefficient.
    pub iss: f64,
    pub ns: f64,
}

impl BjtModel {
    pub fn from(card: &ModelCard, name: &str) -> Result<Self, String> {
        let polarity = match card.kind.as_str() {
            "npn" => 1.0,
            "pnp" => -1.0,
            other => return Err(format!("model {name}: {other} is not a transistor model")),
        };
        take(
            card,
            &[
                "is", "bf", "nf", "vaf", "va", "ikf", "ik", "ise", "ne", "br", "nr", "var", "vb",
                "ikr", "isc", "nc", "rb", "re", "rc", "cje", "vje", "pe", "mje", "me", "tf", "cjc",
                "vjc", "pc", "mjc", "mc", "tr", "fc", "iss", "ns",
            ],
            name,
        )?;
        let inf = |key: &str, alt: &str| {
            card.params
                .get(key)
                .or(card.params.get(alt))
                .copied()
                .filter(|v| *v > 0.0)
                .unwrap_or(f64::INFINITY)
        };
        let either = |key: &str, alt: &str, default: f64| {
            card.params
                .get(key)
                .or(card.params.get(alt))
                .copied()
                .unwrap_or(default)
        };
        Ok(Self {
            polarity,
            is: get(card, "is", 1e-16),
            bf: get(card, "bf", 100.0),
            nf: get(card, "nf", 1.0),
            vaf: inf("vaf", "va"),
            ikf: inf("ikf", "ik"),
            ise: get(card, "ise", 0.0),
            ne: get(card, "ne", 1.5),
            br: get(card, "br", 1.0),
            nr: get(card, "nr", 1.0),
            var: inf("var", "vb"),
            ikr: inf("ikr", "ikr"),
            isc: get(card, "isc", 0.0),
            nc: get(card, "nc", 2.0),
            rb: get(card, "rb", 0.0),
            re: get(card, "re", 0.0),
            rc: get(card, "rc", 0.0),
            cje: get(card, "cje", 0.0),
            vje: either("vje", "pe", 0.75),
            mje: either("mje", "me", 0.33),
            tf: get(card, "tf", 0.0),
            cjc: get(card, "cjc", 0.0),
            vjc: either("vjc", "pc", 0.75),
            mjc: either("mjc", "mc", 0.33),
            tr: get(card, "tr", 0.0),
            fc: get(card, "fc", 0.5),
            iss: get(card, "iss", 0.0),
            ns: get(card, "ns", 1.0),
        })
    }
}

/// Level 1 (Shichman-Hodges) MOSFET with SPICE's default geometry
/// (W = L = 100 µm, so the transconductance factor is KP).
#[derive(Clone, Debug)]
pub struct MosModel {
    /// +1 for NMOS, -1 for PMOS.
    pub polarity: f64,
    pub vto: f64,
    pub kp: f64,
    pub gamma: f64,
    pub phi: f64,
    pub lambda: f64,
    pub rd: f64,
    pub rs: f64,
    pub cbd: f64,
    pub cbs: f64,
    pub is: f64,
    pub pb: f64,
    pub cgso: f64,
    pub cgdo: f64,
    pub cgbo: f64,
    pub fc: f64,
}

impl MosModel {
    pub fn from(card: &ModelCard, name: &str) -> Result<Self, String> {
        let polarity = match card.kind.as_str() {
            "nmos" => 1.0,
            "pmos" => -1.0,
            other => return Err(format!("model {name}: {other} is not a MOSFET model")),
        };
        if let Some(level) = card.params.get("level") {
            if *level != 1.0 {
                return Err(format!(
                    "model {name}: only MOSFET level 1 is supported (got {level})"
                ));
            }
        }
        take(
            card,
            &[
                "vto", "vt0", "kp", "gamma", "phi", "lambda", "rd", "rs", "cbd", "cbs", "is", "pb",
                "cgso", "cgdo", "cgbo", "fc",
            ],
            name,
        )?;
        Ok(Self {
            polarity,
            vto: card
                .params
                .get("vto")
                .or(card.params.get("vt0"))
                .copied()
                .unwrap_or(0.0),
            kp: get(card, "kp", 2e-5),
            gamma: get(card, "gamma", 0.0),
            phi: get(card, "phi", 0.6),
            lambda: get(card, "lambda", 0.0),
            rd: get(card, "rd", 0.0),
            rs: get(card, "rs", 0.0),
            cbd: get(card, "cbd", 0.0),
            cbs: get(card, "cbs", 0.0),
            is: get(card, "is", 1e-14),
            pb: get(card, "pb", 0.8),
            cgso: get(card, "cgso", 0.0),
            cgdo: get(card, "cgdo", 0.0),
            cgbo: get(card, "cgbo", 0.0),
            fc: get(card, "fc", 0.5),
        })
    }
}
