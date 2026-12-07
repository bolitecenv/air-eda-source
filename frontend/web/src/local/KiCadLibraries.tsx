import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';
import { workspaceApi } from '../project/workspaceApi';

type Registry = { version: string; families: Record<string, boolean> };

export function KiCadLibraries({ onInstalled }: { onInstalled?: (family: string, kind: 'footprint' | 'symbol') => void }) {
  const t = useText();
  const [families, setFamilies] = useState<Record<string, boolean> | null>(null);
  const [version, setVersion] = useState('');
  const [selected, setSelected] = useState('Timer');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');

  useEffect(() => {
    const controller = new AbortController();
    workspaceApi<Registry>('/api/v1/local-library/registry', { signal: controller.signal })
      .then(data => { setFamilies(data.families); setVersion(data.version); })
      .catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); });
    return () => controller.abort();
  }, []);

  async function refresh() {
    setBusy('refresh');
    setError('');
    try {
      const data = await workspaceApi<Registry>('/api/v1/local-library/registry', { method: 'POST' });
      setFamilies(data.families);
      setVersion(data.version);
      if (!(selected in data.families)) setSelected(Object.keys(data.families)[0] || '');
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy('');
    }
  }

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
    <h2 id="local-libraries-heading">air-eda-libraries {version}</h2>
    {families && <p>{t('基本部品とDevice系列は取り込み済みです。追加する系列を選んでください。', 'Starter parts and the Device family are installed by default. Choose a family to add.')}</p>}
    {families && <div className="local-library-download">
      <label htmlFor="kicad-family">{t('ライブラリー系列', 'Library family')}</label>
      <select id="kicad-family" value={selected} disabled={Boolean(busy)} onChange={e => setSelected(e.target.value)}>
        {[false, true].map(isFootprint => <optgroup key={String(isFootprint)} label={isFootprint ? t('フットプリント', 'Footprints') : t('シンボル', 'Symbols')}>
          {Object.keys(families).filter(key => key !== 'starter' && key.startsWith('footprints-') === isFootprint).map(key =>
            <option key={key} value={key}>{key.replace(/^footprints-/, '')}{families[key] ? t('（追加済み）', ' (installed)') : ''}</option>
          )}
        </optgroup>)}
      </select>
      <button type="button" disabled={!selected || families[selected] || Boolean(busy)} onClick={() => install(selected)}>
        {families[selected] ? t('追加済み', 'Installed') : busy ? t('ダウンロード中…', 'Downloading…') : t('ダウンロードして追加', 'Download and add')}
      </button>
    </div>}
    <button type="button" disabled={Boolean(busy)} onClick={refresh}>{t('配布カタログを更新', 'Refresh catalog')}</button>
    {error && <p role="alert">{error}</p>}
    <a href="/api/v1/local-library/license" download="KiCad-library-license.txt">{t('出典とライセンス', 'Attribution and licenses')}</a>
  </section>;
}
