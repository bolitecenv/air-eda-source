import * as THREE from 'three';
import { describe, expect, it } from 'vitest';
import type { FootprintGeometry } from '../footprints';
import type { PcbPart } from '../types';
import { classifyTopMarking, createSolderFilletsGroup, parseElectrolyticLabel } from './pcb3dDetails';

function makePart(overrides: Partial<PcbPart>): PcbPart {
  return {
    id: overrides.id ?? 'p1',
    sourceKey: overrides.sourceKey ?? 's1',
    componentId: overrides.componentId ?? 'c1',
    refdes: overrides.refdes ?? 'R1',
    footprint: overrides.footprint ?? 'Resistor_SMD:R_0603_1608Metric',
    x: overrides.x ?? 100,
    y: overrides.y ?? 100,
    layer: overrides.layer ?? 'front_copper',
    rotation: overrides.rotation ?? 0,
    flipped: overrides.flipped ?? false,
  };
}

describe('pcb3dDetails', () => {
  it('parses electrolytic capacitor values into crisp two-line stamps', () => {
    expect(parseElectrolyticLabel('47uF 16V', 'C1')).toEqual(['47', '16V']);
    expect(parseElectrolyticLabel('47uF/16V', 'C1')).toEqual(['47', '16V']);
    expect(parseElectrolyticLabel('100µF 25 V', 'C2')).toEqual(['100', '25V']);
    expect(parseElectrolyticLabel('220uF', 'C3')).toEqual(['220', '']);
    expect(parseElectrolyticLabel('', 'C4')).toEqual(['C4', '']);
  });

  it('generates merged solder fillets only for populated SMD pads', () => {
    const smdRes: FootprintGeometry = {
      width: 24,
      height: 12,
      bodyX: 4,
      bodyY: 2,
      bodyW: 16,
      bodyH: 8,
      pads: [
        { pin: '1', x: 0, y: 2, w: 8, h: 8 },
        { pin: '2', x: 16, y: 2, w: 8, h: 8 },
      ],
    };
    const pthHeader: FootprintGeometry = {
      width: 30,
      height: 20,
      bodyX: 0,
      bodyY: 0,
      bodyW: 30,
      bodyH: 20,
      pads: [
        { pin: '1', x: 5, y: 5, w: 12, h: 12, platedThrough: true, holeDiameter: 6 },
      ],
    };
    const geometries: Record<string, FootprintGeometry> = {
      'Resistor_SMD:R_0603_1608Metric': smdRes,
      'Connector_PinHeader:PinHeader_1x01': pthHeader,
      'TestPoint:TestPoint_Pad_D1.0mm': smdRes,
      'MountingHole:MountingHole_3.2mm': pthHeader,
    };

    const parts: PcbPart[] = [
      makePart({ id: 'r1', refdes: 'R1', footprint: 'Resistor_SMD:R_0603_1608Metric' }),
      makePart({ id: 'j1', refdes: 'J1', footprint: 'Connector_PinHeader:PinHeader_1x01' }),
      makePart({ id: 'tp1', refdes: 'TP1', footprint: 'TestPoint:TestPoint_Pad_D1.0mm' }),
      makePart({ id: 'h1', refdes: 'H1', footprint: 'MountingHole:MountingHole_3.2mm' }),
    ];

    const mesh = createSolderFilletsGroup(parts, (fp) => geometries[fp] ?? null, 0.1, 1.6);
    expect(mesh).not.toBeNull();
    // Only the 2 SMD pads on R1: 5 quads * 6 verts = 30 verts per pad = 60 verts.
    expect(mesh!.geometry.getAttribute('position').count).toBe(60);
    mesh!.geometry.dispose();
    (mesh!.material as THREE.Material).dispose();
  });

  it('classifies electrolytic capacitors and ICs for top markings', () => {
    const capGeo: FootprintGeometry = {
      width: 60,
      height: 45,
      bodyX: 10,
      bodyY: 2.5,
      bodyW: 40,
      bodyH: 40,
      pads: [
        { pin: '1', x: 0, y: 15, w: 18, h: 15 },
        { pin: '2', x: 42, y: 15, w: 18, h: 15 },
      ],
    };
    const capBox = new THREE.Box3(new THREE.Vector3(-2.1, -2.1, 0), new THREE.Vector3(2.1, 2.1, 5.4));
    expect(
      classifyTopMarking(
        makePart({ refdes: 'C3', footprint: 'Capacitor_SMD:CP_Elec_4x5.4' }),
        capGeo,
        capBox,
        0.1,
      ),
    ).toBe('electrolytic');

    const qfpGeo: FootprintGeometry = {
      width: 90,
      height: 90,
      bodyX: 10,
      bodyY: 10,
      bodyW: 70,
      bodyH: 70,
      pads: Array.from({ length: 16 }, (_, i) => ({
        pin: String(i + 1),
        x: i * 4,
        y: 0,
        w: 3,
        h: 10,
      })),
    };
    const qfpBox = new THREE.Box3(new THREE.Vector3(-4.5, -4.5, 0), new THREE.Vector3(4.5, 4.5, 1.4));
    expect(
      classifyTopMarking(
        makePart({ refdes: 'U1', footprint: 'Package_QFP:LQFP-48_7x7mm_P0.5mm' }),
        qfpGeo,
        qfpBox,
        0.1,
      ),
    ).toBe('ic');

    const resGeo: FootprintGeometry = {
      width: 24,
      height: 12,
      bodyX: 4,
      bodyY: 2,
      bodyW: 16,
      bodyH: 8,
      pads: [
        { pin: '1', x: 0, y: 2, w: 8, h: 8 },
        { pin: '2', x: 16, y: 2, w: 8, h: 8 },
      ],
    };
    const resBox = new THREE.Box3(new THREE.Vector3(-0.8, -0.4, 0), new THREE.Vector3(0.8, 0.4, 0.45));
    expect(classifyTopMarking(makePart({ refdes: 'R10' }), resGeo, resBox, 0.1)).toBeNull();
  });
});
