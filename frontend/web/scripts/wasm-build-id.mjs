// Mirrors the deterministic Rust build.rs inputs. Refuse stale prebuilt files,
// including Cargo.lock changes made by API-only dependency additions.
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
function tree(hash, root, directory, prefix) {
  for (const entry of readdirSync(path.join(root, directory), { withFileTypes: true }).sort((a,b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0)) {
    const relative = `${directory}/${entry.name}`, key = `${prefix}/${entry.name}`;
    if (entry.isDirectory()) tree(hash, root, relative, key);
    else { hash.update(key); hash.update(readFileSync(path.join(root,relative))); }
  }
}
export function expectedBuilds(backend) {
  const route = createHash('sha256');
  tree(route, backend, 'route-preview-rs/src', 'src');
  tree(route, backend, 'core-rs/src', '../core-rs/src');
  for (const file of ['route-preview-rs/Cargo.toml', 'route-preview-rs/build.rs', 'Cargo.toml', 'Cargo.lock', 'core-rs/Cargo.toml']) route.update(readFileSync(path.join(backend,file)));
  const board = createHash('sha256');
  for (const dir of ['board-compute-rs/src','board-engine-rs/src','core-rs/src','route-preview-rs/src']) tree(board,backend,dir,dir);
  for (const file of ['board-compute-rs/Cargo.toml','board-engine-rs/Cargo.toml','core-rs/Cargo.toml','route-preview-rs/Cargo.toml','board-compute-rs/build.rs','board-compute-rs/fingerprint.rs','Cargo.toml','Cargo.lock']) {
    board.update(file);board.update(readFileSync(path.join(backend,file)));
  }
  // circuit-sim-rs/build.rs: each source path and its bytes, then the
  // manifests and lock file by content alone.
  const sim = createHash('sha256');
  tree(sim, backend, 'circuit-sim-rs/src', 'src');
  for (const file of ['circuit-sim-rs/Cargo.toml', 'circuit-sim-rs/build.rs', 'Cargo.toml', 'Cargo.lock']) sim.update(readFileSync(path.join(backend,file)));
  return { route:route.digest('hex'), board:board.digest('hex'), sim:sim.digest('hex') };
}
export async function verifyBuild(file, expected, kind) {
  const { instance } = await WebAssembly.instantiate(readFileSync(file), { env: { compute_now_ms: () => 0, compute_progress: () => {} } });
  const exports = instance.exports;
  const pointer = exports[`${kind}_engine_build_pointer`];
  const actual = typeof pointer === 'function'
    ? new TextDecoder().decode(new Uint8Array(exports.memory.buffer, pointer(), 64)) : null;
  if (actual !== expected) {
    throw new Error(`Stale WASM: ${file}. Run npm run build:wasm without AIR_EDA_WASM_PREBUILT, then rebuild/restart the API from the same sources.`);
  }
}
