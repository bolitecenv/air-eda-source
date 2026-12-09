---
title: Local Storage, Git & Cloud
description: Local SQLite history, Git-friendly folder sync, portable ZIP archives, and optional cloud sync.
---

Projects and revision history are stored in a local SQLite database without requiring an account.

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
