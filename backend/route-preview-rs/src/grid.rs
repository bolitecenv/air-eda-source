//! Existing native routing grids and costs, shared without a browser rewrite.
use crate::geometry::point_segment_distance;
pub const RRR_PENALTY: i64 = 1000; // extra A* cost to cross a cell owned by another net
/// Per-unit A* cost of negotiated-congestion history on a cell. Rip-up/retry
/// bumps history around the crossing it keeps hitting, so the A* progressively
/// prefers a detour (often via an inner layer) over re-crossing the same
/// blocked channel — breaks crossed=1 oscillation on dense buses. Set high
/// enough that even 1-2 rip-ups push the route to a different layer.
pub const RRR_HIST_WEIGHT: i64 = 80;
/// Saturation cap for per-cell congestion history; costs stay bounded.
pub const RRR_HIST_CAP: u32 = 25;

pub const RRR_VIA_COST: i64 = 200; // cost of a layer change (lower = more layer usage)

/// Extra cost for a 45° heading change. Tracks then prefer a few long
/// straight/45° runs over a staircase of one-cell zig-zags (which A* would
/// otherwise treat as equal cost, since 10+14 == 14+10).
pub const RRR_TURN_COST: i64 = 12;

/// Extra cost for a 90° heading change (both pure H↔V right angles and
/// 45°↔135° V-notch triangles, i.e. `dot == 0`). Priced above two 45° turns
/// plus one straight cell (`2 * 12 + 10 = 34`) so A* prefers 45° chamfers and
/// smooth trapezoid detours, while staying tight enough to keep A* search
/// expansion fast and well below `RRR_VIA_COST` (`200`).
pub const RRR_RIGHT_ANGLE_COST: i64 = 42;

/// Extra cost (on top of `RRR_RIGHT_ANGLE_COST`) for a heading reversal of
/// more than 90° (`dot < 0`, 135°/180° hairpin) — the trace doubling back on
/// itself, which forms sharp acute notches that act as impedance
/// discontinuities and small radiators. Charged both for in-layer zig-zags
/// and for the first move after a via (which carries the pre-via heading),
/// so vias don't exit back the way the trace came.
pub const RRR_REVERSAL_COST: i64 = 60;

/// Edge-to-edge spacing required between two via barrels (canvas units).
pub const RRR_VIA_GAP: f64 = 2.0;

/// Uniform occupancy grid for the A* router. Cells are `cell` canvas units wide.
pub struct RouteGrid {
    pub cell: f64,
    pub min_x: f64,
    pub min_y: f64,
    pub cols: usize,
    pub rows: usize,
    pub blocked: Vec<bool>,
}

impl RouteGrid {
    pub fn new(min_x: f64, min_y: f64, max_x: f64, max_y: f64, cell: f64) -> Self {
        let cols = (((max_x - min_x) / cell).ceil() as usize).max(1) + 1;
        let rows = (((max_y - min_y) / cell).ceil() as usize).max(1) + 1;
        Self {
            cell,
            min_x,
            min_y,
            cols,
            rows,
            blocked: vec![false; cols * rows],
        }
    }

    pub fn cell_of(&self, x: f64, y: f64) -> (usize, usize) {
        let c =
            (((x - self.min_x) / self.cell).round() as i64).clamp(0, self.cols as i64 - 1) as usize;
        let r =
            (((y - self.min_y) / self.cell).round() as i64).clamp(0, self.rows as i64 - 1) as usize;
        (c, r)
    }

    pub fn center(&self, c: usize, r: usize) -> (f64, f64) {
        (
            self.min_x + c as f64 * self.cell,
            self.min_y + r as f64 * self.cell,
        )
    }

    pub fn set(&mut self, c: usize, r: usize, value: bool) {
        if c < self.cols && r < self.rows {
            self.blocked[r * self.cols + c] = value;
        }
    }

    pub fn is_blocked(&self, c: usize, r: usize) -> bool {
        self.blocked[r * self.cols + c]
    }

    /// Whether the cell under a world point is an obstacle.
    pub fn is_blocked_at(&self, x: f64, y: f64) -> bool {
        let (c, r) = self.cell_of(x, y);
        self.is_blocked(c, r)
    }

    /// The cell whose centre is exactly `point` (or the nearest one).
    pub fn cell_of_exact(&self, point: (f64, f64)) -> (usize, usize) {
        self.cell_of(point.0, point.1)
    }

    pub fn block_rect(&mut self, cx: f64, cy: f64, w: f64, h: f64) {
        let (c0, r0) = self.cell_of(cx - w / 2.0, cy - h / 2.0);
        let (c1, r1) = self.cell_of(cx + w / 2.0, cy + h / 2.0);
        for r in r0..=r1 {
            for c in c0..=c1 {
                self.set(c, r, true);
            }
        }
    }

    /// Via sites are points, so do not enlarge their circular exclusion by a
    /// cell diagonal. Track grids add their own interpolation margin below.
    pub fn block_disk_centres(&mut self, cx: f64, cy: f64, radius: f64) {
        let (c0, r0) = self.cell_of(cx - radius, cy - radius);
        let (c1, r1) = self.cell_of(cx + radius, cy + radius);
        for r in r0..=r1 {
            for c in c0..=c1 {
                let (x, y) = self.center(c, r);
                if (x - cx).hypot(y - cy) < radius - 1e-6 {
                    self.set(c, r, true);
                }
            }
        }
    }

    pub fn block_segment_with_radius(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, radius: f64) {
        // Rasterize the actual round-ended copper envelope. A sequence of
        // square stamps closes diagonal via corridors which are physically
        // clear. Inflate by half a diagonal grid step so intermediate A*
        // points also stay outside the required envelope.
        let envelope = radius + self.cell * std::f64::consts::FRAC_1_SQRT_2;
        let (c0, r0) = self.cell_of(x1.min(x2) - envelope, y1.min(y2) - envelope);
        let (c1, r1) = self.cell_of(x1.max(x2) + envelope, y1.max(y2) + envelope);
        for r in r0..=r1 {
            for c in c0..=c1 {
                let (x, y) = self.center(c, r);
                if point_segment_distance(x, y, x1, y1, x2, y2) < envelope {
                    self.set(c, r, true);
                }
            }
        }
    }
}

pub struct LayerGrid {
    /// Shared only by searches within this route request; never a global flag.
    pub cancellation: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub cell: f64,
    pub min_x: f64,
    pub min_y: f64,
    pub cols: usize,
    pub rows: usize,
    /// Number of copper layers (2..20).
    pub layer_count: usize,
    // own[layer][idx]: -2 hard obstacle, -1 free, >=0 owning connection index.
    pub own: Vec<Vec<i32>>,
    // Negotiated-congestion history: how many times each cell was involved in a
    // rip-up/retry. A* adds a per-use penalty so a repeatedly-crossed channel
    // grows progressively more expensive and later attempts detour around it
    // (Freerouting-style "history" term) instead of re-crossing it forever —
    // this is what breaks the crossed=1 oscillation on dense buses.
    pub hist: Vec<Vec<u32>>,
    /// Normal through-via centres blocked by fixed copper on any layer.
    pub via_blocked: Vec<bool>,
}

impl LayerGrid {
    pub fn from_hard(layers: &[RouteGrid]) -> Self {
        let own = layers
            .iter()
            .map(|g| {
                g.blocked
                    .iter()
                    .map(|&b| if b { -2 } else { -1 })
                    .collect::<Vec<i32>>()
            })
            .collect();
        let hist = layers.iter().map(|g| vec![0u32; g.blocked.len()]).collect();
        LayerGrid {
            cancellation: None,
            cell: layers[0].cell,
            min_x: layers[0].min_x,
            min_y: layers[0].min_y,
            cols: layers[0].cols,
            rows: layers[0].rows,
            layer_count: layers.len(),
            own,
            hist,
            via_blocked: vec![false; layers[0].cols * layers[0].rows],
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
    }
    /// Accumulate congestion history on a disk of cells around (c,r) on layer
    /// `l`, saturating at `RRR_HIST_CAP` so costs stay bounded (a path exists
    /// but just gets more expensive, never truly impassable).
    pub fn bump_hist(&mut self, l: usize, c: usize, r: usize, radius: i64, amt: u32) {
        for dr in -radius..=radius {
            for dc in -radius..=radius {
                if dc * dc + dr * dr > radius * radius {
                    continue;
                }
                let nc = c as i64 + dc;
                let nr = r as i64 + dr;
                if nc < 0 || nr < 0 || nc >= self.cols as i64 || nr >= self.rows as i64 {
                    continue;
                }
                let idx = self.idx(nc as usize, nr as usize);
                self.hist[l][idx] = self.hist[l][idx].saturating_add(amt).min(RRR_HIST_CAP);
            }
        }
    }
    pub fn idx(&self, c: usize, r: usize) -> usize {
        r * self.cols + c
    }
    pub fn cell_of(&self, x: f64, y: f64) -> (usize, usize) {
        let c =
            (((x - self.min_x) / self.cell).round() as i64).clamp(0, self.cols as i64 - 1) as usize;
        let r =
            (((y - self.min_y) / self.cell).round() as i64).clamp(0, self.rows as i64 - 1) as usize;
        (c, r)
    }
    pub fn center(&self, c: usize, r: usize) -> (f64, f64) {
        (
            self.min_x + c as f64 * self.cell,
            self.min_y + r as f64 * self.cell,
        )
    }
    pub fn is_hard(&self, l: usize, c: usize, r: usize) -> bool {
        self.own[l][self.idx(c, r)] == -2
    }
    pub fn owner(&self, l: usize, c: usize, r: usize) -> i32 {
        self.own[l][self.idx(c, r)]
    }
    /// Claim free cells within `hr` cells of (c,r) on layer `l` for `conn`,
    /// recording them so they can be released on rip-up.
    pub fn mark(
        &mut self,
        l: usize,
        c: usize,
        r: usize,
        hr: i64,
        conn: i32,
        owned: &mut Vec<(u8, usize)>,
    ) {
        for dr in -hr..=hr {
            for dc in -hr..=hr {
                if dc * dc + dr * dr > hr * hr {
                    continue;
                }
                let nc = c as i64 + dc;
                let nr = r as i64 + dr;
                if nc < 0 || nr < 0 || nc >= self.cols as i64 || nr >= self.rows as i64 {
                    continue;
                }
                let idx = self.idx(nc as usize, nr as usize);
                if self.own[l][idx] == -1 {
                    self.own[l][idx] = conn;
                    owned.push((l as u8, idx));
                }
            }
        }
    }
    pub fn release(&mut self, conn: i32, owned: &[(u8, usize)]) {
        for &(l, idx) in owned {
            if self.own[l as usize][idx] == conn {
                self.own[l as usize][idx] = -1;
            }
        }
    }
    pub fn restore(&mut self, conn: i32, owned: &[(u8, usize)]) {
        for &(l, idx) in owned {
            if self.own[l as usize][idx] == -1 {
                self.own[l as usize][idx] = conn;
            }
        }
    }
    pub fn clear_hist(&mut self) {
        for layer in &mut self.hist {
            layer.fill(0);
        }
    }
    /// Force an axis-aligned world rectangle to hard-blocked on one layer (used
    /// to add extra clearance around a foreign pad during geometric repair).
    pub fn block_hard_rect(&mut self, l: usize, cx: f64, cy: f64, hw: f64, hh: f64) {
        let (c0, r0) = self.cell_of(cx - hw, cy - hh);
        let (c1, r1) = self.cell_of(cx + hw, cy + hh);
        for r in r0..=r1 {
            for c in c0..=c1 {
                let idx = self.idx(c, r);
                self.own[l][idx] = -2;
            }
        }
    }
    /// Cells a world segment passes through (for the pad→escape stub, which is
    /// not part of the A* path but still occupies copper).
    pub fn seg_cells(&self, x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<(usize, usize)> {
        let steps = ((x2 - x1).hypot(y2 - y1) / (self.cell * 0.5)).ceil() as usize + 1;
        let mut cells = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            cells.push(self.cell_of(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t));
        }
        cells
    }
}
