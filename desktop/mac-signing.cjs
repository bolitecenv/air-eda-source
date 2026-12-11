const { execFile } = require('node:child_process');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { promisify } = require('node:util');

const execFileAsync = promisify(execFile);

const MACHO_MAGICS = new Set([
  0xfeedface, // MH_MAGIC
  0xcefaedfe, // MH_CIGAM
  0xfeedfacf, // MH_MAGIC_64
  0xcffaedfe, // MH_CIGAM_64
  0xcafebabe, // FAT_MAGIC (note: shares magic with Java class; confirmed with /usr/bin/file)
  0xbebafeca, // FAT_CIGAM
  0xcafebabf, // FAT_MAGIC_64
  0xbfbafeca, // FAT_CIGAM_64
]);

function isTruthyEnv(value) {
  return value === '1' || value === 'true';
}

function trimEnv(value) {
  return typeof value === 'string' ? value.trim() : '';
}

function stripElectronBuilderPrefix(identity) {
  return String(identity || '')
    .trim()
    .replace(/^(Developer ID Application|Developer ID Installer|3rd Party Mac Developer Application|3rd Party Mac Developer Installer):\s*/u, '');
}

/**
 * Parse macOS signing and notarization configuration from environment variables.
 */
function getSigningConfig(env = process.env) {
  const appIdentity = trimEnv(env.AIR_EDA_MAC_SIGN_IDENTITY);
  const installerIdentity = trimEnv(env.AIR_EDA_MAC_INSTALLER_IDENTITY);
  const keychain = trimEnv(env.AIR_EDA_MAC_KEYCHAIN);
  const notarize = isTruthyEnv(trimEnv(env.AIR_EDA_MAC_NOTARIZE));
  const notaryKeyPath = trimEnv(env.AIR_EDA_NOTARY_KEY_PATH);
  const notaryKeyId = trimEnv(env.AIR_EDA_NOTARY_KEY_ID);
  const notaryIssuerId = trimEnv(env.AIR_EDA_NOTARY_ISSUER_ID);

  if (!appIdentity && !installerIdentity) {
    if (notarize) {
      throw new Error('AIR_EDA_MAC_NOTARIZE requires AIR_EDA_MAC_SIGN_IDENTITY and AIR_EDA_MAC_INSTALLER_IDENTITY.');
    }
    return { enabled: false, notarize: false };
  }

  if (!appIdentity || !installerIdentity) {
    throw new Error('Both AIR_EDA_MAC_SIGN_IDENTITY and AIR_EDA_MAC_INSTALLER_IDENTITY must be set together.');
  }

  if (notarize && (!notaryKeyPath || !notaryKeyId || !notaryIssuerId)) {
    throw new Error('AIR_EDA_MAC_NOTARIZE requires AIR_EDA_NOTARY_KEY_PATH, AIR_EDA_NOTARY_KEY_ID, and AIR_EDA_NOTARY_ISSUER_ID.');
  }

  return {
    enabled: true,
    appIdentity,
    installerIdentity,
    keychain: keychain || undefined,
    notarize,
    notaryKeyPath: notaryKeyPath || undefined,
    notaryKeyId: notaryKeyId || undefined,
    notaryIssuerId: notaryIssuerId || undefined,
  };
}

function getNotaryCredentials(env = process.env) {
  const notaryKeyPath = trimEnv(env.AIR_EDA_NOTARY_KEY_PATH);
  const notaryKeyId = trimEnv(env.AIR_EDA_NOTARY_KEY_ID);
  const notaryIssuerId = trimEnv(env.AIR_EDA_NOTARY_ISSUER_ID);
  if (!notaryKeyPath || !notaryKeyId || !notaryIssuerId) {
    throw new Error('AIR_EDA_NOTARY_KEY_PATH, AIR_EDA_NOTARY_KEY_ID, and AIR_EDA_NOTARY_ISSUER_ID are required.');
  }
  return { notaryKeyPath, notaryKeyId, notaryIssuerId };
}

async function runTool(command, args, options = {}) {
  try {
    return await execFileAsync(command, args, { maxBuffer: 16 * 1024 * 1024, ...options });
  } catch (error) {
    const details = [error.stdout, error.stderr].filter(Boolean).join('\n').trim();
    const message = details ? `${command} ${args[0] || ''} failed: ${details}` : error.message;
    throw new Error(message, { cause: error });
  }
}

/**
 * Inspect whether a regular file is a Mach-O binary and whether it is an executable.
 */
async function isMachOFile(filePath) {
  const handle = await fs.open(filePath, 'r');
  let magic;
  try {
    const buffer = Buffer.alloc(4);
    const { bytesRead } = await handle.read(buffer, 0, 4, 0);
    if (bytesRead < 4) return { isMachO: false, isExecutable: false };
    magic = buffer.readUInt32BE(0);
  } finally {
    await handle.close();
  }

  if (!MACHO_MAGICS.has(magic)) {
    return { isMachO: false, isExecutable: false };
  }

  const { stdout } = await runTool('/usr/bin/file', ['-b', '--', filePath]);
  const description = stdout.trim();
  const firstLine = description.split('\n')[0] || '';
  if (!/Mach-O/.test(description)) {
    return { isMachO: false, isExecutable: false };
  }
  return { isMachO: true, isExecutable: /\bexecutable\b/.test(firstLine) };
}

/**
 * Recursively find Mach-O files under rootDir, skipping symlinks.
 */
async function findMachOFiles(rootDir) {
  const results = [];

  async function walk(currentDir) {
    const entries = await fs.readdir(currentDir, { withFileTypes: true });
    for (const entry of entries) {
      if (entry.isSymbolicLink()) continue;
      const fullPath = path.join(currentDir, entry.name);
      if (entry.isDirectory()) {
        await walk(fullPath);
      } else if (entry.isFile()) {
        const info = await isMachOFile(fullPath);
        if (info.isMachO) {
          results.push({ path: fullPath, isExecutable: info.isExecutable });
        }
      }
    }
  }

  await walk(rootDir);
  results.sort((a, b) => a.path.localeCompare(b.path));
  return results;
}

/**
 * Sign a standalone Mach-O binary with Hardened Runtime and a secure timestamp.
 */
async function signBinary(filePath, { appIdentity, keychain }) {
  const args = ['--force', '--sign', appIdentity, '--options', 'runtime', '--timestamp'];
  if (keychain) args.push('--keychain', keychain);
  args.push(filePath);
  await runTool('/usr/bin/codesign', args);
}

/**
 * Sign all Mach-O binaries inside Contents/Resources (such as server/air-eda and native addons).
 */
async function signResourceBinaries(appPath, config) {
  const resourcesDir = path.join(appPath, 'Contents', 'Resources');
  let stat;
  try {
    stat = await fs.stat(resourcesDir);
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
  if (!stat.isDirectory()) return [];

  const machOs = await findMachOFiles(resourcesDir);
  for (const entry of machOs) {
    await signBinary(entry.path, config);
  }
  return machOs.map(entry => entry.path);
}

/**
 * Validate parsed `codesign -dvv` output for Developer ID authority, timestamp, and hardened runtime.
 */
function assertCodesignDetails(info, filePath, { requireRuntime = true } = {}) {
  if (!/^Authority=Developer ID Application:/m.test(info)) {
    throw new Error(`Missing Developer ID Application authority on ${filePath}`);
  }
  if (!/^Timestamp=/m.test(info)) {
    throw new Error(`Missing secure timestamp on ${filePath}`);
  }
  if (requireRuntime) {
    if (!/^CodeDirectory\b.*\bflags=0x[0-9a-f]+\([^)]*\bruntime\b[^)]*\)/mi.test(info)) {
      throw new Error(`Missing hardened runtime flag on executable ${filePath}`);
    }
  }
}

/**
 * Verify a Mach-O binary carries a valid Developer ID Application signature and timestamp.
 */
async function verifyBinarySignature(filePath, { requireRuntime = true } = {}) {
  await runTool('/usr/bin/codesign', ['--verify', '--strict', '--verbose=2', filePath]);
  const { stdout, stderr } = await runTool('/usr/bin/codesign', ['-dvv', filePath]);
  assertCodesignDetails(`${stdout}\n${stderr}`, filePath, { requireRuntime });
}

/**
 * Verify the .app bundle signature deeply and check every Mach-O file inside it.
 */
async function verifyAppSignature(appPath) {
  await runTool('/usr/bin/codesign', ['--verify', '--deep', '--strict', '--verbose=2', appPath]);
  const machOs = await findMachOFiles(appPath);
  if (machOs.length === 0) {
    throw new Error(`No Mach-O binaries found inside ${appPath}`);
  }
  for (const entry of machOs) {
    await verifyBinarySignature(entry.path, { requireRuntime: entry.isExecutable });
  }
}

/**
 * Parse JSON output from `xcrun notarytool submit --output-format json`, returning null if invalid.
 */
function parseNotarySubmissionOutput(stdout, stderr = '') {
  for (const raw of [stdout, stderr]) {
    const trimmed = typeof raw === 'string' ? raw.trim() : '';
    if (!trimmed) continue;
    try {
      const parsed = JSON.parse(trimmed);
      if (parsed && typeof parsed === 'object') return parsed;
    } catch {
      // Ignore non-JSON output and try next stream.
    }
  }
  return null;
}

function notaryAuthArgs(config) {
  return ['--key', config.notaryKeyPath, '--key-id', config.notaryKeyId, '--issuer', config.notaryIssuerId];
}

async function fetchNotaryLog(submissionId, authArgs, { exec = execFileAsync, sleep = delay } = {}) {
  for (let attempt = 0; attempt < 3; attempt += 1) {
    try {
      const logResult = await exec(
        '/usr/bin/xcrun',
        ['notarytool', 'log', submissionId, ...authArgs],
        { maxBuffer: 16 * 1024 * 1024 },
      );
      process.stderr.write(`notarytool log (${submissionId}):\n${logResult.stdout || ''}\n${logResult.stderr || ''}\n`);
      return;
    } catch (logError) {
      if (attempt === 2) {
        process.stderr.write(`Failed to fetch notarytool log (${submissionId}): ${logError.message}\n`);
        return;
      }
      await sleep(5000);
    }
  }
}

/**
 * Submit an artifact to Apple notarytool (--no-wait) and poll `notarytool info` with network retry tolerance.
 */
async function notarizeArtifact(
  filePath,
  config,
  {
    exec = execFileAsync,
    sleep = delay,
    pollIntervalMs = 15000,
    maxWaitMs = 45 * 60 * 1000,
    maxUploadAttempts = 3,
    maxConsecutivePollErrors = 10,
  } = {},
) {
  const authArgs = notaryAuthArgs(config);
  const uploadRetryDelaysMs = [10000, 20000];
  let submissionId = null;
  let lastSubmitFailure = null;

  for (let attempt = 0; attempt < maxUploadAttempts; attempt += 1) {
    let stdout = '';
    let stderr = '';
    let submitError = null;
    try {
      ({ stdout, stderr } = await exec(
        '/usr/bin/xcrun',
        ['notarytool', 'submit', filePath, ...authArgs, '--no-wait', '--output-format', 'json'],
        { maxBuffer: 16 * 1024 * 1024 },
      ));
    } catch (error) {
      submitError = error;
      stdout = error.stdout || '';
      stderr = error.stderr || '';
    }

    const result = parseNotarySubmissionOutput(stdout, stderr);
    if (result?.id) {
      submissionId = result.id;
      break;
    }

    const details = [stdout, stderr].filter(Boolean).join('\n').trim() || (submitError ? submitError.message : 'empty output');
    lastSubmitFailure = new Error(
      `Failed to submit ${filePath} for notarization: ${details}`,
      submitError ? { cause: submitError } : undefined,
    );
    if (attempt < maxUploadAttempts - 1) {
      process.stderr.write(`notarytool submit attempt ${attempt + 1}/${maxUploadAttempts} failed for ${filePath}; retrying...\n`);
      await sleep(uploadRetryDelaysMs[attempt] ?? 20000);
    }
  }

  if (!submissionId) {
    throw lastSubmitFailure || new Error(`Failed to submit ${filePath} for notarization.`);
  }

  const startTime = Date.now();
  let consecutivePollErrors = 0;

  while (Date.now() - startTime <= maxWaitMs) {
    let info = null;
    let pollError = null;
    try {
      const { stdout, stderr } = await exec(
        '/usr/bin/xcrun',
        ['notarytool', 'info', submissionId, ...authArgs, '--output-format', 'json'],
        { maxBuffer: 16 * 1024 * 1024 },
      );
      info = parseNotarySubmissionOutput(stdout, stderr);
      if (!info) {
        pollError = new Error(`Unexpected notarytool info output for ${submissionId}: ${[stdout, stderr].filter(Boolean).join('\n').trim() || 'empty output'}`);
      }
    } catch (error) {
      pollError = error;
    }

    if (pollError) {
      consecutivePollErrors += 1;
      process.stderr.write(
        `notarytool info poll error (${consecutivePollErrors}/${maxConsecutivePollErrors}) for ${submissionId}: ${pollError.message}\n`,
      );
      if (consecutivePollErrors >= maxConsecutivePollErrors) {
        throw new Error(
          `Failed polling notarization status for ${filePath} (id=${submissionId}): ${pollError.message}`,
          { cause: pollError },
        );
      }
      await sleep(pollIntervalMs);
      continue;
    }

    consecutivePollErrors = 0;

    if (info.status === 'Accepted') {
      return info;
    }

    if (!info.status || info.status === 'In Progress') {
      await sleep(pollIntervalMs);
      continue;
    }

    await fetchNotaryLog(submissionId, authArgs, { exec, sleep });
    throw new Error(`Notarization failed for ${filePath}: status=${info.status} id=${submissionId}`);
  }

  throw new Error(`Notarization timed out for ${filePath} after ${maxWaitMs}ms (id=${submissionId})`);
}

async function stapleAndValidate(filePath) {
  const retryDelaysMs = [5000, 10000, 20000];
  for (let attempt = 0; ; attempt += 1) {
    try {
      await runTool('/usr/bin/xcrun', ['stapler', 'staple', filePath]);
      break;
    } catch (error) {
      if (attempt >= retryDelaysMs.length) throw error;
      await delay(retryDelaysMs[attempt]);
    }
  }
  await runTool('/usr/bin/xcrun', ['stapler', 'validate', filePath]);
}

/**
 * Zip, notarize, and staple a signed .app bundle before packaging into DMG/PKG.
 */
async function notarizeAppBundle(appPath, config) {
  const tempDir = await fs.mkdtemp(path.join(os.tmpdir(), 'air-eda-notarize-app-'));
  const zipPath = path.join(tempDir, `${path.basename(appPath)}.zip`);
  try {
    await runTool('/usr/bin/ditto', ['-c', '-k', '--keepParent', appPath, zipPath]);
    await notarizeArtifact(zipPath, config);
  } finally {
    await fs.rm(tempDir, { recursive: true, force: true });
  }
  await stapleAndValidate(appPath);
}

/**
 * Verify DMG/PKG signatures (signing DMG with timestamp if needed), then notarize, staple, and assess via spctl.
 */
async function verifyAndNotarizeDistributables(outputDir, arch, config) {
  const dmgPath = path.join(outputDir, `air-eda-desktop-macos-${arch}.dmg`);
  const pkgPath = path.join(outputDir, `air-eda-desktop-macos-${arch}.pkg`);

  let dmgSigned = false;
  try {
    await runTool('/usr/bin/codesign', ['--verify', '--verbose=2', dmgPath]);
    const { stdout, stderr } = await runTool('/usr/bin/codesign', ['-dvv', dmgPath]);
    const info = `${stdout}\n${stderr}`;
    dmgSigned = /^Authority=Developer ID Application:/m.test(info) && /^Timestamp=/m.test(info);
  } catch {
    dmgSigned = false;
  }

  if (!dmgSigned) {
    const args = ['--force', '--sign', config.appIdentity, '--timestamp'];
    if (config.keychain) args.push('--keychain', config.keychain);
    args.push(dmgPath);
    await runTool('/usr/bin/codesign', args);
  }
  await verifyBinarySignature(dmgPath, { requireRuntime: false });

  const { stdout: pkgSigOut } = await runTool('/usr/sbin/pkgutil', ['--check-signature', pkgPath]);
  if (
    !pkgSigOut.includes('signed by a developer certificate issued by Apple for distribution') ||
    !pkgSigOut.includes('Developer ID Installer:')
  ) {
    throw new Error(`PKG signature check failed for ${pkgPath}:\n${pkgSigOut}`);
  }

  if (config.notarize) {
    const notarizations = await Promise.allSettled([
      notarizeArtifact(dmgPath, config),
      notarizeArtifact(pkgPath, config),
    ]);
    const failures = notarizations
      .filter(result => result.status === 'rejected')
      .map(result => result.reason?.message || String(result.reason));
    if (failures.length > 0) {
      throw new Error(failures.join('\n'));
    }
    await stapleAndValidate(dmgPath);
    await stapleAndValidate(pkgPath);
    await runTool('/usr/sbin/spctl', ['-a', '-t', 'open', '--context', 'context:primary-signature', '-v', dmgPath]);
    await runTool('/usr/sbin/spctl', ['-a', '-vv', '-t', 'install', pkgPath]);
  }
}

async function runCli(argv) {
  const [command, targetPath] = argv;
  if (!command || !targetPath) {
    throw new Error('Usage: node desktop/mac-signing.cjs <sign-binary|notarize-zip> <path>');
  }

  if (command === 'sign-binary') {
    const appIdentity = trimEnv(process.env.AIR_EDA_MAC_SIGN_IDENTITY);
    if (!appIdentity) {
      throw new Error('AIR_EDA_MAC_SIGN_IDENTITY is required for sign-binary.');
    }
    const keychain = trimEnv(process.env.AIR_EDA_MAC_KEYCHAIN) || undefined;
    await signBinary(targetPath, { appIdentity, keychain });
    await verifyBinarySignature(targetPath, { requireRuntime: true });
    return;
  }

  if (command === 'notarize-zip') {
    const creds = getNotaryCredentials();
    await notarizeArtifact(targetPath, creds);
    return;
  }

  throw new Error(`Unknown command: ${command}`);
}

if (require.main === module) {
  runCli(process.argv.slice(2)).catch(error => {
    console.error(error);
    process.exit(1);
  });
}

module.exports = {
  assertCodesignDetails,
  parseNotarySubmissionOutput,
  stripElectronBuilderPrefix,
  getSigningConfig,
  isMachOFile,
  findMachOFiles,
  signBinary,
  signResourceBinaries,
  verifyBinarySignature,
  verifyAppSignature,
  notarizeArtifact,
  stapleAndValidate,
  notarizeAppBundle,
  verifyAndNotarizeDistributables,
};
