import type { LocalizedMessage } from '../common/language';
import type { useChangeSets } from './useChangeSets';
import type { SchematicProjectDto } from './types';

export type SchematicComponentCommandContext = {
  project: SchematicProjectDto | null;
  componentCount: number;
  moduleParentId?: string | null;
  changeSets: Pick<ReturnType<typeof useChangeSets>, 'draft' | 'send' | 'apply'>;
  setBusy: (busy: boolean) => void;
  setStatus: (status: LocalizedMessage) => void;
};
