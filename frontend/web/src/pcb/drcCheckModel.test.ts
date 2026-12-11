import { describe, expect, it } from 'vitest';
import { drcCodeMeta, formatDrcIssueRow, groupDrcIssues } from './drcCheckModel';

describe('drcCheckModel', () => {
  it('maps backend DRC/DFM codes to concise Japanese labels', () => {
    expect(drcCodeMeta('DFM_NON_45_SEGMENT').label).toBe('45°以外の配線');
    expect(drcCodeMeta('DFM_SHORT_SEGMENT').label).toBe('短い配線セグメント');
    expect(drcCodeMeta('DFM_OVERLAPPING_TRACE').label).toBe('重複配線セグメント');
    expect(drcCodeMeta('BOARD_COPPER_SHORT').label).toBe('銅箔ショート');
  });

  it('formats verbose trace-ID DFM messages into clean 1-line CAD rows', () => {
    expect(
      formatDrcIssueRow({
        code: 'DFM_NON_45_SEGMENT',
        severity: 'info',
        message: 'Trace ar-MCU_IO2_DIO-112 on front_copper is 3.37 degrees off the nearest 45-degree direction',
        location: { trace_id: 'ar-MCU_IO2_DIO-112', x: 100, y: 200 },
      }),
    ).toEqual({
      target: 'MCU_IO2_DIO',
      sub: 'F.Cu',
      metric: '3.4° ずれ',
    });

    expect(
      formatDrcIssueRow({
        code: 'DFM_NON_45_SEGMENT',
        severity: 'info',
        message: 'Trace stitch-t-GND-12 on back_copper is 22.50 degrees off the nearest 45-degree direction',
      }),
    ).toEqual({
      target: 'GND (stitch)',
      sub: 'B.Cu',
      metric: '22.5° ずれ',
    });

    expect(
      formatDrcIssueRow({
        code: 'DFM_SHORT_SEGMENT',
        severity: 'info',
        message: 'Trace ar-MCU_IO4_DIR-124 on back_copper is 0.2236 mm long; house rule requires >= 0.3 mm',
      }),
    ).toEqual({
      target: 'MCU_IO4_DIR',
      sub: 'B.Cu · 基準 0.3 mm',
      metric: '0.22 mm',
    });

    expect(
      formatDrcIssueRow({
        code: 'DFM_OVERLAPPING_TRACE',
        severity: 'info',
        message: 'Traces ar-Net-(c4-1)-220 and ar-Net-(c4-1)-226 overlap collinearly for 0.2000 mm on front_copper',
      }),
    ).toEqual({
      target: 'Net-(c4-1)',
      sub: 'F.Cu',
      metric: '0.20 mm 重複',
    });

    expect(
      formatDrcIssueRow({
        code: 'BOARD_PART_OVERLAP',
        severity: 'error',
        message: 'Footprints U1 and C2 overlap',
      }),
    ).toEqual({
      target: 'U1 ↔ C2',
      metric: '重なり',
    });
  });

  it('groups by code sorted by highest severity then count', () => {
    const groups = groupDrcIssues([
      { code: 'DFM_NON_45_SEGMENT', severity: 'info', message: 'Trace ar-A-1 on front_copper is 1.0 degrees off' },
      { code: 'DFM_SHORT_SEGMENT', severity: 'info', message: 'Trace ar-A-2 on front_copper is 0.2 mm long; house rule requires >= 0.3 mm' },
      { code: 'DFM_SHORT_SEGMENT', severity: 'info', message: 'Trace ar-B-1 on front_copper is 0.2 mm long; house rule requires >= 0.3 mm' },
      { code: 'BOARD_COPPER_SHORT', severity: 'error', message: 'Copper short 0.05 mm' },
    ]);
    expect(groups.map((g) => g.code)).toEqual([
      'BOARD_COPPER_SHORT',
      'DFM_SHORT_SEGMENT',
      'DFM_NON_45_SEGMENT',
    ]);
  });

  it('localizes DRC labels, descriptions, and compact rows to English', () => {
    const enMeta = drcCodeMeta('DFM_NON_45_SEGMENT', 'en');
    expect(enMeta.label).toBe('Non-45° trace angle');
    expect(enMeta.description).toMatch(/angle other than 0°/);

    expect(
      formatDrcIssueRow(
        {
          code: 'DFM_SHORT_SEGMENT',
          severity: 'info',
          message: 'Trace ar-MCU_IO4_DIR-124 on back_copper is 0.2236 mm long; house rule requires >= 0.3 mm',
        },
        'en',
      ),
    ).toEqual({
      target: 'MCU_IO4_DIR',
      sub: 'B.Cu · min 0.3 mm',
      metric: '0.22 mm',
    });

    expect(
      formatDrcIssueRow(
        { code: 'BOARD_NET_UNROUTED', severity: 'error', message: 'Net VCC' },
        'en',
      ),
    ).toEqual({
      target: 'VCC',
      metric: 'unrouted',
    });
  });
});
