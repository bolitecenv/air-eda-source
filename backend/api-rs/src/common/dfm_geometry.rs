pub(crate) use board_engine_rs::common::assembly_dfm::geometry::*;

#[cfg(test)]
use crate::common::footprint::GerberFlash;
#[cfg(test)]
use core_rs::{BoardTrace, BoardVia, Project, ValidationIssue};
#[cfg(test)]
use std::collections::HashMap;

#[cfg(test)]
mod tests {

    use super::*;
    use crate::common::fabrication_gate::blocks_fabrication;
    fn trace(id: &str, layer: &str, a: [f64; 2], b: [f64; 2]) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some("N".into()),
            layer: layer.into(),
            width: 1.5,
            x1: a[0],
            y1: a[1],
            x2: b[0],
            y2: b[1],
        }
    }

    fn issues(p: &Project) -> Vec<ValidationIssue> {
        geometry_issues(p, &HashMap::new(), &[])
    }
    #[test]
    fn manufacturing_spacing_uses_saved_rules_and_preserves_same_net_inspection() {
        let mut p = Project::new("manufacturing-minima");
        p.board.layer_count = 8;
        p.design_rules = core_rs::DesignRulesConfig::jlcpcb_four_layer();
        p.board.traces = vec![
            trace("a", "front_copper", [0., 0.], [20., 0.]),
            trace("b", "front_copper", [0., 2.5], [20., 2.5]),
        ];
        p.board.traces[1].net_name = Some("other".into());
        let spacing = |p: &Project| {
            issues(p)
                .into_iter()
                .find(|i| i.code == "DFM_TRACE_SPACING")
        };
        assert!(
            spacing(&p).is_none(),
            "0.10 mm meets the multilayer 0.09 mm minimum; 0.16 mm is not mandatory"
        );
        p.board.traces[1].y1 = 2.39;
        p.board.traces[1].y2 = 2.39;
        let finding = spacing(&p).unwrap();
        assert_eq!(
            finding
                .detail
                .as_ref()
                .unwrap()
                .collision
                .as_ref()
                .unwrap()
                .required_gap_mm,
            Some(0.09)
        );
        assert!(blocks_fabrication(&finding));
        p.board.traces[1].net_name = Some("N".into());
        assert!(
            spacing(&p).is_some(),
            "same-net etch slits are still checked"
        );
        p.design_rules.min_clearance = 1.2;
        p.board.traces[1].y1 = 2.5;
        p.board.traces[1].y2 = 2.5;
        assert!(
            spacing(&p).is_some(),
            "stricter user rules must not be weakened"
        );
        p.board.traces[1].y1 = 2.7;
        p.board.traces[1].y2 = 2.7;
        assert!(spacing(&p).is_none(), "exact minimum passes");
    }
    #[test]
    fn recommended_annular_width_does_not_replace_absolute_minimum() {
        let mut p = Project::new("annular-minima");
        p.board.layer_count = 8;
        p.board.vias.push(BoardVia {
            id: "v".into(),
            x: 50.,
            y: 50.,
            diameter: 3.6,
            drill: 2.5,
            net_name: Some("N".into()),
            stack: None,
        });
        let finding = |p: &Project| {
            issues(p)
                .into_iter()
                .find(|i| i.code == "DFM_VIA_ANNULAR_RING")
                .unwrap()
        };
        assert!(
            !blocks_fabrication(&finding(&p)),
            "0.055 mm meets the 0.05 mm absolute minimum"
        );
        p.board.vias[0].diameter = 3.4;
        assert!(
            blocks_fabrication(&finding(&p)),
            "0.045 mm must still block"
        );
        p.board.vias.clear();
        let mut land = pad();
        land.plated = true;
        land.hole_width = 2.5;
        land.hole_height = 2.5;
        land.w = 6.;
        land.h = 6.;
        let pth = |land: &GerberFlash| {
            geometry_issues(&p, &HashMap::new(), &[(land.clone(), false)])
                .into_iter()
                .find(|i| i.code == "DFM_PTH_ANNULAR_RING")
                .unwrap()
        };
        assert!(
            !blocks_fabrication(&pth(&land)),
            "multilayer 0.175 mm ring meets the 0.15 mm minimum"
        );
        land.w = 5.4;
        land.h = 5.4;
        assert!(blocks_fabrication(&pth(&land)));
    }
    fn zone(layer: &str) -> core_rs::BoardZone {
        core_rs::BoardZone {
            id: "z".into(),
            layer: layer.into(),
            net_name: "N".into(),
            outline: vec![[-10., -10.], [60., -10.], [60., 30.], [-10., 30.]],
            clearance: 0.,
            edge_clearance: 0.,
            thermal_relief: false,
            spoke_width: 0.,
        }
    }
    fn codes(found: &[ValidationIssue], code: &str) -> Vec<ValidationIssue> {
        found.iter().filter(|i| i.code == code).cloned().collect()
    }
    #[test]
    fn pour_only_end_is_reported_but_routed_ends_are_not() {
        let mut p = Project::new("pour-stub");
        p.board.traces = vec![trace("reinforce", "back_copper", [0., 5.], [20., 5.])];
        assert!(
            codes(&issues(&p), "DFM_POUR_ONLY_STUB").is_empty(),
            "no pour: dangling, not pour-only"
        );
        assert_eq!(codes(&issues(&p), "DFM_DANGLING_TRACE").len(), 2);
        p.board.zones.push(zone("back_copper"));
        let found = issues(&p);
        let stubs = codes(&found, "DFM_POUR_ONLY_STUB");
        assert_eq!(stubs.len(), 2, "both ends rest only on pour");
        assert!(
            codes(&found, "DFM_DANGLING_TRACE").is_empty(),
            "pour still exempts the dangling error"
        );
        let s = &stubs[0];
        assert_eq!(
            s.location.as_ref().unwrap().trace_id.as_deref(),
            Some("reinforce")
        );
        assert_eq!(s.location.as_ref().unwrap().x, Some(0.));
        assert_eq!(
            s.detail
                .as_ref()
                .unwrap()
                .collision
                .as_ref()
                .map(|c| c.layer.clone()),
            None
        );
        assert!(!blocks_fabrication(s), "new debris checks start as info");
        // A via at one end and a trace at the other: no pour-only ends remain.
        p.board.vias.push(BoardVia {
            id: "v".into(),
            x: 0.,
            y: 5.,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some("N".into()),
            stack: None,
        });
        p.board
            .traces
            .push(trace("next", "back_copper", [20., 5.], [20., 20.]));
        let ends: Vec<_> = codes(&issues(&p), "DFM_POUR_ONLY_STUB")
            .iter()
            .filter(|i| i.location.as_ref().unwrap().trace_id.as_deref() == Some("reinforce"))
            .cloned()
            .collect();
        assert!(ends.is_empty());
    }
    fn pad() -> GerberFlash {
        GerberFlash {
            angle: 0.0,
            refdes: "P1".into(),
            component_path: Some("p1".into()),
            pin: "1".into(),
            net: Some("N".into()),
            mechanical: false,
            cx: 10.,
            cy: 4.,
            w: 4.,
            h: 4.,
            shape: "circle".into(),
            roundrect_rratio: 0.,
            plated: false,
            npth: false,
            hole_width: 0.,
            hole_height: 0.,
            hole_angle: 0.,
        }
    }
}
