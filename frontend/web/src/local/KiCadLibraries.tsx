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
        <span role="status">{t('ui.all_symbol_and_footprint_families_are_installed')}</span>
      ) : <button className="home-primary" type="button" disabled={disabled} aria-busy={bulk.running}
        onClick={() => void downloadMissingFamilies()}>
        {t('ui.download_all_from_air_eda')}
        {remaining !== undefined && !bulk.running && <small>{t('ui.0_remaining', remaining)}</small>}
      </button>}
      <button type="button" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        <Icon name="plus" size={15} /> {t('ui.add_a_library')}
      </button>
    </div>
    {bulk.running && <div className="lm-download-progress" role="status">
      <progress aria-label={t('ui.family_download_progress')} max={bulk.total || 1}
        value={bulk.total ? bulk.completed : undefined} />
      {bulk.total === 0 ? t('ui.checking_for_missing_families') : t('ui.downloading_symbols_and_footprints_0_1_families', bulk.completed, bulk.total)}
    </div>}
    {bulk.error && <p role="alert">{t('ui.download_interrupted_click_again_to_resume_the')} {bulk.error}</p>}
    {error && <p role="alert">{describeError(error)}</p>}
    {expanded && <section className="local-libraries" aria-labelledby="local-libraries-heading">
    <h2 id="local-libraries-heading">air-eda-libraries {version}</h2>
    {families && <p>{t('ui.starter_parts_and_the_device_family_are')}</p>}
    {families && <div className="local-library-download">
      <label htmlFor="kicad-family">{t('ui.library_family')}</label>
      <select id="kicad-family" value={selected} disabled={disabled} onChange={e => setSelected(e.target.value)}>
        {[false, true].map(isFootprint => <optgroup key={String(isFootprint)} label={isFootprint ? t('ui.footprints') : t('ui.symbols')}>
          {Object.keys(families).filter(key => key !== 'starter' && key.startsWith('footprints-') === isFootprint).map(key =>
            <option key={key} value={key}>{key.replace(/^footprints-/, '')}{families[key] ? t('ui.installed') : ''}</option>
          )}
        </optgroup>)}
      </select>
      <button type="button" disabled={!selected || families[selected] || disabled} onClick={() => install(selected)}>
        {families[selected] ? t('ui.installed_2') : busy ? t('ui.downloading') : t('ui.download_and_add')}
      </button>
    </div>}
    <button type="button" disabled={disabled} onClick={refresh}>{t('ui.refresh_catalog')}</button>
    <a href="/api/v1/local-library/license" download="KiCad-library-license.txt">{t('ui.attribution_and_licenses')}</a>
  </section>}
  {models3d && expanded && <section className="local-libraries" aria-labelledby="local-models3d-heading">
    <h2 id="local-models3d-heading">air-eda-3d-models {models3d.version}</h2>
    <p>{t('ui.3d_step_model_packs_0_1_cached', models3d.cached_models, models3d.total_models)}</p>
    {models3dError && <p role="alert">{models3dError}</p>}
    <div className="local-library-download">
      {models3d.packs.map(pack => (
        <div key={pack.name}>
          <span>{pack.title} ({pack.model_count} {t('ui.models')} · {(pack.bytes / 1024).toFixed(0)} KiB)</span>{' '}
          <button
            type="button"
            disabled={pack.installed || Boolean(models3dBusy)}
            onClick={() => void installModels3dPack(pack.name)}
          >
            {pack.installed
              ? t('ui.installed_3')
              : models3dBusy === pack.name
                ? t('ui.downloading_2')
                : t('ui.install_3d_pack')}
          </button>
        </div>
      ))}
    </div>
    <button type="button" disabled={Boolean(models3dBusy)} onClick={() => void refreshModels3d()}>
      {t('ui.refresh_3d_catalog')}
    </button>
  </section>}</>;
}
