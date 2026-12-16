import { useErrorText } from '../common/language';
import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useText } from '../common/language';
import { workspaceApi, jsonRequest } from './workspaceApi';
import './project-settings.css';

export type ProjectInfo = {
  description: string;
  product_number: string;
  revision: string;
  stage: string;
  author: string;
  organization: string;
  tags: string[];
  thumbnail: string;
  archived: boolean;
};
export type Identity = { id: string; name: string; info: ProjectInfo; version: string };
export type EditMode = 'name' | 'settings' | 'duplicate' | 'archive';
type Changes = { layer: string; before: string; after: string }[];
const url = (id: string) => '/api/v1/projects/' + encodeURIComponent(id) + '/info';
const read = (id: string) => workspaceApi<Identity>(url(id));
async function save(t: ReturnType<typeof useText>, base: Identity, name: string, info: Partial<ProjectInfo>, duplicate = false) {
  const payload = { expected_version: base.version, name: name.trim(), info, duplicate };
  const write = <T,>(extra: object) => workspaceApi<T>(url(base.id), jsonRequest('PUT', { ...payload, ...extra }));
  const { legend_changes } = await write<{ legend_changes: Changes }>({ preview: true });
  if (
    legend_changes.length &&
    !window.confirm(
      t('ui.pcb_text_will_change_run_drc_after') + '\n\n' +
        legend_changes.map((l) => l.layer + '  ' + l.before + ' → ' + l.after).join('\n'),
    )
  )
    return;
  return write<Identity>({ accept_legend_changes: !!legend_changes.length });
}
export function ProjectName({ id, name, onSaved }: { id: string; name: string; onSaved: (r: Identity) => void }) {
  const describeError = useErrorText();
  const t = useText();
  const [base, set] = useState<Identity>(),
    [busy, wait] = useState(false),
    [error, fail] = useState('');
  async function act(next?: string) {
    if (busy) return;
    wait(true);
    fail('');
    try {
      if (base && next !== undefined) {
        const r = await save(t, base, next, {});
        if (r) {
          set(undefined);
          onSaved(r);
        }
      } else set(await read(id));
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  return (
    <div className="pi-title">
      {base ? (
        <form
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === 'Escape' && !busy) {
              set(undefined);
              fail('');
            }
          }}
          onSubmit={(e) => {
            e.preventDefault();
            void act(String(new FormData(e.currentTarget).get('name')));
          }}
        >
          <input
            name="name"
            aria-label={t('ui.project_name')}
            required
            maxLength={120}
            autoFocus
            onFocus={(e) => e.target.select()}
            defaultValue={base.name}
          />
          <button disabled={busy} title={t('ui.save')}>
            ✓
          </button>
          <button
            type="button"
            disabled={busy}
            title={t('ui.cancel')}
            onClick={() => {
              set(undefined);
              fail('');
            }}
          >
            ×
          </button>
        </form>
      ) : (
        <>
          <h1 title={name}>{name}</h1>
          <button
            title={t('ui.rename')}
            aria-label={t('ui.rename')}
            disabled={busy}
            onClick={() => void act()}
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" width="16">
              <path d="M4 16 17 3 21 7 8 20 3 21Z M14 6l4 4" />
            </svg>
          </button>
        </>
      )}
      {error && <small role="alert">{describeError(error)}</small>}
    </div>
  );
}

function thumbnail(t: ReturnType<typeof useText>, source: CanvasImageSource, width: number, height: number) {
  const canvas = document.createElement('canvas'),
    scale = Math.min(1, 600 / width, 400 / height);
  canvas.width = Math.max(1, Math.round(width * scale));
  canvas.height = Math.max(1, Math.round(height * scale));
  const ctx = canvas.getContext('2d')!;
  ctx.drawImage(source, 0, 0, canvas.width, canvas.height);
  const value = canvas.toDataURL('image/webp', 0.86);
  if (value.length > 350000) throw Error(t('ui.the_image_is_too_large'));
  return value;
}
export function ProjectSettings({
  id,
  mode = 'settings',
  onClose,
  onSaved,
}: {
  id: string;
  mode?: EditMode;
  onClose: () => void;
  onSaved: (r: Identity) => void;
}) {
  const describeError = useErrorText();
  const t = useText(),
    ref = useRef<HTMLDialogElement>(null);
  const [base, set] = useState<Identity>(),
    [busy, wait] = useState(false),
    [error, fail] = useState(''),
    [image, picture] = useState('');
  const copy = mode === 'duplicate',
    archive = mode === 'archive',
    full = mode === 'settings';
  const action = copy
    ? t('ui.duplicate')
    : archive
      ? base?.info.archived
        ? t('ui.restore')
        : t('ui.archive')
      : t('ui.save');
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    let ignore = false;
    read(id)
      .then((r) => {
        if (!ignore) {
          set(r);
          picture(r.info.thumbnail);
        }
      })
      .catch((e) => {
        if (!ignore) fail(e.message);
      });
    return () => {
      ignore = true;
      dialog.close();
    };
  }, [id]);
  async function submit(form: HTMLFormElement) {
    if (!base || busy) return;
    const data = new FormData(form),
      v = (key: string) => String(data.get(key) ?? '').trim();
    wait(true);
    fail('');
    try {
      const info = archive
        ? { archived: !base.info.archived }
        : full
          ? {
              product_number: v('product_number'),
              revision: v('revision'),
              description: v('description'),
              author: v('author'),
              organization: v('organization'),
              stage: v('stage'),
              thumbnail: image,
              tags: [
                ...new Set(
                  v('tags')
                    .split(/[,、，]/)
                    .map((i) => i.trim())
                    .filter(Boolean),
                ),
              ],
            }
          : {};
      const r = await save(t, base, archive ? base.name : v('name'), info, copy);
      if (r) onSaved(r);
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  async function upload(f?: File) {
    if (!f) return;
    wait(true);
    fail('');
    try {
      if (!['image/png', 'image/jpeg', 'image/webp'].includes(f.type) || f.size > 12 * 1024 * 1024)
        throw Error('PNG / JPEG / WebP · 12 MiB max');
      const bitmap = await createImageBitmap(f);
      try {
        picture(thumbnail(t, bitmap, bitmap.width, bitmap.height));
      } finally {
        bitmap.close();
      }
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  const stage = document.querySelector('canvas[data-pcb-thumbnail]');
  return createPortal(
    <dialog
      className="pi-editor project-light"
      ref={ref}
      aria-labelledby="pi-title"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onClose();
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void submit(e.currentTarget);
        }}
      >
        <header>
          <h2 id="pi-title">
            {full
              ? t('ui.project_settings')
              : archive
                ? action
                : copy
                  ? t('ui.duplicate_project')
                  : t('ui.rename')}
          </h2>
          <button type="button" aria-label={t('ui.close')} disabled={busy} onClick={onClose}>
            ×
          </button>
        </header>
        {base && (
          <fieldset disabled={busy}>
            {archive ? (
              <p className="pi-wide">
                {base.name}{' '}
                {base.info.archived
                  ? t('ui.will_return_to_your_list')
                  : t('ui.will_be_archived_all_data_is_retained')}
              </p>
            ) : (
              <label className="pi-wide">
                {t('ui.project_name')}
                <input
                  name="name"
                  required
                  autoFocus
                  maxLength={120}
                  defaultValue={copy ? base.name.slice(0, 112) + ' (copy)' : base.name}
                />
              </label>
            )}
            {full && (
              <>
                <label className="pi-wide">
                  {t('ui.description')}
                  <textarea name="description" rows={3} maxLength={4000} defaultValue={base.info.description} />
                </label>
                {(['product_number', 'revision', 'author', 'organization'] as const).map((k, i) => (
                  <label key={k}>
                    {
                      [
                        t('ui.product_number'),
                        t('ui.revision'),
                        t('ui.author'),
                        t('ui.organization'),
                      ][i]
                    }
                    <input name={k} maxLength={120} defaultValue={base.info[k]} />
                  </label>
                ))}
                <label>
                  {t('ui.development_stage')}
                  <select name="stage" defaultValue={base.info.stage}>
                    {['', 'Prototype', 'EVT', 'DVT', 'PVT', 'MP', 'EOL'].map((value) => (
                      <option value={value} key={value}>
                        {value || t('ui.not_set')}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t('ui.tags')}
                  <input
                    name="tags"
                    defaultValue={base.info.tags.join(', ')}
                    placeholder={t('ui.comma_separated')}
                  />
                </label>
                <div className="pi-wide pi-thumb">
                  <img
                    alt={t('ui.thumbnail')}
                    src={image || url(id).replace(/info$/, 'thumbnail.svg')}
                  />
                  <div>
                    <strong>{t('ui.thumbnail')}</strong>
                    <div>
                      <label className="pi-upload">
                        {t('ui.choose_image')}
                        <input
                          type="file"
                          accept="image/jpeg,image/png,image/webp"
                          onChange={(e) => void upload(e.target.files?.[0])}
                        />
                      </label>
                      {stage && (
                        <button
                          type="button"
                          onClick={() =>
                            window.dispatchEvent(
                              new CustomEvent('pcb-thumbnail', {
                                detail: (canvas: HTMLCanvasElement) => {
                                  try {
                                    picture(thumbnail(t, canvas, canvas.width, canvas.height));
                                  } catch (e) {
                                    fail(String(e));
                                  }
                                },
                              }),
                            )
                          }
                        >
                          {t('ui.current_3d_view')}
                        </button>
                      )}
                      {image && (
                        <button type="button" onClick={() => picture('')}>
                          {t('ui.reset')}
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              </>
            )}
            <small className="pi-wide">ID　{id}</small>
          </fieldset>
        )}
        {error && <p role="alert">{describeError(error)}</p>}
        <footer>
          <button type="button" disabled={busy} onClick={onClose}>
            {t('ui.cancel')}
          </button>
          <button className="pi-save" disabled={!base || busy}>
            {busy ? '…' : action}
          </button>
        </footer>
      </form>
    </dialog>,
    document.body,
  );
}
