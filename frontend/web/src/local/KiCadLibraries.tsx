import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';
import { workspaceApi } from '../project/workspaceApi';

export function KiCadLibraries({ onInstalled }: { onInstalled?: (family: string, kind: 'footprint' | 'symbol') => void }) {
  const t = useText();
  const [families, setFamilies] = useState<Record<string, boolean> | null>(null);
  const [selected, setSelected] = useState('Timer');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');

  useEffect(() => {
    const controller = new AbortController();
    workspaceApi<Record<string, boolean>>('/api/v1/local-library', { signal: controller.signal })
      .then(setFamilies)
      .catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); });
    return () => controller.abort();
  }, []);

  async function install(family: string) {
    setBusy(family);
    setError('');
    try {
      await workspaceApi(`/api/v1/local-library/${encodeURIComponent(family)}`, { method: 'POST' });
      invalidateComponentIndex();
      invalidateFootprintIndex();
      setFamilies(previous => ({ ...previous, [family]: true }));
      onInstalled?.(family.replace(/^footprints-/, ''), family.startsWith('footprints-') ? 'footprint' : 'symbol');
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy('');
    }
  }

  return <section className="local-libraries" aria-labelledby="local-libraries-heading">
    <h2 id="local-libraries-heading">{t('KiCad公式から追加', 'Add from KiCad')}</h2>
    {families && <p>{t('抵抗・コンデンサ・LED・2ピンコネクタはオフラインで使えます。追加ライブラリーは KiCad からダウンロードします。', 'Resistors, capacitors, LEDs and two-pin headers are available offline. Download optional libraries from KiCad below.')}</p>}
    {families && <div className="local-library-download">
      <label htmlFor="kicad-family">{t('KiCad 9.0.0 ライブラリー', 'KiCad 9.0.0 library')}</label>
      <select id="kicad-family" value={selected} disabled={Boolean(busy)} onChange={e => setSelected(e.target.value)}>
        {[false, true].map(isFootprint => <optgroup key={String(isFootprint)} label={isFootprint ? t('フットプリント', 'Footprints') : t('シンボル', 'Symbols')}>
          {Object.keys(families).filter(key => key.startsWith('footprints-') === isFootprint).map(key =>
            <option key={key} value={key}>{key.replace(/^footprints-/, '')}{families[key] ? t('（追加済み）', ' (installed)') : ''}</option>
          )}
        </optgroup>)}
      </select>
      <button type="button" disabled={families[selected] || Boolean(busy)} onClick={() => install(selected)}>
        {families[selected] ? t('追加済み', 'Installed') : busy ? t('ダウンロード中…', 'Downloading…') : t('ダウンロードして追加', 'Download and add')}
      </button>
    </div>}
    {error && <p role="alert">{error}</p>}
    <a href="/api/v1/local-library/license" download="KiCad-library-license.txt">{t('KiCad ライブラリーのライセンス', 'KiCad library license')}</a>
  </section>;
}
