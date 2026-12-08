import { useEffect } from 'react';
import { isEditableTarget } from './useKeyShortcut';

type Params = {
  enabled: boolean;
  onDelete: () => void;
};

export function useDeleteShortcut({ enabled, onDelete }: Params) {
  useEffect(() => {
    if (!enabled) {
      return;
    }

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Delete' && event.key !== 'Backspace') {
        return;
      }

      if (isEditableTarget(event.target)) {
        return;
      }

      event.preventDefault();
      onDelete();
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [enabled, onDelete]);
}