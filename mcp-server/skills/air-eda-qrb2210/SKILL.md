---
name: air-eda-qrb2210
description: Apply the QRB2210 SMARC EVT case study to dense processor modules in AIR-EDA. Use for QRB2210, SMARC, DDR, BGA and HDI design reviews or to reproduce the C-HDI8-M8 verification sequence.
---

# QRB2210 SMARC EVT — design and verification sequence

Use this as a worked example. Start with the user's actual revision, constraints and component data. Treat the dimensions, signal counts and acceptance results below as observations of one board. Never copy its coordinates, project IDs or numeric limits into another design by default.

1. **Baseline.** Save the current version. Record connector positions, mechanical envelope, locked components, assembly side and existing edits. Compare placement alternatives by actual BGA exits, DDR corridors, decoupling paths and return copper. The all-front C placement was a project choice.
2. **Manufacturing.** Read skill://air-eda-manufacturing-profile/SKILL.md. The eight-layer reference used 3+2+3, ENIG, copper-filled planarized laser vias and a 0.05 mm radial budget. Its 0.08 mm minimum track and spacing were explicit overrides. Preserve justified overrides during migration. A profile name alone cannot recover them.
3. **Escape.** Read skill://air-eda-hdi-design/SKILL.md. Compare full-array occupancy and reference cutouts, then choose where to stagger or rejoin pairs. At 0.4 mm pitch, a 0.25 mm circular land centered on its ball leaves 0.15 mm to an equal adjacent pad. This calculation alone says nothing about hole registration, plane cutouts or process availability.
4. **Planes and routes.** Read skill://air-eda-power-integrity/SKILL.md and skill://air-eda-routing-recovery/SKILL.md. Reserve critical corridors, route constrained signals, then use scoped A* on replaceable nets. Preserve a working candidate before optimizing via count and short zigzags.
5. **Timing and edits.** Read skill://air-eda-length-matching/SKILL.md. Verify endpoint connectivity before tuning. Compare `inspect_length_tuning` before and after. On mixed HDI paths check residual straight-to-straight corners independently from the number of circular arcs. Recheck series paths and branch junctions after rounding, via moves and neck repairs.
6. **Submission.** Read skill://air-eda-release-gate/SKILL.md. Resolve process warnings by checking process intent and actual geometry. Check all layers, refill planes and inspect changed findings. Export only the revision that passed.

## Regression evidence

The DRC6 profile migration retained the existing geometry. It measured 1,420/1,420 required connections, 246 complete nets, 20 complete differential pairs, 115 planar length matches, 3,971 vias and 296 short zigzags. Endpoint gaps, shorts, copper necks and reference findings were zero. The 1,340 via-in-pad locations matched the specified process. No physical stack was supplied, so impedance, propagation delay and thermal margin remain separate questions.

For a new project report its own measured numbers. Distinguish validation of existing copper from a full reroute. The 34-configuration RC filter regression checks stack transitions and fabrication output, not dense-board routing completion.

For a concrete containment calculation, migration sequence and reporting template read [references/verification.md](references/verification.md).
