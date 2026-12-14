# QRB2210 reference checks

## Separate a geometric fix from a process declaration

The 8-layer example used 0.075 mm laser holes, 0.225 mm nominal laser lands and 0.15 mm mechanical core holes with 0.30 mm lands. On a round 0.25 mm pad with 0.010 mm centre offset:

- Drill edge margin = (0.250 − 0.075)/2 − 0.010 = 0.0775 mm.
- Remaining drill margin with the example's 0.050 mm radial budget = 0.0275 mm.
- Nominal land edge margin = (0.250 − 0.225)/2 − 0.010 = 0.0025 mm.

The third number is much smaller. A positive drill margin alone cannot establish land containment or clearance to another net. At a plane neck, compare a centred via, a small offset and a change to the surrounding copper. Inspect the full via stack, plane openings and trace endpoints after refilling. Do not transfer the radial drill budget to the land calculation.

## Migrate an already routed project

1. Save a version and read the project again. Preserve recent deletions, manual additions, branch topology and locked traces. Never substitute an older clean board for the user's working revision.
2. Capture all dimensional settings before applying the profile. In the PCB editor select the option to keep existing dimensions. With MCP include the saved dimensional overrides in the same profile patch. On this case the 0.08 mm width and gap correspond to 0.8 canvas units.
3. For a settings-only migration compare board geometry before and after saving and reopening. If a physical stack was deliberately added, compare the copper and placement separately. Explain any geometry change before accepting it.
4. Check remaining errors and warnings by code and physical location. A moved via can relocate an existing finding. Compare both old and new sites. Do not suppress a newly introduced finding just because the total stayed constant.
5. Run project, board, and integrity checks. Read the normal Gerber output and its inspection report for the saved revision. On the reference, 3,499 laser holes and 472 core holes accounted for 3,971 layer-transition vias. Four plated component holes were counted separately. Verify layer pairs, coordinates and tool diameters in any independent CAM readback.

## Report for the current board

Record saved revision, profile, known versus unspecified stack data, required and connected endpoints, complete nets, opens, shorts, endpoint gaps, reference violations, pair checks, length method and spread per group, copper necks, via counts by span, warnings and failed exports. Mark unavailable measurements unverified. Distinguish CAM generation from actual submission to a manufacturer.
