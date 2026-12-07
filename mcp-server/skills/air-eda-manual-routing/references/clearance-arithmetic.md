# Clearance arithmetic

All board coordinates are canvas units: **10 = 1 mm**. Read the configured minima from
`get_design_rules_config` (`min_clearance`, `min_via_track_clearance`,
`min_via_pad_clearance`, `min_via_clearance`, `min_edge_clearance`). Never relax a minimum
to make a route fit.

## Track between two pads (connector row lane)

```
usable_gap = center_spacing - padA_half_width - padB_half_width
fits       = usable_gap >= track_width + 2 * min_clearance
```

Use the resolved pad rectangles from `get_board_pads`, not pad centres. If the lane does
not fit, route outside the whole adjacent-pad envelope.

## Via near a foreign track

```
gap = distance(via_center, track_centerline) - via_radius - track_half_width
ok  = gap >= min_via_track_clearance
```

Check both directions: the proposed via against existing tracks, and existing vias
against the proposed track. Place the layer change on the source side of an obstacle,
never beyond its crossing line.

## Whole-segment clearance

Clearance is the minimum over the entire segment, not its endpoints. A diagonal wedge
between fine-pitch pads can tighten from 0.14 mm to 0.08 mm mid-span. Prefer escaping
along the pad's long axis, then an orthogonal dogleg, with the via at an obstacle-clear x.

## Copper-body overlap guard

The `add_trace` short guard checks copper-body overlap only, using the pairwise half-width
sum. It is not a clearance check; the authoritative DRC is the preview.

## Exact-boundary values

A gap that lands exactly on a configured minimum can fail on 0.01 mm rounding. Treat
exact-boundary values as unproven until `preview_board_changeset` accepts them.
