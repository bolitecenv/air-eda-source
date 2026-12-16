// Run on the target OS with the extracted, tested standalone server bundle.
const { build, Platform } = require('electron-builder');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const {
  getSigningConfig,
  notarizeAppBundle,
  signResourceBinaries,
  stripElectronBuilderPrefix,
  verifyAndNotarizeDistributables,
  verifyAppSignature,
} = require('./mac-signing.cjs');

async function main() {
  const [server, version, output, mcp = '../mcp-server'] = process.argv.slice(2);
  if (!server || !/^\d+\.\d+\.\d+$/.test(version) || !output) {
    throw new Error('Usage: node build.cjs <server-bundle-directory> <version> <output-directory> [built-mcp-directory]');
  }
  const exe = process.platform === 'win32' ? 'air-eda.exe' : 'air-eda';
  for (const name of [exe, 'LICENSE', 'LICENSE-MIT', 'LICENSE-APACHE', 'LICENSE-BRAND',
    'NOTICE', 'ATTRIBUTION.md', 'THIRD-PARTY-LICENSES.txt', 'ThirdPartyNotices']) {
    fs.accessSync(path.join(server, name));
  }
  for (const name of ['dist/index.js', 'dist/circuitSimWorker.js', 'generated/circuit-sim.wasm',
    'skills/air-eda-board-workflow/SKILL.md', 'node_modules/@modelcontextprotocol/server/package.json']) {
    fs.accessSync(path.join(mcp, name));
  }
  const macSigning = process.platform === 'darwin' ? getSigningConfig() : { enabled: false, notarize: false };
  if (macSigning.enabled && macSigning.keychain && !process.env.CSC_KEYCHAIN) {
    process.env.CSC_KEYCHAIN = macSigning.keychain;
  }
  const macEntitlements = path.join(__dirname, 'entitlements.mac.plist');
  const macConfig = macSigning.enabled
    ? {
        target: ['dmg', 'pkg'],
        category: 'public.app-category.productivity',
        identity: stripElectronBuilderPrefix(macSigning.appIdentity),
        forceCodeSigning: true,
        hardenedRuntime: true,
        gatekeeperAssess: false,
        entitlements: macEntitlements,
        entitlementsInherit: macEntitlements,
        timestamp: 'http://timestamp.apple.com/ts01',
        notarize: false,
        artifactName: 'air-eda-desktop-macos-${arch}.${ext}',
      }
    : {
        target: ['dmg', 'pkg'],
        category: 'public.app-category.productivity',
        identity: '-',
        hardenedRuntime: false,
        notarize: false,
        artifactName: 'air-eda-desktop-macos-${arch}.${ext}',
      };

  const { stampBundle } = await import(pathToFileURL(path.resolve(mcp, 'dist/skillBundle.js')).href);
  const hooks = macSigning.enabled
    ? {
        async afterSign(context) {
          if (context.electronPlatformName !== 'darwin') return;
          const appPath = path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`);
          await verifyAppSignature(appPath);
          if (macSigning.notarize) {
            await notarizeAppBundle(appPath, macSigning);
          }
        },
      }
    : {};

  await build({
    projectDir: __dirname,
    targets: Platform.current().createTarget(),
    publish: 'never',
    config: {
      appId: 'online.bolitec.air-eda.desktop',
      productName: 'AIR-eda',
      extraMetadata: { version, releaseChannel: require('./package.json').releaseChannel },
      directories: { output: path.resolve(output) },
      files: ['main.cjs', 'menus.json', 'preload.cjs', 'kicad-models.cjs', 'cloud.cjs', 'cloud-auth.cjs', 'updates.cjs', 'update-controller.cjs', 'mac-installation.cjs', 'package.json'],
      extraResources: [
        { from: path.resolve(server), to: 'server' },
        { from: path.resolve(mcp), to: 'mcp', filter: [
          'package.json', 'dist/**/*.js', 'generated/circuit-sim.wasm', 'skills/**/*',
        ] },
        { from: path.resolve(mcp, 'node_modules'), to: 'mcp/node_modules', filter: ['**/*', '!.bin/**/*'] },
      ],
      icon: path.join(__dirname, 'icon.png'),
      mac: macConfig,
      dmg: {
        background: path.join(__dirname, 'artwork/disk-image.png'),
        window: { width: 640, height: 392 },
        iconSize: 78, iconTextSize: 13,
        contents: [{ x: 167, y: 248 }, { x: 473, y: 248, type: 'link', path: '/Applications' }],
      },
      pkg: { background: { file: path.join(__dirname, 'artwork/package-background.png'), alignment: 'bottomleft', scaling: 'none' },
        welcome: path.join(__dirname, 'artwork/welcome.html'), installLocation: '/Applications', isRelocatable: false, isVersionChecked: true,
        overwriteAction: 'upgrade', allowAnywhere: false, allowCurrentUserHome: false, allowRootDirectory: true,
        identity: macSigning.enabled ? stripElectronBuilderPrefix(macSigning.installerIdentity) : null },
      async afterPack(context) {
        const mac = context.electronPlatformName === 'darwin';
        const appPath = path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`);
        const resources = mac ? path.join(appPath, 'Contents', 'Resources') : path.join(context.appOutDir, 'resources');
        stampBundle(path.resolve(mcp), path.join(resources, 'mcp'), version);
        if (mac && macSigning.enabled) await signResourceBinaries(appPath, macSigning);
      },
      ...hooks,
      nsis: { runAfterFinish: true, installerHeaderIcon: path.join(__dirname, 'artwork/installer.ico'),
        installerIcon: path.join(__dirname, 'artwork/installer.ico') },
      win: { target: 'nsis', artifactName: 'air-eda-desktop-windows-x64.exe' },
      linux: { target: 'deb', executableName: 'air-eda-desktop', category: 'Development',
        synopsis: 'Schematic capture and PCB layout',
        description: 'Design schematics and circuit boards on your computer. Open a local project or share designs with your AIR-eda team.',
        desktop: { entry: { GenericName: 'PCB editor', 'GenericName[ja]': '回路図・PCBエディタ',
          'Comment[ja]': '回路図と基板を設計し、チームとプロジェクトを共有できます。' } },
        maintainer: 'AIR-eda contributors <releases@users.noreply.github.com>',
        artifactName: 'air-eda-desktop-linux-x64.deb' },
    },
  });

  if (process.platform === 'darwin' && macSigning.enabled) {
    await verifyAndNotarizeDistributables(path.resolve(output), process.arch, macSigning);
  }
}

main().catch(error => { console.error(error); process.exit(1); });
