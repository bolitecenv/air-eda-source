import type { LocalizedMessage } from '../common/language';
import { isAuthFailure } from '../common/messages';
import { useCallback, useEffect, useRef, useState } from 'react';
import { useCloudAutoSyncPreference } from '../common/workspaceTheme';
import {
  cloudCall,
  type CloudState,
  type CloudSyncActionResult,
  type CloudSyncStateKind,
  type CloudSyncStateResult,
} from '../local/cloudWorkspace';
import type { ProjectDto } from './projectModel';

export type EditorCloudSyncStatus =
  | CloudSyncStateKind
  | 'checking'
  | 'syncing'
  | 'error';

export type CloudConflictResolution = 'keep-local' | 'keep-remote' | 'save-copy';

type Options = {
  projectId: string;
  project: ProjectDto | null;
  onRemotePulled: () => Promise<void> | void;
  onStatusMessage?: (message: LocalizedMessage) => void;
};

const AUTO_PUSH_DEBOUNCE_MS = 4000;
const REMOTE_POLL_MS = 30000;

export function useCloudProjectSync({ projectId, project, onRemotePulled, onStatusMessage }: Options) {
  const desktop = typeof window !== 'undefined' && Boolean(window.airDesktop);
  const [autoSync, setAutoSync] = useCloudAutoSyncPreference();
  const [connected, setConnected] = useState(false);
  const [linked, setLinked] = useState(false);
  const [remoteId, setRemoteId] = useState<string | undefined>(undefined);
  const [teamId, setTeamId] = useState<string | undefined>(undefined);
  const [syncState, setSyncState] = useState<EditorCloudSyncStatus>('unlinked');
  const [lastSyncedAt, setLastSyncedAt] = useState<number | undefined>(undefined);
  const [errorMessage, setErrorMessage] = useState('');
  const [conflictOpen, setConflictOpen] = useState(false);
  const [resolving, setResolving] = useState(false);

  const inFlightRef = useRef(false);
  const debounceTimerRef = useRef<number | null>(null);
  const seenFirstProjectRef = useRef(false);
  const suppressNextProjectChangeRef = useRef(false);
  const stateRef = useRef<EditorCloudSyncStatus>(syncState);
  stateRef.current = syncState;
  const linkedRef = useRef(linked);
  linkedRef.current = linked;
  const connectedRef = useRef(connected);
  connectedRef.current = connected;
  const autoSyncRef = useRef(autoSync);
  autoSyncRef.current = autoSync;

  const clearDebounce = useCallback(() => {
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
  }, []);

  const syncNow = useCallback(async (opts?: { silent?: boolean }): Promise<CloudSyncActionResult | null> => {
    if (!desktop || !linkedRef.current || !connectedRef.current || inFlightRef.current) return null;
    clearDebounce();
    inFlightRef.current = true;
    setSyncState('syncing');
    setErrorMessage('');
    try {
      const result = await cloudCall<CloudSyncActionResult>('sync', projectId);
      if (result.action === 'conflict') {
        setSyncState('conflict');
        setConflictOpen(true);
        return result;
      }
      setSyncState('synced');
      if (result.syncedAt) setLastSyncedAt(result.syncedAt);
      if (result.action === 'pulled') {
        suppressNextProjectChangeRef.current = true;
        await onRemotePulled();
        onStatusMessage?.({ ja: 'クラウドの最新版を同期しました', en: 'Synced the latest cloud version.' });
      } else if (result.action === 'pushed' && !opts?.silent) {
        onStatusMessage?.({ ja: '変更をクラウドへ同期しました', en: 'Synced changes to the cloud.' });
      }
      return result;
    } catch (cause) {
      const message = (cause as Error).message.replace(/^Error invoking remote method '[^']+': Error: /, '');
      setErrorMessage(message);
      setSyncState(isAuthFailure(message) ? 'offline' : 'error');
      return null;
    } finally {
      inFlightRef.current = false;
    }
  }, [clearDebounce, desktop, onRemotePulled, onStatusMessage, projectId]);

  const checkState = useCallback(async (allowAutoSync: boolean) => {
    if (!desktop || inFlightRef.current) return;
    try {
      const status = await cloudCall<CloudState>('status');
      setConnected(status.connected);
      connectedRef.current = status.connected;
      if (!status.connected) {
        const localLink = status.links[projectId];
        const hasLink = Boolean(localLink && !localLink.fork);
        setLinked(hasLink);
        linkedRef.current = hasLink;
        setRemoteId(hasLink ? localLink?.remote : undefined);
        setTeamId(hasLink ? localLink?.teamId : undefined);
        setSyncState(hasLink ? 'offline' : 'unlinked');
        return;
      }
      const res = await cloudCall<CloudSyncStateResult>('sync-state', projectId);
      setLinked(res.linked);
      linkedRef.current = res.linked;
      setRemoteId(res.remote);
      setTeamId(res.teamId);
      if (res.syncedAt) setLastSyncedAt(res.syncedAt);
      setSyncState(res.state);
      setErrorMessage(res.error || '');

      if (res.state === 'conflict') {
        setConflictOpen(true);
        return;
      }
      if (allowAutoSync && autoSyncRef.current && res.linked && (res.state === 'remote-ahead' || res.state === 'local-ahead')) {
        await syncNow({ silent: true });
      }
    } catch (cause) {
      const message = (cause as Error).message.replace(/^Error invoking remote method '[^']+': Error: /, '');
      setErrorMessage(message);
      setSyncState('offline');
    }
  }, [desktop, projectId, syncNow]);

  // Reset per-project refs and check initial cloud sync state on open.
  useEffect(() => {
    seenFirstProjectRef.current = false;
    suppressNextProjectChangeRef.current = false;
    clearDebounce();
    setConflictOpen(false);
    setErrorMessage('');
    if (!desktop) {
      setLinked(false);
      setSyncState('unlinked');
      return;
    }
    setSyncState('checking');
    void checkState(true);
    return () => clearDebounce();
  }, [checkState, clearDebounce, desktop, projectId]);

  // Watch local project changes (both UI edits and MCP/API live-synced edits)
  // and schedule a debounced background push when auto-sync is enabled.
  useEffect(() => {
    if (!desktop || !project) return;
    if (!seenFirstProjectRef.current) {
      seenFirstProjectRef.current = true;
      return;
    }
    if (suppressNextProjectChangeRef.current) {
      suppressNextProjectChangeRef.current = false;
      return;
    }
    if (!linkedRef.current || !connectedRef.current) return;
    if (stateRef.current === 'conflict') return;
    if (stateRef.current !== 'syncing') {
      setSyncState('local-ahead');
    }
    if (!autoSyncRef.current) return;
    clearDebounce();
    debounceTimerRef.current = window.setTimeout(() => {
      debounceTimerRef.current = null;
      void syncNow({ silent: true });
    }, AUTO_PUSH_DEBOUNCE_MS);
  }, [clearDebounce, desktop, project, syncNow]);

  // Re-check remote state on window focus / visibility return and gentle poll.
  useEffect(() => {
    if (!desktop) return;
    const onFocusOrVisible = () => {
      if (document.visibilityState === 'hidden') return;
      if (debounceTimerRef.current !== null || stateRef.current === 'conflict') return;
      void checkState(true);
    };
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'hidden') return;
      if (debounceTimerRef.current !== null || stateRef.current === 'conflict') return;
      void checkState(true);
    }, REMOTE_POLL_MS);
    window.addEventListener('focus', onFocusOrVisible);
    document.addEventListener('visibilitychange', onFocusOrVisible);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('focus', onFocusOrVisible);
      document.removeEventListener('visibilitychange', onFocusOrVisible);
    };
  }, [checkState, desktop]);

  const saveToCloud = useCallback(async () => {
    if (!desktop || !connectedRef.current || inFlightRef.current) return;
    inFlightRef.current = true;
    setSyncState('syncing');
    setErrorMessage('');
    try {
      await cloudCall<{ url?: string }>('push', projectId);
      inFlightRef.current = false;
      await checkState(false);
      onStatusMessage?.({ ja: 'マイクラウドへ保存し、自動同期を有効にしました', en: 'Saved to My Cloud and enabled auto-sync.' });
    } catch (cause) {
      inFlightRef.current = false;
      const message = (cause as Error).message.replace(/^Error invoking remote method '[^']+': Error: /, '');
      setErrorMessage(message);
      setSyncState('error');
    }
  }, [checkState, desktop, onStatusMessage, projectId]);

  const resolveConflict = useCallback(async (resolution: CloudConflictResolution) => {
    if (!desktop || !linkedRef.current) return;
    clearDebounce();
    setResolving(true);
    setErrorMessage('');
    try {
      const result = await cloudCall<CloudSyncActionResult>('resolve-conflict', { projectId, resolution });
      setSyncState('synced');
      if (result.syncedAt) setLastSyncedAt(result.syncedAt);
      setConflictOpen(false);
      if (resolution === 'keep-remote' || resolution === 'save-copy') {
        suppressNextProjectChangeRef.current = true;
        await onRemotePulled();
      }
      onStatusMessage?.(
        resolution === 'keep-local'
          ? { ja: 'この PC の内容でクラウドを更新しました', en: 'Updated the cloud copy from this computer.' }
          : resolution === 'save-copy'
            ? { ja: 'ローカル版を別プロジェクトに退避し、クラウド最新版を取り込みました', en: 'Saved a separate local copy and downloaded the latest cloud version.' }
            : { ja: 'クラウドの最新版でこの PC を更新しました', en: 'Updated this computer from the latest cloud version.' },
      );
    } catch (cause) {
      const message = (cause as Error).message.replace(/^Error invoking remote method '[^']+': Error: /, '');
      setErrorMessage(message);
    } finally {
      setResolving(false);
    }
  }, [clearDebounce, desktop, onRemotePulled, onStatusMessage, projectId]);

  const openInWeb = useCallback(async () => {
    if (!desktop || !remoteId) return;
    await cloudCall('web', remoteId);
  }, [desktop, remoteId]);

  const flushBeforeExit = useCallback(async () => {
    if (!desktop || !linkedRef.current || !connectedRef.current || !autoSyncRef.current) return;
    const hasPending = debounceTimerRef.current !== null || stateRef.current === 'local-ahead';
    clearDebounce();
    if (!hasPending || inFlightRef.current || stateRef.current === 'conflict') return;
    await Promise.race([
      syncNow({ silent: true }),
      new Promise<void>((resolve) => window.setTimeout(resolve, 4000)),
    ]);
  }, [clearDebounce, desktop, syncNow]);

  return {
    desktop,
    connected,
    linked,
    remoteId,
    teamId,
    autoSync,
    setAutoSync,
    syncState,
    lastSyncedAt,
    errorMessage,
    conflictOpen,
    setConflictOpen,
    resolving,
    syncNow,
    saveToCloud,
    resolveConflict,
    openInWeb,
    flushBeforeExit,
  };
}
