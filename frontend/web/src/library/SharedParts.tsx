import { useErrorText } from '../common/language';
import { useText } from '../common/language';
import { useLabel } from '../common/labels';
import { useEffect, useState } from 'react';
import { cloudCall, type ProjectTeam } from '../local/cloudWorkspace';
import { workspaceApi, jsonRequest, type ProjectSummary } from '../project/workspaceApi';
import { LibraryGeometry } from './LibraryGeometry';
import { review, type Definition, type Item, type Review } from './managedCatalog';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';

type Bundle = { component: Definition; footprint: Definition; source: string; license: string };
type Entry = {
  entry: string;
  version: number;
  name: string;
  publisher: string;
  team_id: string | null;
  source_id: string;
  mine: boolean;
};
const base = '/api/v1/workspace/parts';
const teams = (pc: boolean) =>
  pc ? cloudCall<ProjectTeam[]>('teams') : workspaceApi<ProjectTeam[]>('/api/v1/workspace/project-teams');
const list = (pc: boolean, team?: string) =>
  pc
    ? cloudCall<Entry[]>('part-list', team)
    : workspaceApi<Entry[]>(base + (team ? '?' + new URLSearchParams({ team_id: team }) : ''));
const load = (pc: boolean, row: Entry) =>
  pc
    ? cloudCall<Bundle>('part-detail', { entry: row.entry, version: row.version })
    : workspaceApi<Bundle>(base + '/' + row.entry + '/' + row.version);
const write = (pc: boolean, publish: boolean, body: Record<string, unknown>) =>
  pc
    ? cloudCall<{ version: number }>(publish ? 'part-publish' : 'part-save', body)
    : workspaceApi<{ version: number }>(base + (publish ? '/publish' : ''), jsonRequest('POST', body));
const reason = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function SharePart({
  pc,
  component,
  footprint,
}: {
  pc: boolean;
  component: Definition;
  footprint: Definition;
}) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const [open, setOpen] = useState(false);
  const [choices, setChoices] = useState<ProjectTeam[]>([]);
  const [target, setTarget] = useState('');
  const [source, setSource] = useState(
    [
      ...new Set(
        [component, footprint].map((p) => p.attribution?.original || p.attribution?.source).filter(Boolean),
      ),
    ].join('\n'),
  );
  const [license, setLicense] = useState(
    [...new Set([component, footprint].map((p) => p.attribution?.license).filter(Boolean))].join('\n'),
  );
  const [expected, setExpected] = useState<number>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  useEffect(() => {
    if (!open) return;
    let active = true;
    teams(pc)
      .then((items) => {
        if (active) setChoices(items.filter((t) => t.role !== 'viewer'));
      })
      .catch((e) => {
        if (active) setError(reason(e));
      });
    return () => {
      active = false;
    };
  }, [pc, open]);
  useEffect(() => {
    setExpected(undefined);
    if (!target || !open) return;
    let active = true;
    list(pc, target === 'public' ? undefined : target)
      .then((items) => {
        if (active)
          setExpected(
            items.find((r) => r.source_id === component.id && (target !== 'public' || r.mine))?.version || 0,
          );
      })
      .catch((e) => {
        if (active) setError(reason(e));
      });
    return () => {
      active = false;
    };
  }, [pc, open, target, component.id]);
  async function submit() {
    if (expected === undefined || busy) return;
    setBusy(true);
    setError('');
    try {
      const bundle = { component, footprint, source, license };
      const pub = target === 'public';
      const saved = await write(
        pc,
        pub,
        pub ? { publisher: 'personal', expected, bundle } : { team_id: target, expected, bundle },
      );
      setNotice((pub ? labelText('uiPublishedUnderYourName') : labelText('uiAddedToTheTeam')) + ' · v' + saved.version);
      setOpen(false);
      setTarget('');
    } catch (e) {
      setError(reason(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="lm-sharing">
      {!open ? (
        <button
          onClick={() => {
            setOpen(true);
            setError('');
            setNotice('');
          }}
        >
          {labelText('shareThisPart')}
        </button>
      ) : (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <label>
            {labelText('destination')}
            <select
              required
              disabled={busy}
              value={target}
              onChange={(e) => {
                setTarget(e.target.value);
                setExpected(undefined);
              }}
            >
              <option value="">{labelText('selectAnOption')}</option>
              {choices.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}{labelText('teamOnly')}
                </option>
              ))}
              <option value="public">{labelText('publicLibraryPersonalAccount')}</option>
            </select>
          </label>
          <label>
            {labelText('sourceAndAuthor')}
            <textarea
              required={target === 'public'}
              value={source}
              onChange={(e) => setSource(e.target.value)}
            />
          </label>
          <label>
            {labelText('licenseAndTerms')}
            <input
              required={target === 'public'}
              value={license}
              onChange={(e) => setLicense(e.target.value)}
            />
          </label>
          {target === 'public' && (
            <p>{labelText('publishTheSymbolAndFootprint')}</p>
          )}
          <button
            disabled={
              busy || expected === undefined || (target === 'public' && (!source.trim() || !license.trim()))
            }
          >
            {target === 'public' ? labelText('uiPublishUnderMyName') : labelText('uiAddToTeam')}
            {expected !== undefined ? ' · v' + (expected + 1) : ''}
          </button>
          <button type="button" disabled={busy} onClick={() => setOpen(false)}>
            {labelText('cancel')}
          </button>
        </form>
      )}
      {notice && <p role="status">{notice}</p>}
      {error && <p role="alert">{describeError(error)}</p>}
    </section>
  );
}

export function SharedParts({ pc, publicCatalog }: { pc: boolean; publicCatalog: boolean }) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const [choices, setChoices] = useState<ProjectTeam[]>([]);
  const [team, setTeam] = useState('');
  const [query, setQuery] = useState('');
  const [rows, setRows] = useState<Entry[]>([]);
  const [selected, setSelected] = useState('');
  const [error, setError] = useState('');
  useEffect(() => {
    if (publicCatalog) return;
    let active = true;
    teams(pc)
      .then((items) => {
        if (active) {
          setChoices(items);
          setTeam(items[0]?.id || '');
        }
      })
      .catch((e) => {
        if (active) setError(reason(e));
      });
    return () => {
      active = false;
    };
  }, [pc, publicCatalog]);
  useEffect(() => {
    let active = true;
    setRows([]);
    setSelected('');
    setError('');
    if (publicCatalog || team)
      list(pc, publicCatalog ? undefined : team)
        .then((items) => {
          if (active) setRows(items);
        })
        .catch((e) => {
          if (active) setError(reason(e));
        });
    return () => {
      active = false;
    };
  }, [pc, publicCatalog, team]);
  const visible = rows.filter((r) =>
    (r.name + ' ' + r.publisher + ' ' + r.source_id).toLowerCase().includes(query.toLowerCase()),
  );
  const current = visible.find((r) => r.entry === selected) || visible[0];
  return (
    <section aria-label={labelText('sharedParts')} className="lm-sharing">
      {!publicCatalog && (
        <label>
          {labelText('libraryTeam')}
          <select value={team} onChange={(e) => setTeam(e.target.value)}>
            {choices.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        </label>
      )}
      <label>
        {labelText('searchSharedParts')}
        <input type="search" value={query} onChange={(e) => setQuery(e.target.value)} />
      </label>
      {error && <p role="alert">{describeError(error)}</p>}
      <div className="lm-shared-results">
        <ul>
          {visible.map((r) => (
            <li key={r.entry}>
              <button aria-pressed={r === current} onClick={() => setSelected(r.entry)}>
                {r.name} · {r.publisher} · v{r.version}
              </button>
            </li>
          ))}
        </ul>
        {current ? (
          <SharedDetail
            key={current.entry + '/' + current.version}
            pc={pc}
            row={current}
            publicCatalog={publicCatalog}
            owner={choices.some((t) => t.id === team && t.role === 'owner')}
          />
        ) : (
          <p>{labelText('noMatchingParts')}</p>
        )}
      </div>
    </section>
  );
}

function SharedDetail({
  pc,
  row,
  publicCatalog,
  owner,
}: {
  pc: boolean;
  row: Entry;
  publicCatalog: boolean;
  owner: boolean;
}) {
  const t = useText();
  const labelText = useLabel();
  const describeError = useErrorText();
  const [bundle, setBundle] = useState<Bundle>();
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [project, setProject] = useState('');
  const [current, setCurrent] = useState<number>();
  const [install, setInstall] = useState<{ items: Item[]; review: Review }>();
  const [publicVersion, setPublicVersion] = useState<number>();
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let active = true;
    load(pc, row)
      .then((b) => {
        if (active) setBundle(b);
      })
      .catch((e) => {
        if (active) setError(reason(e));
      });
    if (!pc)
      workspaceApi<ProjectSummary[]>('/api/v1/projects')
        .then((items) => {
          if (active)
            setProjects(
              items.filter(
                (p) =>
                  p.can_edit && (publicCatalog || (p.team_id === row.team_id && p.visibility === 'private')),
              ),
            );
        })
        .catch((e) => {
          if (active) setError(reason(e));
        });
    return () => {
      active = false;
    };
  }, [pc, row, publicCatalog]);
  useEffect(() => {
    let active = true;
    if (project)
      workspaceApi<{ library: { components: Record<string, Definition> } }>(
        `/api/v1/projects/${encodeURIComponent(project)}`,
      )
        .then((p) => {
          if (active) setCurrent(p.library.components?.['shared_' + row.entry]?.shared_library?.version || 0);
        })
        .catch((e) => {
          if (active) setError(reason(e));
        });
    return () => {
      active = false;
    };
  }, [project, row.entry]);
  async function act(fn: () => Promise<void>) {
    setBusy(true);
    setError('');
    setNotice('');
    try {
      await fn();
    } catch (e) {
      setError(reason(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section aria-label={labelText('sharedPartDetails')}>
      {bundle && (
        <>
          <h3>{row.name}</h3>
          <p>
            {row.publisher} · v{row.version}
          </p>
          <LibraryGeometry symbol={bundle.component} fp={bundle.footprint} hosted={!pc} />
          <p>{labelText('captionSource')} {bundle.source}</p>
          <p>{labelText('captionLicense')} {bundle.license}</p>
          {pc &&
            (install ? (
              <div aria-label={labelText('importDetails')}>
                {install.review.items.map((i) => (
                  <p key={i.kind + i.id}>
                    {i.kind === 'symbol' ? 'シンボル' : 'フットプリント'} ·{' '}
                    {i.status === 'new' ? labelText('uiNew') : i.status === 'same' ? labelText('uiSameVersion') : labelText('uiModified')}{' '}
                    {i.fields.join('、')}
                  </p>
                ))}
                <button
                  disabled={busy}
                  onClick={() =>
                    act(async () => {
                      await review(install.items, 'server', install.review.revision);
                      invalidateComponentIndex();
                      invalidateFootprintIndex();
                      setInstall(undefined);
                      setNotice(t(`このPCに v${row.version} を取り込みました。`, `Imported v${row.version} to this computer.`));
                    })
                  }
                >
                  {labelText('confirmAndImport')}
                </button>
                <button disabled={busy} onClick={() => setInstall(undefined)}>
                  {labelText('cancel')}
                </button>
              </div>
            ) : (
              <button
                disabled={busy}
                onClick={() =>
                  act(async () => {
                    const b = await cloudCall<Bundle>('part-detail', {
                      entry: row.entry,
                      version: row.version,
                      portable: true,
                    });
                    const items: Item[] = [
                      { kind: 'symbol', id: b.component.id, record: b.component },
                      { kind: 'footprint', id: b.footprint.ref, record: b.footprint },
                    ];
                    setInstall({ items, review: await review(items, 'server') });
                  })
                }
              >
                {labelText('confirmImportToThisComputer')}
              </button>
            ))}
          {!pc && (
            <>
              <label>
                {labelText('destinationProject')}
                <select
                  value={project}
                  disabled={busy}
                  onChange={(e) => {
                    setCurrent(undefined);
                    setProject(e.target.value);
                    setNotice('');
                  }}
                >
                  <option value="">{labelText('selectAProject')}</option>
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              </label>
              <button
                disabled={busy || current === undefined || current === row.version}
                onClick={() =>
                  act(async () => {
                    await workspaceApi(
                      `/api/v1/projects/${encodeURIComponent(project)}/library/adopt`,
                      jsonRequest('POST', { entry: row.entry, version: row.version, expected: current }),
                    );
                    setCurrent(row.version);
                    setNotice(t(`プロジェクトに v${row.version} を採用しました。`, `This project now uses v${row.version}.`));
                  })
                }
              >
                {current === row.version
                  ? labelText('uiInUseV') + current
                  : current
                    ? labelText('uiUpdateVersionV') + current + ' → v' + row.version
                    : labelText('uiUseThisVersion')}
              </button>
            </>
          )}
          {!publicCatalog &&
            owner &&
            (publicVersion === undefined ? (
              <button
                disabled={busy}
                onClick={() =>
                  act(async () => {
                    const items = await list(pc);
                    setPublicVersion(
                      items.find((p) => p.team_id === row.team_id && p.source_id === row.source_id)
                        ?.version || 0,
                    );
                  })
                }
              >
                {labelText('contributeToThePublicLibrary')}
              </button>
            ) : (
              <div>
                <p>
                  {row.publisher} {labelText('partV')}{row.version} {labelText('willBePublishedToAll')}
                </p>
                <button
                  disabled={busy}
                  onClick={() =>
                    act(async () => {
                      const saved = await write(pc, true, {
                        publisher: 'team',
                        entry: row.entry,
                        version: row.version,
                        expected: publicVersion,
                      });
                      setPublicVersion(undefined);
                      setNotice(labelText('uiPublishedAsTeamV') + saved.version);
                    })
                  }
                >
                  {labelText('publishAsTeam')}
                </button>
                <button disabled={busy} onClick={() => setPublicVersion(undefined)}>
                  {labelText('cancel')}
                </button>
              </div>
            ))}
        </>
      )}
      {error && <p role="alert">{describeError(error)}</p>}
      {notice && <p role="status">{notice}</p>}
    </section>
  );
}
