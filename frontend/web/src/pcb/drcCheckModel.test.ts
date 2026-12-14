import { describe, expect, it } from 'vitest';
import { drcCodeMeta, formatDrcIssueRow, groupDrcIssues, drcReviewCounts } from './drcCheckModel';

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

describe('via-in-pad process review', () => {
  const stack = { kind:'micro', filling:true, capping:true, start_layer:'front_copper', end_layer:'in1_copper' };
  const site = (id:string, relation='contained', drill=0.075) => ({
    code:'DFM_VIA_IN_PAD_PROCESS', severity:'warning' as const, message:'Via in pad', location:{via_id:id},
    detail:{collision:{other:{pad:'U1.1',net_name:'VDD'}},requirements:[{
      field:'via_in_pad_process', actual_value:relation,
      required_value:JSON.stringify({drill_mm:drill,land_mm:0.225,stack}),
    }]},
  });

  it('counts equivalent sites once and retains all location objects for navigation', () => {
    const cases = Array.from({length:1337},(_,i) => site('v'+i));
    const groups = groupDrcIssues([...cases,site('edge','partial')]);
    expect(groups).toHaveLength(2);
    expect(groups[0].issues[1336]).toBe(cases[1336]);
    expect(groups[0].label).toContain('銅充填');
    expect(groups[1].label).toContain('部分重複');
    expect(drcReviewCounts(groups).warnings).toBe(2);
  });

  it('separates drill sizes, unqualified sites and recorded qualifications', () => {
    const approved = { ...site('d'),severity:'info' as const };
    approved.detail.requirements.push({field:'dfm_process_approval',actual_value:'test',required_value:'site'});
    const groups = groupDrcIssues([site('a'),site('b','contained',0.1),site('c','net'),site('e','net'),approved],'en');
    expect(drcReviewCounts(groups)).toEqual({warnings:4,info:1,errors:0});
    expect(groups.some(g=>g.label.includes('Qualified'))).toBe(true);
  });
});

it('shows the neck probe limit as a threshold, never as measured copper width', () => {
  const issue = {
    code: 'DFM_POUR_NECK', severity: 'warning' as const, message: 'Probe 0.0800 mm',
    location: {net_name: 'GND'}, detail: {requirements: [
      {field: 'layer', required_value: 'in1_copper'},
      {field: 'copper_neck_minimum_mm', required_value: '0.08'},
      {field: 'separated_anchor_groups', required_value: 'connected', actual_value: '[["v1"],["v2"]]'},
    ]},
  };
  expect(formatDrcIssueRow(issue)).toEqual({target:'GND', sub:'In1.Cu', metric:'0.08 mm未満 · 2群'});
  expect(formatDrcIssueRow(issue, 'en').metric).toBe('< 0.08 mm · 2 groups');
});
