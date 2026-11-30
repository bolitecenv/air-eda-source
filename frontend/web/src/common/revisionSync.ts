/// Telling this tab's own edits apart from everyone else's.
///
/// Every project write answers with the revision it produced, in the
/// `x-project-revision` header. The live-sync stream then announces that same
/// revision to every connected editor — including the one that made the edit.
/// Without this module that editor cannot tell the echo of its own write from
/// an edit made elsewhere (the MCP server, the API, a second tab), so it
/// refetches the whole project for a change it already applied: on a drag, a
/// second full download and a second sheet fetch for nothing.
///
/// Revisions are observed through a `fetch` wrapper rather than recorded at
/// each write. There are dozens of write paths across the schematic and PCB
/// controllers, and a missed one is not a visible bug — just an edit that
/// quietly costs twice as much, which is exactly the kind of regression that
/// creeps back in. The wrapper is passive: it reads one response header and
/// forwards the response untouched.

const REVISION_HEADER = 'x-project-revision';

/// Bounded so a long session cannot grow it without limit. Only the most recent
/// writes can still be in flight against the live-sync stream, so forgetting
/// older ones costs nothing.
const MAX_TRACKED = 64;

const selfRevisions = new Set<number>();
let installed = false;

function noteSelfRevision(revision: number) {
  selfRevisions.add(revision);
  while (selfRevisions.size > MAX_TRACKED) {
    // Sets iterate in insertion order, so this drops the oldest.
    const oldest = selfRevisions.values().next();
    if (oldest.done) {
      break;
    }
    selfRevisions.delete(oldest.value);
  }
}

/// Whether the given revision is one this tab's own write produced.
export function isSelfRevision(revision: number): boolean {
  return selfRevisions.has(revision);
}

/// Start watching responses. Safe to call more than once; only the first call
/// installs the wrapper.
export function installRevisionObserver() {
  if (installed || typeof window === 'undefined') {
    return;
  }
  installed = true;

  const original = window.fetch.bind(window);
  window.fetch = async (...args: Parameters<typeof fetch>) => {
    const response = await original(...args);
    const header = response.headers.get(REVISION_HEADER);
    if (header !== null) {
      const revision = Number(header);
      if (Number.isFinite(revision)) {
        noteSelfRevision(revision);
      }
    }
    return response;
  };
}
