import { useErrorText } from '../common/language';
import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';
import { workspaceApi } from '../project/workspaceApi';

import { downloadMissingFamilies, registryPath, useRegistryDownload, type Registry } from './registryDownloads';
import { WorkspaceIcon as Icon } from '../project/WorkspaceIcon';

type Models3dPack = {
  name: string;
  title: string;
  sha256: string;
  bytes: number;
  model_count: number;
  footprint_count: number;
  installed: boolean;
};

type Models3dRegistry = {
  version: string;
  repository: string;
  cached_models: number;
  total_models: number;
  packs: Models3dPack[];
};

const models3dRegistryPath = '/api/v1/local-library/models3d-registry';

export function KiCadLibraries({ onInstalled }: { onInstalled?: (family: string, kind: 'footprint' | 'symbol') => void }) {
  const describeError = useErrorText();
  const t = useText();
  const bulk = useRegistryDownload();
  const [expanded, setExpanded] = useState(false);
  const [families, setFamilies] = useState<Record<string, boolean> | null>(null);
  const [version, setVersion] = useState('');
  const [selected, setSelected] = useState('Timer');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [models3d, setModels3d] = useState<Models3dRegistry | null>(null);
  const [models3dBusy, setModels3dBusy] = useState('');
  const [models3dError, setModels3dError] = useState('');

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

  useEffect(() => {
    const controller = new AbortController();
    workspaceApi<Models3dRegistry>(models3dRegistryPath, { signal: controller.signal })
      .then(data => {
        if (!controller.signal.aborted) setModels3d(data);
      })
      .catch(() => {
        // Older local API builds without 3D model registry hide this panel gracefully.
      });
    return () => controller.abort();
  }, []);

  async function refreshModels3d() {
    setModels3dBusy('refresh');
    setModels3dError('');
    try {
      const data = await workspaceApi<Models3dRegistry>(models3dRegistryPath, { method: 'POST' });
      setModels3d(data);
    } catch (e) {
      setModels3dError((e as Error).message);
    } finally {
      setModels3dBusy('');
    }
  }

  async function installModels3dPack(packName: string) {
    setModels3dBusy(packName);
    setModels3dError('');
    try {
      const res = await workspaceApi<{ registry: Models3dRegistry }>(
        `${models3dRegistryPath}/packs/${encodeURIComponent(packName)}`,
        { method: 'POST' },
      );
      setModels3d(res.registry);
    } catch (e) {
      setModels3dError((e as Error).message);
    } finally {
      setModels3dBusy('');
    }
  }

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
    {error && <p role="alert">{describeError(error)}</p>}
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
  </section>}
  {models3d && expanded && <section className="local-libraries" aria-labelledby="local-models3d-heading">
    <h2 id="local-models3d-heading">air-eda-3d-models {models3d.version}</h2>
    <p>{t(
      `3D STEPモデルパック（キャッシュ済み ${models3d.cached_models} / ${models3d.total_models} 件）。3D表示時に必要なモデルは自動取得されます。`,
      `3D STEP model packs (${models3d.cached_models} / ${models3d.total_models} cached). Needed models are also fetched automatically when viewing 3D.`,
    )}</p>
    {models3dError && <p role="alert">{models3dError}</p>}
    <div className="local-library-download">
      {models3d.packs.map(pack => (
        <div key={pack.name}>
          <span>{pack.title} ({pack.model_count} {t('モデル', 'models')} · {(pack.bytes / 1024).toFixed(0)} KiB)</span>{' '}
          <button
            type="button"
            disabled={pack.installed || Boolean(models3dBusy)}
            onClick={() => void installModels3dPack(pack.name)}
          >
            {pack.installed
              ? t('導入済み', 'Installed')
              : models3dBusy === pack.name
                ? t('取得中…', 'Downloading…')
                : t('3Dパックを導入', 'Install 3D pack')}
          </button>
        </div>
      ))}
    </div>
    <button type="button" disabled={Boolean(models3dBusy)} onClick={() => void refreshModels3d()}>
      {t('3Dカタログを更新', 'Refresh 3D catalog')}
    </button>
  </section>}</>;
}
