import { describe, expect, it } from 'vitest';
import { labels } from './labels';
import { describeFailure, errorText, isAuthFailure, locales } from './messages';
import { apiError } from './projectTransfer';
import { computeError } from '../pcb/compute/computeError';

describe('localized UI', () => {
  it('has a nonempty label in each locale and no Japanese UI text in English', () => {
    for (const label of Object.values(labels)) {
      expect(Object.keys(label).sort()).toEqual(Object.keys(locales).sort());
      expect(Object.values(label).every((text) => text.trim())).toBe(true);
      expect(label.en).not.toMatch(/[ぁ-んァ-ヿ一-鿿]/);
    }
  });
  it('renders an archive error again in the new locale without changing the API data', async () => {
    const error = 'noncanonical or inconsistent project package (including library lock)';
    const cause = await apiError(new Response(JSON.stringify({ error }), { status: 422 }));
    expect(describeFailure('ja', cause)).toContain('固定情報');
    expect(describeFailure('en', cause)).toContain('library lock');
    expect(cause.message).toBe(error);
  });
  it('distinguishes newer project fields from library damage in every language', () => {
    const fields = 'Unsupported project fields. Update the receiving app or cloud server.';
    const lock = 'Project library lock does not match the bundled definitions.';
    for (const lang of Object.keys(locales) as (keyof typeof locales)[]) {
      expect(errorText(lang, fields)).not.toBe(fields);
      expect(errorText(lang, lock)).not.toBe(lock);
      expect(errorText(lang, fields)).not.toBe(errorText(lang, lock));
    }
  });
  it('keeps status codes on non-JSON responses and preserves unknown diagnostics', async () => {
    const cause = await apiError(new Response('<html>proxy error</html>', { status: 503 }));
    expect(describeFailure('ja', cause)).toContain('HTTP 503');
    expect(describeFailure('en', cause)).toContain('try again');
    expect(errorText('en', 'U2.12 VDD / 1.8 V')).toBe('U2.12 VDD / 1.8 V');
    expect(errorText('ja', 'toString')).toBe('toString');
  });
  it('recognizes auth failures without classifying arbitrary login references as offline', () => {
    expect(isAuthFailure('ログインしてください。')).toBe(true);
    expect(isAuthFailure('ログイン画面の設定')).toBe(false);
    expect(errorText('en', "Error invoking remote method 'cloud': Error: ログインしてください。")).toBe(
      'Sign in to continue.',
    );
  });
  it('translates navigation and compute errors', () => {
    expect(errorText('ja', 'Sheet list changed. Reload before reorganizing.')).toContain('シート一覧');
    expect(describeFailure('en', computeError('timeout'))).toContain('timed out');
  });
});
