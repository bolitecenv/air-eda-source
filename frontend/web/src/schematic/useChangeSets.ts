/// Sending an edit to the project, and adopting what comes back.
///
/// Every change to the circuit — a wire, a name, a part added or removed, a
/// footprint assigned — goes to the backend as a changeset: a list of
/// operations with a rationale, applied atomically, and answered with the whole
/// project as it now stands. Nothing is edited locally and pushed later; the
/// project the server returns is the project.
///
/// Two things every one of them has to do, which is why they go through here:
///
/// - **Scope the operations to the sheet being edited.** The same act means a
///   different operation depending on where it happens: adding a part to the
///   top sheet is `add_component`, and adding one inside a module is
///   `add_module_component` naming that module. Callers write the top-sheet
///   form and this rewrites it, so no caller has to know which sheet is open.
/// - **Create the project if it is not there yet.** A 404 means this is the
///   first edit to a project that only exists in a URL, so it is created and
///   the changeset re-sent. Ten call sites each did this by hand.

import type { ChangeSetDraft, SchematicProjectDto } from './types';

/// Operations as the callers have them. Several build a net edit as plain
/// records — the shape depends on which sheet is open and on what the pin was
/// already connected to, and spelling that out per branch says nothing the
/// backend does not already check. The cast lives here so it is written once
/// rather than at every call site.
type Operations = ChangeSetDraft['operations'] | Array<Record<string, unknown>>;

function nowStamp(): string {
  return new Date().toISOString();
}

type ChangeSetResult = {
  project: SchematicProjectDto;
  applied_changeset_id: string;
};

type Params = {
  projectId: string;
  /// The module being edited, or null for the top sheet.
  circuitModuleId: string | null;
  ensureProjectExists: () => Promise<unknown>;
  setProject: (project: SchematicProjectDto) => void;
  /// A child module's own sheet changed, so whatever is showing it upstream
  /// needs to know.
  onChildCircuitCommitted?: (moduleId: string) => Promise<void> | void;
};

export function useChangeSets(params: Params) {
  /// Rewrite top-sheet operations into their module-scoped equivalents.
  ///
  /// Exported because a draft can also be built for review rather than applied
  /// straight away, and what is reviewed has to be what would be sent.
  function scopedChangeSet(changeset: ChangeSetDraft): ChangeSetDraft {
    const { circuitModuleId } = params;
    if (!circuitModuleId) {
      return changeset;
    }
    const operations = changeset.operations.map((operation) => {
      const item = operation as Record<string, unknown>;
      const pin = typeof item.pin === 'string' ? item.pin : '';
      const [componentId, ...pinParts] = pin.split(':');
      const module_id = circuitModuleId;
      switch (item.op) {
        case 'add_component':
          return { op: 'add_module_component', module_id, component: item.component };
        case 'remove_component':
          return { op: 'remove_module_component', module_id, component_id: item.component_id };
        case 'replace_part':
          return {
            op: 'replace_module_component_part',
            module_id,
            target_component_id: item.target_component_id,
            replacement: item.replacement,
          };
        case 'connect_net':
          return {
            op: 'connect_module_component_pin',
            module_id,
            net_name: item.net_name,
            component_id: componentId,
            pin: pinParts.join(':') || '1',
          };
        case 'set_pin_net':
          return {
            op: 'set_module_component_pin_net',
            module_id,
            net_name: item.net_name,
            component_id: componentId,
            pin: pinParts.join(':') || '1',
          };
        // Same operation either way, but it defaults to the top module when the
        // id is left off — which would style a net on the wrong sheet.
        case 'set_net_style':
        case 'set_no_connect':
          return { ...item, module_id };
        default:
          return operation;
      }
    });
    return { ...changeset, operations } as ChangeSetDraft;
  }

  /// Adopt the project a changeset produced.
  async function commit(data: { project: SchematicProjectDto }) {
    params.setProject(data.project);
    if (params.circuitModuleId) {
      await params.onChildCircuitCommitted?.(params.circuitModuleId);
    }
  }

  function post(changeset: ChangeSetDraft) {
    return fetch(`/api/v1/projects/${params.projectId}/changesets`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(scopedChangeSet(changeset)),
    });
  }

  /// Send a changeset and adopt the project it produces.
  ///
  /// Throws on failure, with the rationale in the message — every caller
  /// reports it differently and none of them can carry on without it.
  async function send(changeset: ChangeSetDraft): Promise<ChangeSetResult> {
    let response = await post(changeset);
    if (response.status === 404) {
      // First edit to a project that so far exists only as a URL.
      await params.ensureProjectExists();
      response = await post(changeset);
    }
    if (!response.ok) {
      throw new Error(`${changeset.rationale} failed: ${response.status} ${await response.text()}`);
    }
    const data = (await response.json()) as ChangeSetResult;
    await commit(data);
    return data;
  }

  /// The usual case: a rationale and the operations it describes.
  function apply(rationale: string, operations: Operations): Promise<ChangeSetResult> {
    return send(draft(rationale, operations));
  }

  /// Build a draft without sending it, for the ones that are reviewed first.
  function draft(rationale: string, operations: Operations): ChangeSetDraft {
    return {
      id: `cs-${Date.now()}`,
      author: 'user',
      rationale,
      created_at: nowStamp(),
      operations: operations as ChangeSetDraft['operations'],
    };
  }

  return { apply, send, draft, scopedChangeSet, commit };
}
