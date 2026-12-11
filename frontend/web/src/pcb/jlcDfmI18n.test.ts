import { describe, expect, it } from 'vitest';
import {
  JLCDFM_CATEGORY_IDS,
  JLCDFM_REPORT_NOTES_JA,
  jlcDfmGroups,
  localizeDfmCategory,
  localizeDfmReferenceCheck,
  localizeDfmReportNote,
} from './jlcDfmI18n';

const HAS_JAPANESE = /[\u3040-\u309f\u30a0-\u30ff\u4e00-\u9fff]/;

describe('jlcDfmI18n', () => {
  it('translates all 27 backend JLCDFM category IDs to English without Japanese characters', () => {
    expect(JLCDFM_CATEGORY_IDS).toHaveLength(27);
    for (const id of JLCDFM_CATEGORY_IDS) {
      const translated = localizeDfmCategory({ id, label: '日本語ラベル', note: '日本語説明' }, 'en');
      expect(translated.label).not.toBe('日本語ラベル');
      expect(translated.note).not.toBe('日本語説明');
      expect(HAS_JAPANESE.test(translated.label)).toBe(false);
      expect(HAS_JAPANESE.test(translated.note)).toBe(false);
    }
  });

  it('translates mask_region_clearance reference check and all 9 report notes in English', () => {
    const ref = localizeDfmReferenceCheck(
      { id: 'mask_region_clearance', label: '認識未検証の開口・配線距離', note: '合成・任意図形開口と配線の幾何候補です。' },
      'en',
    );
    expect(HAS_JAPANESE.test(ref.label)).toBe(false);
    expect(HAS_JAPANESE.test(ref.note)).toBe(false);

    expect(JLCDFM_REPORT_NOTES_JA).toHaveLength(9);
    for (const jaNote of JLCDFM_REPORT_NOTES_JA) {
      const enNote = localizeDfmReportNote(jaNote, 'en');
      expect(enNote).not.toBe(jaNote);
      expect(HAS_JAPANESE.test(enNote)).toBe(false);
    }
  });

  it('keeps Japanese strings when language is ja and provides clean English group headers', () => {
    const jaCat = localizeDfmCategory({ id: 'trace_spacing', label: '配線間隔', note: '外層の平行線' }, 'ja');
    expect(jaCat).toEqual({ id: 'trace_spacing', label: '配線間隔', note: '外層の平行線' });

    const enGroups = jlcDfmGroups('en');
    expect(enGroups.every((g) => !HAS_JAPANESE.test(g.label) && !g.sub)).toBe(true);
    const jaGroups = jlcDfmGroups('ja');
    expect(jaGroups.every((g) => HAS_JAPANESE.test(g.label) && Boolean(g.sub))).toBe(true);
  });
});
