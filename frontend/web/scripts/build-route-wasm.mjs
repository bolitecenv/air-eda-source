import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { expectedBuilds, verifyBuild } from './wasm-build-id.mjs';
const root = fileURLToPath(new URL('../../../', import.meta.url));
const boardDestination = fileURLToPath(new URL('../src/pcb/compute/generated/board-compute.wasm', import.meta.url));
const destination = fileURLToPath(new URL('../src/pcb/compute/generated/route-preview.wasm', import.meta.url));
const simDestination = fileURLToPath(new URL('../src/simulation/generated/circuit-sim.wasm', import.meta.url));
if (process.env.AIR_EDA_WASM_PREBUILT === '1') {
  for (const file of [destination, boardDestination, simDestination]) {
    if (!existsSync(file)) throw new Error(`Prebuilt ${path.basename(file)} is missing`);
  }
} else {
  // Do not install toolchains implicitly. Setup: rustup target add wasm32-unknown-unknown.
  execFileSync('cargo', ['build', '--locked', '--release', '--target', 'wasm32-unknown-unknown', '-p', 'route-preview-rs', '-p', 'board-compute-rs', '-p', 'circuit-sim-rs', '--lib'], {
    cwd: path.join(root, 'backend'), stdio: 'inherit',
  });
  mkdirSync(path.dirname(destination), { recursive: true });
  mkdirSync(path.dirname(simDestination), { recursive: true });
  const target = process.env.CARGO_TARGET_DIR ? path.resolve(root, 'backend', process.env.CARGO_TARGET_DIR) : path.join(root, 'backend/target');
  copyFileSync(path.join(target, 'wasm32-unknown-unknown/release/route_preview_rs.wasm'), destination);
  copyFileSync(path.join(target, 'wasm32-unknown-unknown/release/board_compute_rs.wasm'), boardDestination);
  copyFileSync(path.join(target, 'wasm32-unknown-unknown/release/circuit_sim_rs.wasm'), simDestination);
}

const expected = expectedBuilds(process.env.AIR_EDA_BACKEND_SOURCE ?? path.join(root, 'backend'));
await verifyBuild(destination, expected.route, 'route');
await verifyBuild(boardDestination, expected.board, 'board');
await verifyBuild(simDestination, expected.sim, 'sim');
