/// Runs the real circuit simulator WebAssembly (in Node) on netlists in
/// exactly the form sim-netlist-rs emits, and checks that result processing
/// maps vectors back to schematic nets and parts. `npm test` builds the engine
/// first (pretest: npm run build:wasm).
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { instantiateCircuitSim, type CircuitSim } from './circuitSimWasm';
import { processResult, resistorCurrents, runnableNetlist, type NetlistResult, type RawResult, type SimAnalysis } from './simulationModel';

const body = `* AIR-eda circuit simulation
* ground net GND = node 0
.model AIR_GENERIC_LED D(Is=1e-19 N=1.8 Rs=2)
.model AIR_GENERIC_NPN NPN(Is=1e-14 Bf=100 Vaf=100 Cje=5e-12 Cjc=3e-12 Tf=0.3e-9)
* D1 /top/c/d1
D_D1 N_LED_A N_LED_K AIR_GENERIC_LED
* Q1 /top/c/q1
Q_Q1 N_LED_K N_BASE 0 AIR_GENERIC_NPN
* R1 /top/c/r1
R_R1 N_CTRL N_BASE 1e3
* R2 /top/c/r2
R_R2 N_VCC N_LED_A 3.3e2
* source vcc
V_VCC N_VCC 0 DC 5e0
* source ctrl
V_CTRL N_CTRL 0 PULSE(0e0 3.3e0 1e-6 1e-8 1e-8 5e-6 1e-5)
`;

function netlist(analysisCard: string): NetlistResult {
  return {
    ok: true,
    netlist: `${body}${analysisCard}\n.end\n`,
    nodes: [
      { node: '0', net: 'GND' },
      { node: 'N_BASE', net: 'BASE' },
      { node: 'N_CTRL', net: 'CTRL' },
      { node: 'N_LED_A', net: 'LED_A' },
      { node: 'N_LED_K', net: 'LED_K' },
      { node: 'N_VCC', net: 'VCC' },
    ],
    elements: [
      { name: 'D_D1', kind: 'diode', refdes: 'D1', component_path: '/top/c/d1', nets: ['LED_A', 'LED_K'], model: 'air_generic_led' },
      { name: 'Q_Q1', kind: 'bjt', refdes: 'Q1', component_path: '/top/c/q1', nets: ['LED_K', 'BASE', 'GND'], model: 'air_generic_npn' },
      { name: 'R_R1', kind: 'resistor', refdes: 'R1', component_path: '/top/c/r1', nets: ['CTRL', 'BASE'], value: 1e3 },
      { name: 'R_R2', kind: 'resistor', refdes: 'R2', component_path: '/top/c/r2', nets: ['VCC', 'LED_A'], value: 330 },
      { name: 'V_VCC', kind: 'voltage_source', source_id: 'vcc', nets: ['VCC', 'GND'] },
      { name: 'V_CTRL', kind: 'voltage_source', source_id: 'ctrl', nets: ['CTRL', 'GND'] },
    ],
    models_used: ['AIR_GENERIC_LED', 'AIR_GENERIC_NPN'],
    diagnostics: [],
  };
}

let engine: Promise<CircuitSim> | null = null;
async function run(text: string): Promise<RawResult> {
  engine ??= instantiateCircuitSim(readFileSync(new URL('./generated/circuit-sim.wasm', import.meta.url)));
  return (await engine).run(text);
}

/// Value at the sample nearest to x (log-spaced axes land a hair off grid).
const at = (xs: number[], ys: number[], x: number) => {
  let best = 0;
  xs.forEach((value, index) => { if (Math.abs(value - x) < Math.abs(xs[best] - x)) best = index; });
  return ys[best];
};

describe('circuit simulator round trip', () => {
  it('operating point maps node voltages and device currents to the schematic', async () => {
    const analysis: SimAnalysis = { kind: 'operating_point' };
    const list = netlist('.op');
    // At t=0 the pulse source sits at its initial 0 V: transistor off.
    const processed = processResult(await run(runnableNetlist(list, analysis)), list, analysis);
    expect(processed.voltages.VCC).toBeCloseTo(5, 6);
    expect(processed.voltages.GND).toBe(0);
    expect(processed.voltages.CTRL).toBeCloseTo(0, 6);
    expect(processed.voltages.LED_K).toBeGreaterThan(2.5);
    const ic = processed.currents.find((c) => c.refdes === 'Q1' && c.quantity.startsWith('IC'));
    expect(ic, JSON.stringify(processed.currents)).toBeTruthy();
    expect(Math.abs(ic!.value)).toBeLessThan(1e-6);
  }, 60_000);

  it('DC sweep of the control voltage turns the LED on', async () => {
    const analysis: SimAnalysis = { kind: 'dc_sweep', source_id: 'ctrl', start: 0, stop: 3.3, step: 0.1 };
    const list = netlist('.dc V_CTRL 0e0 3.3e0 1e-1');
    const processed = processResult(await run(list.netlist), list, analysis);
    expect(processed.x?.values.length).toBe(34);
    const ledK = processed.traces.find((t) => t.net === 'LED_K')!;
    const ledA = processed.traces.find((t) => t.net === 'LED_A')!;
    const last = ledK.values.length - 1;
    expect(ledK.values[0]).toBeGreaterThan(2.5);
    expect(ledK.values[last]).toBeLessThan(0.3);
    const currents = resistorCurrents(list, { VCC: 5, LED_A: ledA.values[last] });
    expect(currents[0].current).toBeGreaterThan(7e-3);
    expect(currents[0].current).toBeLessThan(11e-3);
  }, 60_000);

  it('transient follows the pulse', async () => {
    const analysis: SimAnalysis = { kind: 'transient', step_s: 1e-8, stop_s: 2e-5, start_s: 0 };
    const list = netlist('.tran 1e-8 2e-5');
    const processed = processResult(await run(list.netlist), list, analysis);
    const time = processed.x!.values;
    const ledK = processed.traces.find((t) => t.net === 'LED_K')!.values;
    expect(time.at(-1)).toBeCloseTo(2e-5, 9);
    expect(at(time, ledK, 0.5e-6)).toBeGreaterThan(2.5);
    expect(at(time, ledK, 4e-6)).toBeLessThan(0.3);
    expect(at(time, ledK, 9e-6)).toBeGreaterThan(2.5);
    expect(processed.traces.some((t) => t.label === 'I(V_VCC)' || t.element === 'V_VCC')).toBe(true);
  }, 60_000);

  it('AC analysis yields magnitude and phase over a log axis', async () => {
    const rc = `* rc
R_R1 N_IN N_OUT 1e3
C_C1 N_OUT 0 1.59155e-7
V_VIN N_IN 0 DC 0e0 AC 1e0
.ac dec 20 1e1 1e5
.end
`;
    const list: NetlistResult = {
      ok: true, netlist: rc, models_used: [], diagnostics: [],
      nodes: [{ node: '0', net: 'GND' }, { node: 'N_IN', net: 'IN' }, { node: 'N_OUT', net: 'OUT' }],
      elements: [
        { name: 'R_R1', kind: 'resistor', refdes: 'R1', nets: ['IN', 'OUT'], value: 1e3 },
        { name: 'C_C1', kind: 'capacitor', refdes: 'C1', nets: ['OUT', 'GND'], value: 1.59155e-7 },
        { name: 'V_VIN', kind: 'voltage_source', source_id: 'vin', nets: ['IN', 'GND'] },
      ],
    };
    const analysis: SimAnalysis = { kind: 'ac', points_per_decade: 20, start_hz: 10, stop_hz: 1e5 };
    const processed = processResult(await run(rc), list, analysis);
    expect(processed.x?.log).toBe(true);
    const freq = processed.x!.values;
    const db = processed.traces.find((t) => t.net === 'OUT' && t.quantity === 'voltage')!.values;
    const phase = processed.traces.find((t) => t.net === 'OUT' && t.quantity === 'phase')!.values;
    // fc = 1 kHz: -3 dB and -45°.
    expect(at(freq, db, 1000)).toBeCloseTo(-3.01, 1);
    expect(at(freq, phase, 1000)).toBeCloseTo(-45, 0);
  }, 60_000);
});
