---
title: Local Storage, Git & Cloud
description: Local SQLite history, Git-friendly folder sync, portable ZIP archives, and optional cloud sync.
---

Projects and revision history are stored in a local SQLite database without requiring an account.

## Edit history

The timeline at the bottom of the editor runs from oldest to newest. **Follow** moves the view to new AI edits. To review work manually, select an icon. **Details** expands grouped edits.

![Two wire edits in the reset sheet timeline](/air-eda-source/images/qrb-history.webp)

1. In the [QRB2210 demonstration](/air-eda-source/en/#hero-showcase), select **History & restore**. Both wires were added after placing the capacitor.
2. In the editor, choose **Before this change** or **After applied**. For an individual entry in a group, use **Before** or **After**.
3. Read **Confirm restore scope**. Restoring affects every later change, including manual and API edits, and stops running AI tasks. Choose **Cancel** to leave the project unchanged.
4. **Restore this state** records the restore in History. To reverse it, select that new entry and restore the state just before it.

## Saved versions

Use **Versions** in the sidebar to create commented snapshots, compare revisions, and restore earlier states.

## Git-friendly folder projects

Starting in `v0.1.36`, local projects can bind to a folder on disk with bidirectional sync. Use **Open folder** from the home screen or link a folder from the project overview to track designs with `git diff`, branches, and pull requests.

## Portable ZIP archives

`.air-eda.zip` packages the schematic, PCB, pinned part definitions, simulation settings, and 3D model references (revision + SHA-256). Anyone can open the ZIP as an independent local project.

## Optional cloud sync

Signing in from the bottom-left account menu on desktop enables optional Web service transfers:

- **Save to My Cloud** — Store a private copy, open it in the Web editor, send local edits, or pull remote updates (stops replacement if both copies diverged).
- **Publish** — Create a separate public copy including used parts so others can copy it to their machine.
