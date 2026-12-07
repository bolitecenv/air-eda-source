---
name: air-eda-cpu-module
description: Design an interchangeable CPU daughterboard and its carrier interface in AIR-eda. Use when separate physical boards must share a stable connector, power contract, and peripheral signals across different MCUs.
---

# Interchangeable CPU modules

Start with `ensure_project` and `get_design_rules` for the task's project ID.
Keep separate physical PCBs in separate projects. A schematic module is a
hierarchy boundary within a PCB, not a second physical board. Do not create a
carrier project unless the task includes that board.

## Define the boundary before drawing copper

Keep a versioned interface contract alongside the design evidence. Record:

- Exact CPU ordering code and package, with primary-source pin-map evidence.
- Both mating connector MPNs, pin count, numbering/view convention, mating
  height, CPU-side placement/rotation, board datum, and mechanical keepouts.
- For every contact: stable functional signal name, direction **relative to
  the CPU board**, voltage domain, reset state, required/optional status, and
  the selected CPU pin plus alternate-function/remap requirements.
- Power source, return contacts, voltage/current budget, and whether debug
  power and USB VBUS are allowed to feed the module. State whether insertion
  requires power off; ordinary stacking connectors do not imply hot-swap.
- Which board owns USB protection/termination, I2C pulls, peripheral reset
  pulls, clocks, regulation, and connector shields. Give each function one
  owner and review its physical location, not just its net name.

Use functional names such as `UART_TX` (CPU output) and `SPI_MISO` (CPU input).
Keep PA/PB names in the CPU mapping, so another MCU can implement the same
contract. Matching contact counts alone do not establish compatibility.

For each requested peripheral, identify what crosses the boundary. An Ethernet
connector needs a MAC/PHY/controller architecture; an MCU without the required
hardware cannot drive it through arbitrary GPIO. An external SPI Ethernet
controller on the carrier is one possible contract. Record its throughput and
firmware limitations rather than promising arbitrary MCU interchangeability.
Likewise distinguish a USB device port from a host port with VBUS sourcing.

Resolve simultaneous pin-mux conflicts, boot straps, reserved debug pins, and
reset-time levels before selecting spare GPIO. Do not export a 5 V USB VBUS net
as an ordinary 3.3 V GPIO; define a protected/sensed signal if needed.

## Capture and verify the CPU circuit

Read `skill://air-eda-schematic-capture/SKILL.md` before editing. Search and
inspect each exact library part; family/package similarity is not pin evidence.
Build the MCU, all supply decoupling, clock, boot/reset, local debug access, and
carrier connector. Keep MCU-specific support on the CPU board. A generic
crystal value does not establish load capacitance: record the selected crystal's
CL, ESR and the assumed parasitics, or leave that selection pending.

Batch inspected parts in one `apply_changeset`, arrange, then batch connections
with `connect_nets`. Read back the actual nets and compare **every** connector
contact and MCU endpoint against the contract; check power pins independently.
ERC cannot detect a logically swapped TX/RX pair or a valid but wrong pin mux.
Keep component provenance pending for any unreviewed pin map or land pattern.
After layout touch-ups, re-read all net endpoint sets and repeat after save/load.
The high-level `patch_module_layout` tool merges selected entries and follows
pin-attached labels. Raw ChangeSet layout maps replace whole fields, and explicit
label coordinates can change electrical connectivity; do not interchange them.

## Make routing efficient through placement

Read `skill://air-eda-manual-routing/SKILL.md` before board changes and
`skill://air-eda-diff-pair-routing/SKILL.md` for USB copper.

1. Record the side policy explicitly (for example, carrier connector on back,
   all CPU support parts on front) and verify it again after save/load.
   Fix the connector datum and mating envelope first. Keep the connector's
   opposite-board component envelope clear. Reserve fastener/support space;
   a connector's mating height does not prove enclosure clearance.
2. Place the MCU so the USB pins face their connector contacts; place each
   decoupler against its own supply pin and keep the oscillator loop local.
   Choose layer count/stackup before committing to dense escapes.
3. Read live pads once per placement revision. Inspect a complete all-net
   corridor, compute pad-edge gaps, and solve an adjacent fanout group together.
   Plan the clock, differential pair/reference return, and power loops before
   ordinary GPIO consumes those corridors.
4. Preview complete functional routing units. Save request, baseline, preview,
   apply response, connectivity, and save/reload comparison. Reuse a previously
   accepted corridor only when endpoint geometry and nearby copper still match.
5. Reserve adjacent fine-pitch escapes as a group before routing long links.
   A legal via-to-via gap may still leave no room for a trace between barrels;
   also check `via_diameter + track_width + 2 * min_via_track_clearance`.
   Keep the USB reference corridor clear on its reference layer.
6. Use compact progress reports and bounded region reads during routing; fetch
   the full board only for ID guards, persistence checks, or an intentional audit.
7. Audit route shape separately from connectivity: count bends, sub-0.3 mm
   fragments, non-45-degree segments, length and vias. A fine-grid distance-only
   search can produce hundreds of equal-length stair steps while DRC passes.
   Include incoming heading and bend/reversal costs in search state. Simplifying
   only collinear cells does not remove alternating diagonal/axis staircases.
   For a finishing pass, preserve every pad vertex and functional layer change,
   then test each complete octilinear shortcut against resolved pad rectangles,
   every-layer via barrels and full foreign trace bodies. Preview the complete
   replacement, audit same-net graph/crossings, and compare shape metrics after
   reload. Keep residual fragments and arbitrary angles visible as unfinished
   quality work; do not call a fully connected board fully finished.

For an inner power/ground plane, `stitch_pour_vias(apply=false)` produces a
reviewable candidate; include the zone addition in `extra_operations` when
needed. Require full endpoint connectivity and unchanged pair integrity before
applying the exact operations. An offline autorouter run is a candidate
generator only: retain the live baseline and do not apply a partially connected
scalar net just because some connections improved.

For a dense carrier with fine-pitch module contacts, shared SPI branches and
distributed supply pins, read
`skill://air-eda-cpu-module/references/carrier-routing.md`. It covers congestion
that survives ordinary routing-order changes and complete-net power review.

A multi-net preview must not excuse relocation of an unchanged-progress net's
unrouted warning merely because a different net completed. Inspect net
identities and uncapped connectivity; only genuinely hidden pre-existing
warnings qualify for report-cap promotion. Initial-placement exceptions must
be explicitly authorized and recorded separately from ordinary copper gates.

Do not use branch length, clean geometry, or successful writes as connectivity
proof. Each requested route must include every live endpoint. Follow the
existing preview limits and non-regression gate rather than guessing successive
fanouts. Report unresolved physical paths as `in_progress`.

## Feed observed failures back into AIR-eda

Record the smallest failing MCP request, exact response, baseline revision,
expected behavior, and affected pins/geometry. Decide whether the fix belongs
in this workflow, a reusable resource, an MCP schema/response, or the backend.
Fix correctness in the backend when UI and MCP share the behavior; do not hide
an engine error by weakening constraints or inventing copper in a helper.
Add focused regression coverage for demonstrated code defects, then repeat the
original MCP request. Distinguish a newly built server from an already-running
client session: skills are loaded at startup and require reconnect to refresh.

Finish each work increment with exact project ID, interface revision, evidence
paths, validation status, and outstanding constraints. Read
`skill://air-eda-release-gate/SKILL.md` for a fabrication request; a CPU schematic
or routed prototype is not release evidence for a future carrier.
