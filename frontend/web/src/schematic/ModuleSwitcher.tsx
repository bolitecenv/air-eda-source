import { useEffect, useRef, useState } from 'react';
import { toolbarIcons } from '../common/EditorToolbar';
import type { HierarchySummaryDto } from './types';

type ModuleSwitcherProps = {
  hierarchy: HierarchySummaryDto | null;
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
  const [anchor, setAnchor] = useState<{ left: number; top: number } | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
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

  const modules = props.hierarchy?.modules ?? [];
  const instances = props.hierarchy?.instances ?? [];
  const topName = modules.find((module) => module.id === props.hierarchy?.top_module_id)?.name ?? 'Top';
  const activeName = modules.find((module) => module.id === props.activeModuleId)?.name ?? topName;

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={`editor-toolbar-button schematic-crumb${open ? ' editor-toolbar-button-active' : ''}`}
        aria-haspopup="true"
        aria-expanded={open}
        aria-label={`モジュール階層: ${activeName === topName ? topName : `${topName} / ${activeName}`}`}
        title="モジュール階層"
        onClick={() => {
          if (open) {
            setAnchor(null);
            return;
          }
          const rect = triggerRef.current!.getBoundingClientRect();
          setAnchor({ left: rect.left, top: rect.bottom + 4 });
        }}
      >
        <svg viewBox="0 0 24 24" className="editor-toolbar-icon" aria-hidden="true">{toolbarIcons.hierarchy}</svg>
        <span className="schematic-crumb-path">
          {activeName === topName ? topName : (
            <>
              <span className="schematic-crumb-parent">{topName} /</span> {activeName}
            </>
          )}
        </span>
        {!props.canEditCircuit ? <span className="schematic-crumb-tag">Layout only</span> : null}
        <svg viewBox="0 0 24 24" className="schematic-crumb-chevron" aria-hidden="true">
          <path d="M7 10 L12 15 L17 10" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      {anchor ? (
        <div
          ref={menuRef}
          className="schematic-hierarchy"
          role="group"
          aria-label="Module hierarchy"
          style={{ left: anchor.left, top: anchor.top }}
        >
          {modules.map((module) => {
            const isTop = module.id === props.hierarchy?.top_module_id;
            const placed = instances.filter((instance) => instance.module_id === module.id);
            const stale = placed.some((instance) => instance.expected_interface_version !== module.interface_version);
            return (
              <div key={module.id} className="schematic-module-row">
                <button
                  type="button"
                  className={module.id === props.activeModuleId ? 'schematic-module-active' : ''}
                  aria-current={module.id === props.activeModuleId ? 'page' : undefined}
                  onClick={() => {
                    props.onSelectModule(module.id);
                    setAnchor(null);
                  }}
                >
                  {module.name}
                  {placed.map((instance) => ` ${instance.refdes}`).join('')}
                  {stale ? ' !' : ''}
                </button>
                {/* The top module is the sheet itself, and a module still placed
                    somewhere has to lose its instances first — the backend
                    refuses both, so the button just follows those rules. */}
                {!isTop && props.canEditCircuit ? (
                  <button
                    type="button"
                    className="schematic-module-remove"
                    aria-label={`Delete module ${module.name}`}
                    title={placed.length > 0 ? `配置中のインスタンス ${placed.length} 件を先に削除してください` : 'モジュールを削除'}
                    disabled={props.busy || placed.length > 0}
                    onClick={() => props.onRemoveModule(module.id)}
                  >
                    ✕
                  </button>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : null}
    </>
  );
}
