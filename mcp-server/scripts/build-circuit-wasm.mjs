// Build backend/circuit-sim-rs to WebAssembly into generated/circuit-sim.wasm
// and refuse a stale file. With AIR_EDA_WASM_PREBUILT=1 the file must already
// be there (release builds copy it in) and is only verified.
// Setup: rustup target add wasm32-unknown-unknown.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expectedBuilds, verifyBuild } from "../../frontend/web/scripts/wasm-build-id.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const backend = process.env.AIR_EDA_BACKEND_SOURCE ?? path.join(root, "backend");
const destination = fileURLToPath(new URL("../generated/circuit-sim.wasm", import.meta.url));

if (process.env.AIR_EDA_WASM_PREBUILT === "1") {
  if (!existsSync(destination)) throw new Error("Prebuilt generated/circuit-sim.wasm is missing");
} else {
  execFileSync("cargo", ["build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "-p", "circuit-sim-rs", "--lib"], {
    cwd: backend, stdio: ["ignore", "inherit", "inherit"],
  });
  const target = process.env.CARGO_TARGET_DIR ? path.resolve(backend, process.env.CARGO_TARGET_DIR) : path.join(backend, "target");
  mkdirSync(path.dirname(destination), { recursive: true });
  copyFileSync(path.join(target, "wasm32-unknown-unknown/release/circuit_sim_rs.wasm"), destination);
}

await verifyBuild(destination, expectedBuilds(backend).sim, "sim");
