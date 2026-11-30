import { useEffect } from 'react';

type Params = {
  enabled: boolean;
  key: string;
  onTrigger: () => void;
};

export function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }

  const tag = target.tagName.toLowerCase();
  return tag === 'input' || tag === 'textarea' || target.isContentEditable;
}

export function useKeyShortcut({ enabled, key, onTrigger }: Params) {
  useEffect(() => {
    if (!enabled) {
      return;
    }

    const normalized = key.toLowerCase();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) {
        return;
      }

      if (!event.key || event.key.toLowerCase() !== normalized) {
        return;
      }

      if (isEditableTarget(event.target)) {
        return;
      }

      event.preventDefault();
      onTrigger();
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [enabled, key, onTrigger]);
}