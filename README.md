# AIR-eda

[日本語](README.ja.md)

AIR-eda is a browser-based schematic and PCB editor that runs on your computer. This local edition stores projects and their revision history in a local SQLite database. [Project site and examples](https://bolitecenv.github.io/air-eda-source/)

## AIR-eda Desktop

Download the installer for your computer from [the desktop previews on GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases). The app opens the schematic and PCB editors in its own window and works offline.

| Platform | Installer | Install and launch |
| --- | --- | --- |
| Windows x64 | `air-eda-desktop-windows-x64.exe` | Run the installer, then open **AIR-eda** from Start. |
| macOS Apple Silicon | `air-eda-desktop-macos-arm64.pkg` | Run the package and open **AIR-eda** in Applications. |
| macOS Intel | `air-eda-desktop-macos-x64.pkg` | Run the package and open **AIR-eda** in Applications. |
| Ubuntu 22.04 x64 | `air-eda-desktop-linux-x64.deb` | Run `sudo apt install ./air-eda-desktop-linux-x64.deb` in the download folder, then open **AIR-eda** from Applications. |

If the browser edition is running, stop it with Ctrl+C before opening the desktop app. Both editions use the same project database and revision history. Closing the last desktop window stops its local server. The preview installers do not have Windows publisher signing or macOS Developer ID notarization.

### Run a board analysis

Open a local project, select **Analysis**, choose the calculation and its inputs, then run it. The desktop app starts its bundled solver on your computer for DC voltage drop, copper loss, thermal and electromagnetic analyses. Keep the app open during the calculation. Use **Analysis results** to reopen a saved result. When using the Web edition, connect the PC that will run the calculation first.

### Update the desktop app

For the first upgrade from a build without **AIR-eda について**, run the installer once. On macOS use the PKG to install at `/Applications/AIR-eda.app`. The update panel shows the running path and offers to move older AIR-eda bundles in your Applications folder into a backup and link their original locations to the installed app.

Open **AIR-eda について** on the home screen, or **AIR-eda 更新** in the application menu. The app checks GitHub Releases at startup. Choose stable releases or include previews, then download a newer installer for your platform. Once you have saved and returned home, choose **終了して更新する**. AIR-eda verifies the installer against GitHub’s SHA-256 digest before opening it. Complete the OS installer and reopen AIR-eda. Your projects and bundled MCP use the same locations after the upgrade. Preview Mac packages are not Developer ID signed or notarized.

### Work across the desktop and Web editions

Open **This PC** to resume a project, start the RC low-pass sample, or open an AIR-eda ZIP. The desktop home works offline. **Parts libraries** opens the KiCad library manager.

On the desktop project screen, choose **Log in** in the account area at the bottom left and sign in through your browser. **Save to My Cloud** creates a private project under your account and follows your cloud plan’s private-project allowance. Open the resulting link to edit it in the Web service. Use the desktop card to send changes or pull updates. The receiving edition checks its saved revision and keeps a checkpoint before replacement. If both copies changed, open My Cloud and copy the other version to this PC to review it separately.

**Publish** creates a separate public copy of the current design, including the parts it uses. Review the confirmation before publishing. Anyone with access to the public gallery can copy it. Copying a public design records the original author and link on this PC. Updating an existing cloud project requires a Web service with desktop transfer support.

### Connect Codex to the desktop app

1. Install the desktop preview with the **MCP** menu, open AIR-eda, and choose **MCP → Copy Codex settings (TOML)**.
2. Paste the block into your Codex user configuration (`~/.codex/config.toml`, or `%USERPROFILE%\.codex\config.toml` on Windows). Replace any previous `air-eda-local` block. Restart Codex.
3. Keep AIR-eda open and ask Codex to call `list_projects` on `air-eda-local`. It reads the same local projects as the editor.

Codex starts the MCP process over standard input/output using the runtime installed with AIR-eda. No separate Node.js installation or server command is required. Copy the settings again if you move the app or change its local API port. Other stdio clients can use **MCP → Copy connection settings (JSON)**.

## Install and run from GitHub Releases

For the standalone browser edition, choose your OS and CPU. The first command installs the latest release for your user account. The second starts the server. No Rust, Node.js, or administrator access is required. To update, stop the server with Ctrl+C and run the install command again.

### Windows x64 (PowerShell)

Install

```powershell
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
```

Run

```powershell
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

### Linux x64

Install

```sh
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
```

Run

```sh
"$HOME/.local/opt/air-eda/air-eda"
```

### macOS (Apple Silicon)

Install

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
```

Run

```sh
"$HOME/.local/opt/air-eda/air-eda"
```

### macOS (Intel)

Install

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-x64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
```

Run

```sh
"$HOME/.local/opt/air-eda/air-eda"
```

### Open the editor

The server opens the editor in your default browser. If it does not open automatically, visit the URL printed in the terminal (normally `http://127.0.0.1:18080/`). Keep the terminal open while editing. Press Ctrl+C to stop. [Release archives and SHA-256 checksums](https://github.com/bolitecenv/air-eda-source/releases/latest)

The server stores projects and revision history outside the installation folder, so you can replace the executable when updating. The default folder is `%LOCALAPPDATA%\AIR-eda` on Windows, `~/Library/Application Support/AIR-eda` on macOS, and `$XDG_DATA_HOME/AIR-eda` (usually `~/.local/share/AIR-eda`) on Linux. Set `AIR_EDA_DATA_DIR` to use another folder or an existing local edition data directory. Use `--no-browser` for terminal-only startup or `AIR_EDA_API_PORT` to change the default port (18080).

## Parts libraries

In the desktop library manager, open **This PC** and choose **Download all from AIR EDA** to install all missing symbol and footprint families. If interrupted, use the same button to resume.

Every new project can use the bundled resistor, capacitor and LED (0603 / 1608 metric) and two-pin vertical header (2.54 mm pitch) offline. In the schematic editor, choose **Add parts** and search for `Device:R`, `Device:C`, `Device:LED` or `Connector_Generic:Conn_01x02`. Each comes with an assigned PCB footprint.

Open **Parts libraries** from the project home. **このPC** lists installed AIR-eda records, including previously imported KiCad families and standalone footprints. Select a family or search by name or ID to see the symbol and its footprint. On desktop, **AIR-edaサーバー** browses the connected server’s catalog using your existing access. Select a part or a family to compare it with your local library. Add missing entries, or expand the changed fields before confirming an update. Referenced footprints are included. **プロジェクト内** lets you copy a project’s pinned definitions into the local library. These actions preserve saved project definitions.

Switch between **Symbols**, **Footprints** and **3D models** in the library manager. Search a model by filename or footprint and select its preview to rotate and zoom the STEP geometry. Official KiCad files are retrieved on demand. An unpinned external file reference is shown with its path.

The desktop app automatically imports the starter and Device packs from **air-eda-libraries** on first use, including offline. Under **Parts libraries → ライブラリーを追加** (Add library), choose an additional symbol or footprint family and select **Download and add**. The app downloads the versioned ZIP from GitHub Releases and verifies its SHA-256 before importing its definitions and footprint dependencies. Existing user records are preserved. **Refresh catalog** checks for newer compatible library releases. Official KiCad STEP files are fetched on demand from KiCad and verified separately. Each ZIP includes original sources, attribution and licenses. [AIR-eda Libraries releases](https://github.com/bolitecenv/air-eda-libraries/releases)

In the PCB editor, open **3D** to see the number and download size of the missing KiCad models. Choose **この基板のモデルを取得** to fetch just the models used on this board, or **今回はスキップ** to keep using the outline view. Enable **今後は必要なモデルを自動取得** to remember your choice on this device. The desktop app also looks for matching STEP files in your KiCad installation. Downloads come directly from the [official KiCad 3D repository](https://gitlab.com/kicad/libraries/kicad-packages3D) and are verified and cached in your browser or desktop profile. Project ZIPs carry each official model’s revision, path, SHA-256 and placement. Other users can fetch the same revision when they open the 3D view.

The KiCad library records, including their converted versions, carry **CC BY-SA 4.0 with the KiCad design exception**. AIR-eda's application licensing terms apply separately. The local projects screen provides the license offline. [Attribution and original sources](backend/api-rs/src/local/kicad/NOTICE.txt) · [KiCad license and design exception](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)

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
