//! Library unit geometry and independently placed views of one physical component.
use super::layout::{component_layout, ComponentLayout};
use crate::kicad_symbol::SymbolGraphic;
use core_rs::{symbol_unit_key, Component, SchematicLayout};
use std::collections::BTreeSet;

pub fn suffix(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// The unit is a reusable library object, in the library's millimetre coordinates.
pub fn partition(
    graphic: &SymbolGraphic,
    number: u32,
    label: &str,
    pins: &[String],
) -> crate::kicad_symbol::SymbolUnit {
    let wanted: BTreeSet<_> = pins.iter().map(String::as_str).collect();
    if let Some(native) = graphic.units.iter().find(|u| {
        u.pins
            .iter()
            .map(|p| p.number.as_str())
            .collect::<BTreeSet<_>>()
            == wanted
    }) {
        return crate::kicad_symbol::SymbolUnit {
            unit: number,
            label: Some(label.into()),
            ..native.clone()
        };
    }
    let mut selected = graphic
        .pins
        .iter()
        .filter(|p| wanted.contains(p.number.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let left = selected.len().div_ceil(2);
    let rows = left.max(1);
    let width = 40.64;
    for (i, pin) in selected.iter_mut().enumerate() {
        let is_left = i < left;
        let row = if is_left { i } else { i - left };
        pin.x = if is_left {
            -width / 2. - 5.08
        } else {
            width / 2. + 5.08
        };
        pin.y = ((rows as f64 - 1.) / 2. - row as f64) * 2.54;
        pin.angle = if is_left { 0. } else { 180. };
        pin.length = 5.08;
    }
    let height = (rows as f64 + 1.) * 2.54;
    crate::kicad_symbol::SymbolUnit {
        unit: number,
        label: Some(label.into()),
        pins: selected,
        primitives: vec![crate::kicad_symbol::SymbolPrimitive::Rectangle {
            x1: -width / 2.,
            y1: -height / 2.,
            x2: width / 2.,
            y2: height / 2.,
        }],
    }
}

pub fn views(
    component: &Component,
    layout: &SchematicLayout,
    graphic: Option<&SymbolGraphic>,
) -> Vec<(String, String, ComponentLayout)> {
    let Some(units) = layout
        .symbol_units
        .get(&component.id)
        .filter(|u| !u.is_empty())
    else {
        return vec![(
            component.id.clone(),
            component.refdes.clone(),
            component_layout(graphic, component.symbol_ref.as_deref()),
        )];
    };
    units
        .iter()
        .enumerate()
        .map(|(index, number)| {
            let unit = graphic.and_then(|g| g.units.iter().find(|u| u.unit == *number));
            let cell = if unit.is_some() {
                component_layout(graphic, Some(&format!("symbol#{number}")))
            } else {
                component_layout(None, None)
            };
            let label = unit
                .and_then(|u| u.label.as_deref())
                .map(|s| format!(" · {s}"))
                .unwrap_or_default();
            (
                symbol_unit_key(&component.id, &format!("unit-{number}")),
                format!("{}{}{label}", component.refdes, suffix(index)),
                cell,
            )
        })
        .collect()
}
