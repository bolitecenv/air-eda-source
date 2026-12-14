import { describe, expect, it } from 'vitest';
import { blocksDragForInteriorContacts, busRefusal, dragValidationRefusal, snapDragEndpointTarget } from './usePcbRoutingGestures';
import type { LiveBoardPad, NetAnchor } from '../usePcbConnectivityGeometry';
import type { PcbSegment, PcbVia } from '../types';

describe('dragValidationRefusal', () => {
  const basePreview = {
    candidate_id: 'cand-1',
    safe_to_apply: false,
    regression_issue_count: 1,
    new_issue_count: 1,
  };

  it('surfaces spacing refusal code and message when present', () => {
    const msg = dragValidationRefusal({
      preview: {
        ...basePreview,
        regression_issues: [
          { code: 'DFM_TRACE_SPACING', message: 'Trace edge spacing: 0.0500 mm; required >= 0.2000 mm' },
        ],
      },
      traces: [],
    });
    expect(msg).toContain('DFM_TRACE_SPACING');
    expect(msg).toContain('0.0500 mm');
  });

  it('maps short segment and acute corner codes to specific Japanese reasons', () => {
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_SHORT_SEGMENT' }] },
        traces: [],
      }),
    ).toContain('0.3 mm 未満');
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_ACUTE_CORNER' }] },
        traces: [],
      }),
    ).toContain('鋭角');
  });

  it('falls back to generic message when no regression issue details exist', () => {
    expect(dragValidationRefusal({ preview: basePreview, traces: [] })).toBe(
      '接続またはクリアランスを維持できません',
    );
  });

  it('localizes drag validation refusal messages in English', () => {
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_TRACE_SPACING', message: '0.05 mm' }] },
        traces: [],
      }, 'en'),
    ).toBe('Cannot maintain clearance (DFM_TRACE_SPACING: 0.05 mm)');
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_SHORT_SEGMENT' }] },
        traces: [],
      }, 'en'),
    ).toContain('under 0.3 mm');
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_ACUTE_CORNER' }] },
        traces: [],
      }, 'en'),
    ).toContain('acute corner');
    expect(dragValidationRefusal({ preview: basePreview, traces: [] }, 'en')).toBe(
      'Cannot maintain connections or clearance',
    );
  });
});

describe('busRefusal', () => {
  it('localizes bus refusal messages in Japanese and English', () => {
    expect(busRefusal(JSON.stringify({ error: 'no clear route for SDA' }))).toContain('SDA の経路が見つかりません');
    expect(busRefusal(JSON.stringify({ error: 'no clear route for SDA' }), 'en')).toContain('No clear route found for SDA');
    expect(busRefusal(JSON.stringify({ error: 'no room for the via row' }), 'en')).toContain('No room for the via row');
    expect(busRefusal('', 'en')).toBe('No clear route around obstacles.');
  });
});

describe('snapDragEndpointTarget', () => {
  const dragged: PcbSegment = {
    id: 'ar-clean-via-4',
    layer: 'front_copper',
    netName: 'PIN_20_BOOT1',
    width: 1.6,
    x1: 361.75,
    y1: 111.5,
    x2: 341.75,
    y2: 131.5,
  };

  const netAnchors: NetAnchor[] = [
    { key: 'u1:19', netName: 'PIN_19', componentId: 'u1', pinNumber: '19', x: 347.5, y: 158.375, padW: 3.0, padH: 14.75, side: 'front', plated: false },
    { key: 'u1:20', netName: 'PIN_20_BOOT1', componentId: 'u1', pinNumber: '20', x: 342.5, y: 158.375, padW: 3.0, padH: 14.75, side: 'front', plated: false },
    { key: 'u1:21', netName: 'PIN_21', componentId: 'u1', pinNumber: '21', x: 337.5, y: 158.375, padW: 3.0, padH: 14.75, side: 'front', plated: false },
    { key: 'back:1', netName: 'PIN_20_BOOT1', componentId: 'u2', pinNumber: '1', x: 350.0, y: 158.375, padW: 3.0, padH: 6.0, side: 'back', plated: false },
  ];

  it('snaps off-grid pad target U1.20 instead of grid-snapped point and ignores neighboring foreign pads', () => {
    expect(snapDragEndpointTarget({
      trace: dragged,
      endpoint: 'end',
      point: { x: 340.0, y: 160.0 },
      raw: { x: 341.8, y: 158.0 },
      unitsPerPixel: 0.25,
      netAnchors,
      vias: [],
      traces: [dragged],
    })).toEqual({ x: 342.5, y: 158.375 });

    // Over neighboring U1.19 (foreign net): falls back to grid point.
    expect(snapDragEndpointTarget({
      trace: dragged,
      endpoint: 'end',
      point: { x: 345.0, y: 160.0 },
      raw: { x: 347.5, y: 158.375 },
      unitsPerPixel: 0.25,
      netAnchors,
      vias: [],
      traces: [dragged],
    })).toEqual({ x: 345.0, y: 160.0 });

    // Over back-only same-net SMD pad: layer mismatch, falls back to grid point.
    expect(snapDragEndpointTarget({
      trace: dragged,
      endpoint: 'end',
      point: { x: 350.0, y: 160.0 },
      raw: { x: 350.0, y: 158.375 },
      unitsPerPixel: 0.25,
      netAnchors,
      vias: [],
      traces: [dragged],
    })).toEqual({ x: 350.0, y: 160.0 });
  });

  it('snaps to same-net via or another trace endpoint while ignoring own endpoints', () => {
    const vias: PcbVia[] = [
      { id: 'v1', netName: 'PIN_20_BOOT1', x: 342.5, y: 145.5, diameter: 6, drill: 3 },
    ];
    const peer: PcbSegment = {
      id: 'other-trace',
      layer: 'front_copper',
      netName: 'PIN_20_BOOT1',
      width: 1.6,
      x1: 355.0,
      y1: 120.0,
      x2: 343.25,
      y2: 140.25,
    };
    const sameCornerConnected: PcbSegment = {
      id: 'corner-peer',
      layer: 'front_copper',
      netName: 'PIN_20_BOOT1',
      width: 1.6,
      x1: 365.75,
      y1: 111.5,
      x2: 361.75,
      y2: 111.5,
    };

    expect(snapDragEndpointTarget({
      trace: dragged,
      endpoint: 'end',
      point: { x: 340.0, y: 145.0 },
      raw: { x: 341.0, y: 145.0 },
      unitsPerPixel: 0.25,
      netAnchors: [],
      vias,
      traces: [dragged, peer, sameCornerConnected],
    })).toEqual({ x: 342.5, y: 145.5 });

    expect(snapDragEndpointTarget({
      trace: dragged,
      endpoint: 'end',
      point: { x: 345.0, y: 140.0 },
      raw: { x: 343.3, y: 140.1 },
      unitsPerPixel: 0.25,
      netAnchors: [],
      vias: [],
      traces: [dragged, peer, sameCornerConnected],
    })).toEqual({ x: 343.25, y: 140.25 });

    // Near own fixed vertex (361.75, 111.5): does not get stuck on fixed corner.
    expect(snapDragEndpointTarget({
      trace: dragged,
      endpoint: 'end',
      point: { x: 360.0, y: 110.0 },
      raw: { x: 361.7, y: 111.5 },
      unitsPerPixel: 0.25,
      netAnchors: [],
      vias: [],
      traces: [dragged, sameCornerConnected],
    })).toEqual({ x: 360.0, y: 110.0 });
  });

  it('sends a single tapped span to the anchor planner while retaining the group guard', () => {
    const tap = { ...dragged, id: 'branch', x1: 351.75, y1: 121.5, x2: 360, y2: 130 };
    const via = { id: 'v', x: 351.75, y: 121.5, diameter: 3, netName: dragged.netName };
    expect(blocksDragForInteriorContacts({ group: [dragged] }, [dragged, tap], [], [])).toBe(false);
    expect(blocksDragForInteriorContacts({ group: [dragged] }, [dragged], [via], [])).toBe(false);
    expect(blocksDragForInteriorContacts({ group: [dragged, tap] }, [dragged, tap], [via], [])).toBe(true);
  });

  it('lets the span planner pin an interior pad while retaining the group guard', () => {
    const r7Pad: LiveBoardPad = {
      component_id: 'r7',
      pin: '1',
      net: 'PIN_20_BOOT1',
      x: 355.75,
      y: 120.0,
      w: 8.0,
      h: 9.5,
      side: 'front',
      plated: false,
      angle: 0,
      refdes: 'R7',
      component_path: null,
    };
    expect(blocksDragForInteriorContacts({ endpoint: 'end', group: [dragged] }, [dragged], [], [r7Pad])).toBe(false);
    expect(blocksDragForInteriorContacts({ endpoint: undefined, group: [dragged] }, [dragged], [], [r7Pad])).toBe(false);
    expect(blocksDragForInteriorContacts({ group: [dragged, { ...dragged, id: 'other' }] }, [dragged], [], [r7Pad])).toBe(true);
  });
});
