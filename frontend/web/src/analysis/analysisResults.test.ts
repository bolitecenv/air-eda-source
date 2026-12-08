import { afterEach, expect, test, vi } from 'vitest';
import { rememberAnalysisResult, savedAnalysisResult, resultAdapter } from './analysisResults';
afterEach(() => vi.unstubAllGlobals());
test('common selection stores identifiers only, migrates legacy heat and isolates projects', () => {
  const entries = new Map<string, string>();
  vi.stubGlobal('localStorage', { getItem: (key: string) => entries.get(key) ?? null, setItem: (key: string, value: string) => entries.set(key, value), removeItem: (key: string) => entries.delete(key) });
  entries.set('air-eda:thermal-result:A','legacy');
  expect(savedAnalysisResult('A')).toEqual({id:'legacy',extension:'thermal-steady-2d5'});
  const job={id:'new',extension:'emc-radiation-openems',result:{large_field:'never store fields in localStorage'}};
  rememberAnalysisResult('A',job);
  expect(savedAnalysisResult('A')).toEqual({id:'new',extension:'emc-radiation-openems'});
  expect(savedAnalysisResult('B')).toBeNull();
  expect(entries.has('air-eda:thermal-result:A')).toBe(false);
  expect(entries.get('air-eda:analysis-result:A')).not.toContain('large_field');
  rememberAnalysisResult('A',null); expect(savedAnalysisResult('A')).toBeNull();
  expect(resultAdapter('constructor')).toBeUndefined();
});
test('disabled or corrupt storage never blocks viewing', () => {
  vi.stubGlobal('localStorage', { getItem: () => '{bad', setItem: () => { throw new Error('quota'); }, removeItem: () => {} });
  expect(savedAnalysisResult('A')).toBeNull();
  expect(() => rememberAnalysisResult('A',{id:'test',extension:'dc-loss'})).not.toThrow();
});
