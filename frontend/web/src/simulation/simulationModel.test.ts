import { describe, expect, it } from 'vitest';
import { classifyVector, formatSi, parseSi, runnableNetlist, type NetlistResult } from './simulationModel';

const list: NetlistResult = {
  ok: true,
  netlist: '* t\nR_R1 N_A 0 1e3\n.op\n.end\n',
  nodes: [{ node: '0', net: 'GND' }, { node: 'N_A', net: 'A' }],
  elements: [
    { name: 'R_R1', kind: 'resistor', refdes: 'R1', nets: ['A', 'GND'], value: 1e3 },
    { name: 'Q_U2_Q1', kind: 'bjt', refdes: 'U2/Q1', nets: ['A', 'A', 'GND'] },
    { name: 'V_VIN', kind: 'voltage_source', source_id: 'vin', nets: ['A', 'GND'] },
  ],
  models_used: [],
  diagnostics: [],
};

describe('SI text', () => {
  it('parses with schematic meaning (M is mega, m is milli)', () => {
    expect(parseSi('1M')).toBe(1e6);
    expect(parseSi('1m')).toBe(1e-3);
    expect(parseSi('1meg')).toBe(1e6);
    expect(parseSi('4.7u')).toBeCloseTo(4.7e-6, 15);
    expect(parseSi('10k')).toBe(1e4);
    expect(parseSi('3.3V')).toBe(3.3);
    expect(parseSi('-2.5')).toBe(-2.5);
    expect(parseSi('1e-6')).toBe(1e-6);
    expect(parseSi('100nF')).toBeCloseTo(1e-7, 15);
    expect(parseSi('abc')).toBeNull();
    expect(parseSi('')).toBeNull();
  });

  it('formats with engineering prefixes', () => {
    expect(formatSi(0.0123, 'A')).toBe('12.3 mA');
    expect(formatSi(4700, 'Ω')).toBe('4.7 kΩ');
    expect(formatSi(-1.5e-6, 's')).toBe('-1.5 µs');
    expect(formatSi(0, 'V')).toBe('0 V');
    expect(formatSi(5, 'V')).toBe('5 V');
    expect(formatSi(4.82e-19, 'V')).toBe('4.82e-19 V');
    expect(formatSi(-6.515e-16, 'A')).toBe('-6.52e-16 A');
  });
});

describe('vector classification', () => {
  it('maps ngspice names back to nets and parts', () => {
    expect(classifyVector('v(n_a)', list)).toMatchObject({ net: 'A', quantity: 'voltage' });
    expect(classifyVector('n_a', list)).toMatchObject({ net: 'A' });
    expect(classifyVector('i(v_vin)', list)).toMatchObject({ element: 'V_VIN', quantity: 'current' });
    expect(classifyVector('v_vin#branch', list)).toMatchObject({ element: 'V_VIN' });
    expect(classifyVector('@q_u2_q1[ic]', list)).toMatchObject({ label: 'IC(U2/Q1)', element: 'Q_U2_Q1' });
    expect(classifyVector('v(unknown)', list)).toBeNull();
  });

  it('adds savecurrents only for an operating point', () => {
    expect(runnableNetlist(list, { kind: 'operating_point' })).toBe('* t\nR_R1 N_A 0 1e3\n.op\n.options savecurrents\n.end\n');
    expect(runnableNetlist(list, { kind: 'transient', step_s: 1e-6, stop_s: 1e-3, start_s: 0 })).toBe(list.netlist);
  });
});

describe('driven nets', () => {
  it('marks voltages held by a voltage source', async () => {
    const { processResult } = await import('./simulationModel');
    const processed = processResult(
      { header: '', numVariables: 3, variableNames: [], numPoints: 1, dataType: 'real',
        data: [{ name: 'v(n_a)', type: 'voltage', values: [1] }, { name: 'i(v_vin)', type: 'current', values: [-1e-3] }] },
      list,
      { kind: 'operating_point' },
    );
    expect(processed.traces.find((t) => t.net === 'A')?.driven).toBe(true);
    expect(processed.voltages).toEqual({ A: 1, GND: 0 });
  });
});
