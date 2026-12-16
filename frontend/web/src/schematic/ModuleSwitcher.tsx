import { diagnosticMessage, schematicCheckLabel } from '../common/diagnostics';
import { useLabel } from '../common/labels';
import { apiError } from '../common/projectTransfer';
import { useErrorText } from '../common/language';
import { createPortal } from 'react-dom';
import { SheetThumbnail } from './SheetThumbnail';
import {
  moveItem,
  removeFolder,
  type Folder,
  type Navigation,
  type NavigationData,
  type DragItem,
} from './sheetNavigation';
import './sheetNavigator.css';
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { moduleTree, filterTree, type SheetNode } from './moduleTree';
import { useLanguage, useText } from '../common/language';
import { toolbarIcons } from '../common/EditorToolbar';
import type { HierarchySummaryDto } from './types';

type ModuleSwitcherProps = {
  hierarchy: HierarchySummaryDto | null;
  projectId: string;
  project: unknown;
  flush: () => Promise<void>;
  canEditLayout: boolean;
  dock: HTMLDivElement | null;
  activeModuleId: string | null;
  canEditCircuit: boolean;
  busy: boolean;
  onSelectModule: (moduleId: string) => void;
  onRemoveModule: (moduleId: string) => void;
};

/// Where you are in the module hierarchy, as a breadcrumb at the toolbar's
/// left end; it opens the module list to move between sheets.
///
/// The list is `position: fixed` at the trigger's corner because the toolbar
/// scrolls sideways on narrow screens, and a scrolling box clips anything
/// absolutely positioned inside it.
export function ModuleSwitcher(props: ModuleSwitcherProps) {
  const labelText = useLabel();
  const [anchor, setAnchor] = useState<{ left: number; top: number } | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [pin, setPinned] = useState(() => localStorage.getItem('air.sheetNavigator.pinned') === 'true');
  const pinned = pin && !!props.dock;
  const open = anchor !== null;

  useEffect(() => {
    if (!open) return;
    const close = () => setAnchor(null);
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (menuRef.current?.contains(target) || triggerRef.current?.contains(target)) return;
      close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      close();
      triggerRef.current?.focus();
    };
    window.addEventListener('pointerdown', onPointerDown);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('resize', close);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', close);
    };
  }, [open]);

  const describeError = useErrorText();
  const t = useText();
  const language = useLanguage();
  const [query, setQuery] = useState('');
  const [collapsed, setCollapsed] = useState(new Set<string>());
  const roots = useMemo(() => moduleTree(props.hierarchy), [props.hierarchy]);
  const top = roots.find((n) => !n.detached);
  const modules = props.hierarchy?.modules ?? [];
  const activeId = props.activeModuleId ?? top?.module.id;
  const topName = top?.module.name ?? 'Top';
  function findPath(nodes: SheetNode[]): string[] | undefined {
    for (const n of nodes) {
      if (n.module.id === activeId) return n.path;
      const sub = findPath(n.children);
      if (sub) return sub;
    }
  }
  const ancestors = (findPath(roots) ?? [])
    .slice(0, -1)
    .map((id) => modules.find((m) => m.id === id)?.name)
    .join(' / ');
  const activeName = modules.find((m) => m.id === activeId)?.name ?? topName;
  const children = filterTree(top?.children ?? [], query);
  const detached = filterTree(
    roots.filter((n) => n.detached),
    query,
  );
  const search = !!query.trim();

  const [data, setData] = useState<NavigationData>();
  const [mode, setMode] = useState<'folders' | 'tree'>();
  const [suggest, setSuggest] = useState(false);
  const [editing, setEditing] = useState<number>();
  const [name, setName] = useState('');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [refresh, reload] = useState(0);
  const [hover, setHover] = useState<string>();
  const [drag, setDrag] = useState<DragItem>();
  const [drop, setDrop] = useState('');
  const [folded, fold] = useState(new Set<string>());
  const base = '/api/v1/projects/' + encodeURIComponent(props.projectId);
  const url = base + '/schematic/navigation';
  const shown = open || pinned;
  // Keep the revision tied to the exact list under review, even if a peer
  // changes the project while a folder name is being edited.
  const reviewing = editing !== undefined || suggest || !!drag;
  const [loadFailed, setLoadFailed] = useState(false);
  useEffect(() => {
    if (!shown || saving || reviewing) return;
    let live = true;
    const abort = new AbortController();
    async function load() {
      try {
        const r = await fetch(url, { signal: abort.signal });
        if (!r.ok) throw Error(String(r.status));
        const next: NavigationData = await r.json();
        if (live) {
          setLoadFailed(false);
          setData(next);
        }
      } catch {
        if (live) setLoadFailed(true);
      }
    }
    void load();
    return () => {
      live = false;
      abort.abort();
    };
  }, [shown, url, refresh, props.hierarchy, props.project, saving, reviewing]);
  const nav = suggest ? data?.suggestion : data?.navigation;
  const folders = !!nav && (mode ? mode === 'folders' : nav.folders.length > 0);
  const editable = props.canEditLayout && !loadFailed && !saving && !props.busy;
  const movable = editable && folders && !search && !suggest && editing === undefined;
  function resetEdit() {
    setEditing(undefined);
    setName('');
    setSuggest(false);
    setDrag(undefined);
    setDrop('');
  }
  async function save(next: Navigation) {
    if (!editable || !data) return;
    setSaving(true);
    setError('');
    try {
      await props.flush();
      const r = await fetch(url, {
        method: 'PUT',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ expected_revision: data.revision, navigation: next }),
      });
      if (!r.ok) throw await apiError(r);
      const saved: NavigationData = await r.json();
      setData(saved);
      resetEdit();
      setMode('folders');
      fold(new Set());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      resetEdit();
    } finally {
      setSaving(false);
    }
  }
  function dragProps(item: DragItem, target: number, before?: string) {
    const key = JSON.stringify([target, before]);
    return {
      draggable: movable,
      onDragStart: (e: React.DragEvent) => {
        if (!movable) return;
        e.dataTransfer.effectAllowed = 'move';
        e.dataTransfer.setData('text/plain', JSON.stringify(item));
        setDrag(item);
      },
      onDragOver: (e: React.DragEvent) => {
        if (!drag || !movable) return;
        e.preventDefault();
        e.stopPropagation();
        e.dataTransfer.dropEffect = 'move';
        setDrop(key);
      },
      onDrop: (e: React.DragEvent) => {
        if (!drag || !movable || !nav) return;
        e.preventDefault();
        e.stopPropagation();
        const next = moveItem(nav, drag, target, before);
        setDrag(undefined);
        setDrop('');
        if (JSON.stringify(next) !== JSON.stringify(nav)) void save(next);
      },
      onDragEnd: () => {
        setDrag(undefined);
        setDrop('');
      },
      'data-drop': drop === key && !!drag ? 'here' : undefined,
    };
  }
  const lookup = new Map(modules.map((m) => [m.id, m]));
  const preview = lookup.get(hover ?? '') ?? lookup.get(activeId ?? '');
  const check = preview && data?.checks[preview.id];
  function group(folder: Folder, index: number) {
    const free = index === -1;
    const title = free ? t('未分類', 'Unfiled') : folder.name;
    const hidden = !search && folded.has(title);
    const nodes = folder.module_ids.flatMap((id) => {
      const module = lookup.get(id);
      if (!module || id === top?.module.id) return [];
      return [
        {
          module,
          instances: (props.hierarchy?.instances ?? []).filter((i) => i.module_id === id),
          path: [id],
          key: id,
          children: [],
          detached: false,
        },
      ];
    });
    const filtered = title.toLowerCase().includes(query.trim().toLowerCase())
      ? nodes
      : filterTree(nodes, query);
    if (search && !filtered.length) return null;
    return (
      <div className="virtual-folder" key={index}>
        <div className="folder-heading" {...dragProps({ folder: index }, index)} draggable={movable && !free}>
          <button
            type="button"
            className="folder-toggle"
            aria-expanded={!hidden}
            onClick={() => {
              const f = new Set(folded);
              if (hidden) f.delete(title);
              else f.add(title);
              fold(f);
            }}
          >
            <svg
              width="15"
              height="15"
              viewBox="0 0 20 20"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              aria-hidden="true"
            >
              <path d={hidden ? 'M2 5h6l2 2h8v10H2Z' : 'M2 16V4h6l2 2h7v3M2 16l2-7h15l-3 7Z'} />
            </svg>
            <span>{title}</span>
            <small>{filtered.length}</small>
          </button>
          {!free && movable && (
            <button
              className="folder-edit"
              type="button"
              aria-label={t('フォルダを編集', 'Edit folder') + ' ' + title}
              onClick={() => {
                setEditing(index);
                setName(title);
              }}
            >
              •••
            </button>
          )}
        </div>
        {!hidden && <div className="sheet-branch">{filtered.map((n) => row(n, index))}</div>}
      </div>
    );
  }

  function row(n: SheetNode, folderIndex?: number): ReactNode {
    const { module, instances, path, key } = n;
    const root = n === top;
    const current = module.id === activeId;
    const branch = n.children.length > 0;
    const erc = data?.checks[module.id];
    const closed = !search && collapsed.has(key);
    const stale = instances.some((i) => i.expected_interface_version !== module.interface_version);
    const refs = instances.map((i) => i.refdes).join(', ');
    const title = path.map((id) => modules.find((m) => m.id === id)?.name).join(' / ');
    const deletable =
      !root && props.canEditCircuit && !props.hierarchy?.instances.some((i) => i.module_id === module.id);
    return (
      <div key={key} className={root ? 'sheet-root' : 'sheet-node'}>
        <div
          className={'schematic-module-row' + (current ? ' is-current' : '')}
          onMouseEnter={() => {
            if (!drag) setHover(module.id);
          }}
          onFocus={() => setHover(module.id)}
          {...(folderIndex === undefined ? {} : dragProps({ sheet: module.id }, folderIndex, module.id))}
        >
          {branch && !root && !search ? (
            <button
              type="button"
              className="sheet-fold"
              aria-expanded={!closed}
              aria-label={module.name}
              onClick={() => {
                const next = new Set(collapsed);
                if (closed) next.delete(key);
                else next.add(key);
                setCollapsed(next);
              }}
            >
              {closed ? '›' : '⌄'}
            </button>
          ) : null}
          <button
            type="button"
            title={title}
            className="sheet-link"
            aria-current={current ? 'page' : undefined}
            onClick={() => {
              props.onSelectModule(module.id);
              setAnchor(null);
              if (!pinned) triggerRef.current?.focus();
            }}
          >
            {root && (
              <svg viewBox="0 0 24 24" className="editor-toolbar-icon" aria-hidden="true">
                {toolbarIcons.hierarchy}
              </svg>
            )}
            <span>{module.name}</span>
            {stale && (
              <strong title={t('インターフェースの更新が必要', 'Interface update required')}>!</strong>
            )}
            {erc && (erc.errors > 0 || erc.warnings > 0) && (
              <b
                className={erc.errors ? 'sheet-errors' : 'sheet-warnings'}
                title={t(`ERC · エラー ${erc.errors}件 · 警告 ${erc.warnings}件`, `ERC · ${erc.errors} errors · ${erc.warnings} warnings`)}
              >
                ⚠ {erc.errors + erc.warnings}
              </b>
            )}
            <small title={refs}>{root ? t('最上位', 'Root') : refs}</small>
          </button>
          {deletable && (
            <button
              type="button"
              className="schematic-module-remove"
              disabled={props.busy}
              aria-label={`Delete module ${module.name}`}
              title={t('モジュールを削除', 'Delete module')}
              onClick={() => props.onRemoveModule(module.id)}
            >
              ✕
            </button>
          )}
        </div>
        {!root && branch && !closed && <div className="sheet-branch">{n.children.map((c) => row(c))}</div>}
      </div>
    );
  }

  const panel = shown ? (
    <div
      ref={menuRef}
      className={'schematic-hierarchy' + (pinned ? ' is-pinned' : '')}
      onMouseLeave={() => setHover(undefined)}
      role="group"
      aria-label={labelText('moduleHierarchy')}
      style={
        !anchor || pinned
          ? undefined
          : {
              left: anchor.left,
              top: anchor.top,
              maxHeight: `min(720px, calc(100dvh - ${anchor.top + 12}px))`,
            }
      }
      onKeyDown={(event) => {
        if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
        event.preventDefault();
        event.stopPropagation();
        const list = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('input, .sheet-link'));
        const index = list.indexOf(document.activeElement as HTMLElement);
        list[(index + (event.key === 'ArrowDown' ? 1 : -1) + list.length) % list.length]?.focus();
      }}
    >
      <div className="navigator-heading">
        <strong>
          {t('シート', 'Sheets')} <small>{modules.length}</small>
        </strong>
        <button
          type="button"
          disabled={reviewing || saving}
          onClick={() => {
            setError('');
            reload((n) => n + 1);
          }}
          title={t('ERCを再確認', 'Refresh ERC')}
        >
          ↻
        </button>
        <button
          type="button"
          aria-pressed={pinned}
          onClick={() => {
            const next = !pinned;
            setPinned(next);
            localStorage.setItem('air.sheetNavigator.pinned', String(next));
            setAnchor(null);
          }}
          title={pinned ? t('固定を解除', 'Unpin') : t('左に固定', 'Pin on left')}
        >
          <svg
            width="14"
            height="14"
            viewBox="0 0 18 18"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.6"
            aria-hidden="true"
          >
            <rect x="1" y="2" width="16" height="14" rx="2" />
            <path d="M6 2v14" />
          </svg>
          {pinned ? t('固定解除', 'Unpin') : t('左に固定', 'Pin left')}
        </button>
      </div>
      <div className="sheet-modes">
        <button
          type="button"
          aria-pressed={!folders}
          onClick={() => {
            resetEdit();
            setMode('tree');
          }}
        >
          {t('階層', 'Hierarchy')}
        </button>
        <button type="button" disabled={!data} aria-pressed={folders} onClick={() => setMode('folders')}>
          {t('フォルダ', 'Folders')}
        </button>
      </div>
      <div className="sheet-search">
        <input
          type="search"
          autoFocus={!pinned}
          value={query}
          aria-label={t('シートを検索', 'Find sheet')}
          placeholder={t('シート名・参照番号で検索', 'Search sheets or references')}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Escape' && query) {
              e.stopPropagation();
              e.preventDefault();
              setQuery('');
            } else if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
              e.preventDefault();
              e.stopPropagation();
              const results = menuRef.current?.querySelectorAll<HTMLButtonElement>('.sheet-node .sheet-link');
              if (results?.length === 1) results[0].click();
            } else if (!['Escape', 'ArrowDown', 'ArrowUp'].includes(e.key)) e.stopPropagation();
          }}
        />
      </div>
      {top && row(top)}
      <div className="sheet-scroll">
        {folders && nav ? (
          <>
            {nav.folders.map(group)}
            {group({ name: '', module_ids: nav.unfiled }, -1)}
          </>
        ) : (
          <>
            {children.length > 0 && <div className="sheet-branch">{children.map((c) => row(c))}</div>}
            {detached.length > 0 && (
              <>
                <div className="sheet-unplaced">{t('未配置', 'Unplaced')}</div>
                {detached.map((c) => row(c))}
              </>
            )}
            {search && !children.length && !detached.length && (
              <div className="sheet-unplaced">{t('該当する子シートなし', 'No matching child sheets')}</div>
            )}
          </>
        )}
      </div>
      {loadFailed && (
        <div role="alert" className="nav-message">
          {t('一覧を更新できません', 'Could not refresh sheet list')}
        </div>
      )}
      {error && (
        <div role="alert" className="nav-message">
          {describeError(error)}
        </div>
      )}
      {folders && nav && props.canEditLayout && (
        <div className="folder-actions">
          {suggest ? (
            <>
              <span>{t('分類案', 'Suggestion')}</span>
              <button disabled={!editable} onClick={resetEdit}>
                {t('戻る', 'Cancel')}
              </button>
              <button disabled={!editable} onClick={() => void save(nav)}>
                {t('分類を適用', 'Apply groups')}
              </button>
            </>
          ) : editing !== undefined ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                const list = nav.folders.slice();
                list[editing] = { name: name.trim(), module_ids: list[editing]?.module_ids ?? [] };
                void save({ ...nav, folders: list });
              }}
            >
              <input
                autoFocus
                maxLength={80}
                aria-label={t('フォルダ名', 'Folder name')}
                value={name}
                onChange={(e) => setName(e.target.value)}
                onKeyDown={(e) => {
                  e.stopPropagation();
                  if (e.key === 'Escape') resetEdit();
                }}
              />
              <button type="submit" disabled={!editable || !name.trim()}>
                {t('保存', 'Save')}
              </button>
              <button type="button" onClick={resetEdit}>
                {t('戻る', 'Cancel')}
              </button>
              {nav.folders[editing] && (
                <button
                  disabled={!editable}
                  type="button"
                  title={t('シートは未分類に移動', 'Sheets move to Unfiled')}
                  onClick={() => void save(removeFolder(nav, editing))}
                >
                  {t('解散', 'Dissolve')}
                </button>
              )}
            </form>
          ) : (
            <>
              <button
                disabled={!editable}
                onClick={() => {
                  setName('');
                  setEditing(nav.folders.length);
                }}
              >
                ＋ {t('フォルダ', 'Folder')}
              </button>
              <button
                disabled={!editable}
                onClick={() => {
                  fold(new Set());
                  setQuery('');
                  setSuggest(true);
                }}
              >
                {t('自動分類', 'Auto-group')}
              </button>
            </>
          )}
        </div>
      )}
      {preview && data && (
        <div className="nav-preview" key={preview.id}>
          <div>
            <strong>{preview.name}</strong>
            {check && <small>ERC {check.errors + check.warnings}</small>}
          </div>
          <SheetThumbnail
            key={data.revision}
            url={base + '/modules/' + encodeURIComponent(preview.id) + '/thumbnail'}
          />
          {check?.issues.slice(0, 2).map((i, k) => (
            <div key={k} className="nav-issue" title={i.code}>
              {schematicCheckLabel(i.code,language)} · {diagnosticMessage(i, language)}
            </div>
          ))}
        </div>
      )}
    </div>
  ) : null;
  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={`editor-toolbar-button schematic-crumb${open ? ' editor-toolbar-button-active' : ''}`}
        aria-haspopup="true"
        aria-expanded={shown}
        aria-label={`${t('モジュール階層', 'Module hierarchy')}: ${ancestors ? ancestors + ' / ' : ''}${activeName}`}
        title={ancestors ? ancestors + ' / ' + activeName : t('モジュール階層', 'Module hierarchy')}
        onClick={() => {
          if (pinned) {
            menuRef.current?.querySelector('input')?.focus();
            return;
          }
          if (open) {
            setAnchor(null);
            return;
          }
          const rect = triggerRef.current!.getBoundingClientRect();
          resetEdit();
          setHover(undefined);
          setQuery('');
          setCollapsed(new Set());
          setAnchor({
            left: Math.max(8, Math.min(rect.left, window.innerWidth - 376)),
            top: rect.bottom + 4,
          });
        }}
      >
        <svg viewBox="0 0 24 24" className="editor-toolbar-icon" aria-hidden="true">
          {toolbarIcons.hierarchy}
        </svg>
        <span className="schematic-crumb-path">
          {!ancestors ? (
            activeName
          ) : (
            <>
              <span className="schematic-crumb-parent">{ancestors} /</span> {activeName}
            </>
          )}
        </span>
        {!props.canEditCircuit ? <span className="schematic-crumb-tag">{labelText('layoutOnly')}</span> : null}
        <svg viewBox="0 0 24 24" className="schematic-crumb-chevron" aria-hidden="true">
          <path
            d="M7 10 L12 15 L17 10"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      </button>
      {pinned && props.dock ? createPortal(panel, props.dock) : panel}
    </>
  );
}
