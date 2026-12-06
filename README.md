# AIR-eda

[日本語](README.ja.md)

AIR-eda is a browser-based schematic and PCB editor that runs on your computer. This local edition stores projects and their revision history in a local SQLite database. [Project site and examples](https://bolitecenv.github.io/air-eda-source/)

## Run the local server

Download the archive for your computer from [GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases).

| Platform | Archive |
| --- | --- |
| Windows (x64) | `air-eda-windows-x64.zip` |
| Linux (x64) | `air-eda-linux-x64.tar.gz` |
| macOS (Apple Silicon) | `air-eda-macos-arm64.zip` |
| macOS (Intel) | `air-eda-macos-x64.zip` |

Extract the archive. On Windows, run `air-eda.exe`. On Linux or macOS, open a terminal in the extracted folder and run `./air-eda`. The server opens the editor in your default browser and prints its local URL. Keep the server running while you edit. Press Ctrl+C in its terminal to stop it. Rust and Node.js are only needed when building from source.

The server stores projects and revision history outside the installation folder, so you can replace the executable when updating. The default folder is `%LOCALAPPDATA%\AIR-eda` on Windows, `~/Library/Application Support/AIR-eda` on macOS, and `$XDG_DATA_HOME/AIR-eda` (usually `~/.local/share/AIR-eda`) on Linux. Set `AIR_EDA_DATA_DIR` to use another folder or an existing local edition data directory. Use `--no-browser` for terminal-only startup or `AIR_EDA_API_PORT` to change the default port (18080).

## Run from source

Install Rust (including Cargo and rustup) and Node.js (including npm). From the repository root, start the API server in one terminal.

```sh
cd backend
cargo run --locked -p api-rs
```

Open a second terminal at the repository root and start the web editor.

```sh
rustup target add wasm32-unknown-unknown
cd frontend/web
npm ci
npm run dev
```

Open the [project dashboard](http://127.0.0.1:5174/), enter a project name, and create a project. Use the project's revision history to save a version with a comment.

The API listens on port 18080 by default and stores data in `backend/data-local/` when started as shown above. Set `AIR_EDA_DATA_DIR` to choose another location. To build the web editor for distribution, run `npm run build` in `frontend/web`.

## Try a sample project

### Two-stage RC low-pass filter

Download the [sample project](https://bolitecenv.github.io/air-eda-source/samples/rc-low-pass.air-eda.zip) or use `docs/samples/rc-low-pass.air-eda.zip` from this repository. Open the ZIP directly from the project dashboard. Each import creates an independent project.

The board has two resistors, two capacitors, and input and output connectors. The sample includes the final VOUT trace, added after the screenshots were taken. Its symbols and footprints were converted to AIR-eda format and are bundled with the project. [KiCad Libraries](https://www.kicad.org/libraries/license/)

### Metal detector

Import both project ZIPs from the [metal detector example](https://bolitecenv.github.io/air-eda-source/#metal-detector). Run the schematic simulation for each to compare the received voltage and phase at 150 kHz in air and with a copper ring 5 mm away. [Simulation conditions and results](docs/samples/metal-detector/README.md)

### RF low-pass filter

Compare the S21 response of a straight 50 Ω transmission line with that of a filter designed for 1 GHz. The sample includes the two-port simulation settings and electric-field overlays for the PCB at selected frequencies. [Two-port analysis example](docs/samples/rf-low-pass/README.md)

## Run the integration check

In `frontend/web`, run `npm ci` and then `npx playwright install chromium`. From the repository root, run `bash scripts/test-projects.sh`. The check builds the API, WebAssembly module, and web editor, edits and saves a board in a temporary database, then restarts the API and checks the board and its revision history.

## License

Individuals may use, modify, and redistribute AIR-eda on their own behalf, including commercially. Commercial use by companies requires separate permission. If you distribute a derivative or offer it as a service, identify AIR-eda as its source in a place users can find, such as the README or the application's About screen. See the [license terms](LICENSE) and the [bundled font notices](backend/stroke-text-rs/data/NOTICE.md).
