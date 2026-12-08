import { isSelfRevision } from '../common/revisionSync';
import { applyBoardNotice, type BoardNotice, readProjectSnapshot, sameBoardContext, snapshotHeaders } from './boardSnapshot';
import type { ProjectDto } from './projectModel';

/** A stream the server accepted can still deliver nothing: the production web
 * server holds a stream's response back, so `onopen` never fires and no error
 * is raised either. A stream that has not opened by then is closed and the
 * revision is polled instead. */
export const STREAM_OPEN_TIMEOUT_MS = 5000;
const POLL_MS = 3000;

/** Subscribe to external edits; return a disposer for the stream and every timer. */
export function subscribeToProjectUpdates(
  projectId: string,
  onProject: (project: ProjectDto, sameGeometry?: boolean) => void,
  currentProject?: () => ProjectDto | null,
): () => void {
  let disposed = false;
  // Re-baseline on project / toggle change so the first event doesn't reload.
  let lastRevision: number | null = null;

  let pullGeneration = 0;
  async function pullProject() {
    const generation = ++pullGeneration;
    try {
      const base = currentProject?.() ?? undefined;
      const url = `/api/v1/projects/${projectId}`;
      const pr = base ? await fetch(url, { headers: snapshotHeaders(base.board) }) : await fetch(url);
      if (pr.ok && !disposed) {
        const data = await readProjectSnapshot(pr, base);
        if (disposed || generation !== pullGeneration) return;
        if (base && sameBoardContext(base.board, data.board)) onProject(data, true);
        else onProject(data);
      }
    } catch {
      // offline / transient — the next push retries
    }
  }

  // An announced revision is not pulled the instant it lands. The write that
  // caused it answers its caller with the same revision, and that answer races
  // the stream — so a moment is given for `isSelfRevision` to recognise our
  // own edit, which the editor has already applied from the write's response.
  //
  // The wait costs an edit made elsewhere nothing it was not already paying:
  // until this window, the backend only noticed changes on a 250ms poll. It
  // also folds a burst — an agent adding ten parts — into a single refetch.
  const ECHO_GRACE_MS = 250;
  let graceTimer: number | null = null;
  let pendingRevision: number | null = null;

  function settleRevision() {
    graceTimer = null;
    const revision = pendingRevision;
    pendingRevision = null;
    if (disposed || revision === null || revision === lastRevision) {
      return;
    }
    lastRevision = revision;
    if (isSelfRevision(revision)) {
      // This tab wrote it, so the project state is already current.
      return;
    }
    void pullProject();
  }

  // Shared revision gate used by both the SSE stream and the fallback poll,
  // so the two never double-fetch the same revision.
  function applyRevision(revision: number) {
    if (disposed) {
      return;
    }
    if (lastRevision === null) {
      lastRevision = revision;
      return;
    }
    if (revision === lastRevision) {
      return;
    }
    // Only the newest revision is worth pulling; the ones it superseded would
    // fetch the same state.
    pendingRevision = revision;
    if (graceTimer === null) {
      graceTimer = window.setTimeout(settleRevision, ECHO_GRACE_MS);
    }
  }

  let activityTimer: number | null = null;
  let eventSource: EventSource | null = null;
  let pollTimer: number | null = null;

  // Fold an incoming burst into one canvas update. Each notice still merges
  // against its immediate predecessor and validates all omitted collections.
  let pendingBoard: ProjectDto | null = null;
  let noticeBase: ProjectDto | null = null;
  let boardTimer: number | null = null;
  function flushBoard() {
    if (boardTimer !== null) window.clearTimeout(boardTimer);
    boardTimer = null;
    const next = pendingBoard;
    pendingBoard = null;
    const base = noticeBase;
    noticeBase = null;
    if (!next || !base || disposed) return;
    // A manual reload may have replaced the starting project during the burst.
    if (currentProject?.()?.board !== base.board) {
      void pullProject();
      return;
    }
    onProject(next, sameBoardContext(base.board, next.board));
  }

  eventSource = new EventSource(`/api/v1/projects/${projectId}/events`);
  eventSource.addEventListener('revision', (event) => {
    try {
      const { revision, pcb } = JSON.parse((event as MessageEvent).data) as { revision: number; pcb?: BoardNotice };
      // The revision already covers any earlier activity announcement.
      if (activityTimer !== null) window.clearTimeout(activityTimer);
      activityTimer = null;
      if (pcb && currentProject) {
        const base = currentProject();
        const next = applyBoardNotice(pendingBoard ?? base, pcb);
        if (next) {
          ++pullGeneration;
          if (graceTimer !== null) window.clearTimeout(graceTimer);
          graceTimer = null;
          pendingRevision = null;
          lastRevision = revision;
          if (!pendingBoard) noticeBase = base;
          pendingBoard = next;
          if (boardTimer === null) boardTimer = window.setTimeout(flushBoard, 60);
          return;
        }
      }
      flushBoard();
      applyRevision(revision);
    } catch {
      // malformed payload — ignore and wait for the next event
    }
  });
  // Activity events also cover background commits and metadata-only progress.
  // Read the current revision first; progress must not reset an editor view.
  eventSource.addEventListener('activity', () => {
    if (activityTimer !== null) return;
    activityTimer = window.setTimeout(() => {
      activityTimer = null;
      void fetch(`/api/v1/projects/${projectId}/revision`).then((r) => r.json()).then((d: { revision: number }) => applyRevision(d.revision)).catch(() => {});
    }, 180);
  });
  // Transport error (server restarted, connection dropped): the browser
  // auto-reconnects the EventSource, and meanwhile the poller keeps sync
  // going so no update is lost.
  function startPolling() {
    if (disposed || pollTimer !== null) return;
    pollTimer = window.setInterval(() => {
      void fetch(`/api/v1/projects/${projectId}/revision`)
        .then((r) => (r.ok ? r.json() : null))
        .then((d: { revision?: number } | null) => {
          if (d && typeof d.revision === 'number') {
            applyRevision(d.revision);
          }
        })
        .catch(() => {
          /* offline — retry next tick */
        });
    }, POLL_MS);
  }
  eventSource.onerror = startPolling;
  // Never opened (see STREAM_OPEN_TIMEOUT_MS): stop waiting on it and poll.
  let openTimer: number | null = window.setTimeout(() => {
    openTimer = null;
    eventSource?.close();
    eventSource = null;
    startPolling();
  }, STREAM_OPEN_TIMEOUT_MS);
  // Stream is healthy (again) — drop the safety-net poller.
  eventSource.onopen = () => {
    if (openTimer !== null) {
      window.clearTimeout(openTimer);
      openTimer = null;
    }
    if (pollTimer !== null) {
      window.clearInterval(pollTimer);
      pollTimer = null;
    }
  };

  return () => {
    disposed = true;
    if (openTimer !== null) window.clearTimeout(openTimer);
    if (boardTimer !== null) window.clearTimeout(boardTimer);
    eventSource?.close();
    if (pollTimer !== null) {
      window.clearInterval(pollTimer);
    }
    if (graceTimer !== null) {
      window.clearTimeout(graceTimer);
    }
    if (activityTimer !== null) window.clearTimeout(activityTimer);
  };
}
