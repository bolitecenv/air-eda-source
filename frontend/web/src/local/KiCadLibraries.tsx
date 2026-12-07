import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';
import { workspaceApi } from '../project/workspaceApi';

import { downloadMissingFamilies, registryPath, useRegistryDownload, type Registry } from './registryDownloads';
import { WorkspaceIcon as Icon } from '../project/WorkspaceIcon';

export function KiCadLibraries({ onInstalled }: { onInstalled?: (family: string, kind: 'footprint' | 'symbol') => void }) {
  const t = useText();
  const bulk = useRegistryDownload();
  const [expanded, setExpanded] = useState(false);
  const [families, setFamilies] = useState<Record<string, boolean> | null>(null);
  const [version, setVersion] = useState('');
  const [selected, setSelected] = useState('Timer');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');

  useEffect(() => {
    const controller = new AbortController();
    workspaceApi<Registry>(registryPath, { signal: controller.signal })
      .then(data => {
        if (!controller.signal.aborted) {
          setFamilies(data.families);
          setVersion(data.version);
          setError('');
        }
      })
      .catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); });
    return () => controller.abort();
  }, [bulk.revision]);

  async function refresh() {
    setBusy('refresh');
    setError('');
    try {
      const data = await workspaceApi<Registry>(registryPath, { method: 'POST' });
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
      setExpanded(false);
      onInstalled?.(family.replace(/^footprints-/, ''), family.startsWith('footprints-') ? 'footprint' : 'symbol');
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy('');
    }
  }

  const remaining = families ? Object.values(families).filter(installed => !installed).length : undefined;
  const disabled = Boolean(busy) || bulk.running;
  return <>
    <div className="lm-download-actions">
      {remaining === 0 && !bulk.running ? (
        <span role="status">{t('すべてのシンボル・フットプリント系列を取り込み済みです。', 'All symbol and footprint families are installed.')}</span>
      ) : <button className="home-primary" type="button" disabled={disabled} aria-busy={bulk.running}
        onClick={() => void downloadMissingFamilies()}>
        {t('AIR EDAから一括ダウンロード', 'Download all from AIR EDA')}
        {remaining !== undefined && !bulk.running && <small>{t(`残り${remaining}系列`, `${remaining} remaining`)}</small>}
      </button>}
      <button type="button" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        <Icon name="plus" size={15} /> {t('ライブラリーを追加', 'Add a library')}
      </button>
    </div>
    {bulk.running && <div className="lm-download-progress" role="status">
      <progress aria-label={t('系列の取得状況', 'Family download progress')} max={bulk.total || 1}
        value={bulk.total ? bulk.completed : undefined} />
      {bulk.total === 0 ? t('未取得の系列を確認中…', 'Checking for missing families…') : t(`シンボル・フットプリントを取得中（${bulk.completed} / ${bulk.total}系列）`,
         `Downloading symbols and footprints (${bulk.completed} / ${bulk.total} families)`)}
    </div>}
    {bulk.error && <p role="alert">{t('一括ダウンロードを中断しました。もう一度押すと未取得の系列から再開します。', 'Download interrupted. Click again to resume the remaining families.')} {bulk.error}</p>}
    {error && <p role="alert">{error}</p>}
    {expanded && <section className="local-libraries" aria-labelledby="local-libraries-heading">
    <h2 id="local-libraries-heading">air-eda-libraries {version}</h2>
    {families && <p>{t('基本部品とDevice系列は取り込み済みです。追加する系列を選んでください。', 'Starter parts and the Device family are installed by default. Choose a family to add.')}</p>}
    {families && <div className="local-library-download">
      <label htmlFor="kicad-family">{t('ライブラリー系列', 'Library family')}</label>
      <select id="kicad-family" value={selected} disabled={disabled} onChange={e => setSelected(e.target.value)}>
        {[false, true].map(isFootprint => <optgroup key={String(isFootprint)} label={isFootprint ? t('フットプリント', 'Footprints') : t('シンボル', 'Symbols')}>
          {Object.keys(families).filter(key => key !== 'starter' && key.startsWith('footprints-') === isFootprint).map(key =>
            <option key={key} value={key}>{key.replace(/^footprints-/, '')}{families[key] ? t('（追加済み）', ' (installed)') : ''}</option>
          )}
        </optgroup>)}
      </select>
      <button type="button" disabled={!selected || families[selected] || disabled} onClick={() => install(selected)}>
        {families[selected] ? t('追加済み', 'Installed') : busy ? t('ダウンロード中…', 'Downloading…') : t('ダウンロードして追加', 'Download and add')}
      </button>
    </div>}
    <button type="button" disabled={disabled} onClick={refresh}>{t('配布カタログを更新', 'Refresh catalog')}</button>
    <a href="/api/v1/local-library/license" download="KiCad-library-license.txt">{t('出典とライセンス', 'Attribution and licenses')}</a>
  </section>}</>;
}
