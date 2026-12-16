---
name: air-eda-parallel-design
description: Coordinate multiple local MCP clients across AIR-eda projects, reserve disjoint nets or areas, review and merge routing proposals, and recover from conflicts.
---

# Parallel PCB design

Use this workflow when several agents or editors work at once. Check tools/list for bind_agent_project. These tools run on the local desktop API. Each worker needs a separate stdio process. One connection shared by several conversations has one assignment.

## Before editing

1. Agree on an exact project ID and a unique agent name per worker. Identify the right project before binding. A display name can be duplicated. Avoid simultaneous writes through older clients or the GUI.
2. Check list_agent_sessions for reservations and available search slots. An assignment supplied by AIR_EDA_PROJECT_ID is active at startup. Otherwise call bind_agent_project with project_id and agent_id. For independent boards omit scope. Verify the returned project and note the revision string. A rejected reservation gives no permission to continue unbound.
3. Keep passing the exact project_id to every design call. Resolve shared library changes before parallel work. Pinned workers cannot write a shared library or switch projects. Save a baseline version or use a disposable copy for invasive changes.
4. For separate projects follow skill://air-eda-board-workflow/SKILL.md. For a long auto_route use run_async and poll get_route_progress. On COMPUTE_BUSY wait for a free slot. Never cancel another worker's job. On an uncertain response inspect the saved revision and job status before retrying.

## Sharing copper on one board

Partition the work before binding. Use scope.nets for exact saved net names, scope.area for a rectangle [left, top, right, bottom] in board units (10 per mm, Y down), or both to require both conditions. Use disjoint nets or disjoint rectangles. Include the entire copper width and via diameter inside the area. Agree on return paths, keepouts and a gap between neighbouring areas.

Example request for bind_agent_project

    {"project_id":"demo","agent_id":"power","scope":{"nets":["VIN"],"area":[100,180,240,300]}}

- Start with get_edit_history and get_board_connectivity. A scoped connection can read and propose straight add_trace or through add_via operations. Use new IDs prefixed by the worker name. Leave changes to footprints, planes, existing copper, arcs, HDI stacks and global routing to an exclusive pass.
- Send preview_agent_changes with project_id, base_revision from the inspected design, and operations. Example trace operation in board units

      {"op":"add_trace","trace":{"id":"power-1","net_name":"VIN","layer":"front_copper","width":2,"x1":120,"y1":200,"x2":160,"y2":200}}

- The server evaluates additions on the latest snapshot. Inspect rebased, preview.base_revision, affected_nets, new_issues and regression_issue_count. If rebased, review the other worker's changes and intersections again. Never merge on a missing candidate_id or unsafe result.
- Use merge_agent_changes with project_id and the exact preview.candidate_id. Only the latest safe candidate for this assignment is eligible. On conflict re-read, recompute and preview again. Never reuse an old candidate or undo another agent's work.
- Recheck saved connectivity and copper after every merge. After all assignments end, have one coordinator verify full DRC, lengths, reference planes and manufacturing constraints. A successful merge alone is insufficient for release.

## Finish

Call release_agent_project with project_id after all jobs finish. Reconnect for another assignment. Heartbeats run every 30 seconds. After a crash an idle reservation expires after 120 seconds. If a session expires or the API restarts, reconnect and re-read the saved project before resuming. Reservations coordinate local clients and do not replace access control.
