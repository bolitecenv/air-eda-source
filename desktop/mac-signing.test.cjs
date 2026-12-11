const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');

const {
  assertCodesignDetails,
  getSigningConfig,
  isMachOFile,
  notarizeArtifact,
  parseNotarySubmissionOutput,
  stripElectronBuilderPrefix,
} = require('./mac-signing.cjs');

test('getSigningConfig returns disabled config when no signing env vars are set', () => {
  assert.deepEqual(getSigningConfig({}), { enabled: false, notarize: false });
});

test('getSigningConfig stays disabled when only workflow GITHUB_ENV helper vars are present', () => {
  assert.deepEqual(getSigningConfig({
    AIR_EDA_MAC_SIGN_ENABLED: '1',
    AIR_EDA_MAC_KEYCHAIN: '/tmp/signing.keychain-db',
    AIR_EDA_MAC_APP_IDENTITY: 'Developer ID Application: Example Developer (TEAMID1234)',
    AIR_EDA_MAC_PKG_IDENTITY: 'Developer ID Installer: Example Developer (TEAMID1234)',
    AIR_EDA_NOTARY_KEY_PATH: '/tmp/notary-authkey.p8',
    AIR_EDA_NOTARY_KEY_ID: 'KEY1234567',
    AIR_EDA_NOTARY_ISSUER_ID: '00000000-0000-0000-0000-000000000000',
  }), { enabled: false, notarize: false });
});

test('getSigningConfig requires both app and installer identities together', () => {
  assert.throws(
    () => getSigningConfig({ AIR_EDA_MAC_SIGN_IDENTITY: 'Developer ID Application: Test (TEAMID)' }),
    /Both AIR_EDA_MAC_SIGN_IDENTITY and AIR_EDA_MAC_INSTALLER_IDENTITY/,
  );
  assert.throws(
    () => getSigningConfig({ AIR_EDA_MAC_INSTALLER_IDENTITY: 'Developer ID Installer: Test (TEAMID)' }),
    /Both AIR_EDA_MAC_SIGN_IDENTITY and AIR_EDA_MAC_INSTALLER_IDENTITY/,
  );
});

test('getSigningConfig rejects notarization without signing identities or notary credentials', () => {
  assert.throws(
    () => getSigningConfig({ AIR_EDA_MAC_NOTARIZE: '1' }),
    /requires AIR_EDA_MAC_SIGN_IDENTITY and AIR_EDA_MAC_INSTALLER_IDENTITY/,
  );
  assert.throws(
    () => getSigningConfig({
      AIR_EDA_MAC_SIGN_IDENTITY: 'Developer ID Application: Test (TEAMID)',
      AIR_EDA_MAC_INSTALLER_IDENTITY: 'Developer ID Installer: Test (TEAMID)',
      AIR_EDA_MAC_NOTARIZE: 'true',
      AIR_EDA_NOTARY_KEY_PATH: '/tmp/key.p8',
    }),
    /requires AIR_EDA_NOTARY_KEY_PATH, AIR_EDA_NOTARY_KEY_ID, and AIR_EDA_NOTARY_ISSUER_ID/,
  );
});

test('getSigningConfig parses full signed and notarized config', () => {
  const config = getSigningConfig({
    AIR_EDA_MAC_SIGN_IDENTITY: 'Developer ID Application: Test (TEAMID)',
    AIR_EDA_MAC_INSTALLER_IDENTITY: 'Developer ID Installer: Test (TEAMID)',
    AIR_EDA_MAC_KEYCHAIN: '/tmp/signing.keychain-db',
    AIR_EDA_MAC_NOTARIZE: '1',
    AIR_EDA_NOTARY_KEY_PATH: '/tmp/AuthKey.p8',
    AIR_EDA_NOTARY_KEY_ID: 'KEY1234567',
    AIR_EDA_NOTARY_ISSUER_ID: '00000000-0000-0000-0000-000000000000',
  });
  assert.deepEqual(config, {
    enabled: true,
    appIdentity: 'Developer ID Application: Test (TEAMID)',
    installerIdentity: 'Developer ID Installer: Test (TEAMID)',
    keychain: '/tmp/signing.keychain-db',
    notarize: true,
    notaryKeyPath: '/tmp/AuthKey.p8',
    notaryKeyId: 'KEY1234567',
    notaryIssuerId: '00000000-0000-0000-0000-000000000000',
  });
});

test('stripElectronBuilderPrefix removes Apple certificate type prefixes', () => {
  assert.equal(
    stripElectronBuilderPrefix('Developer ID Application: Example Developer (TEAMID1234)'),
    'Example Developer (TEAMID1234)',
  );
  assert.equal(
    stripElectronBuilderPrefix('Developer ID Installer: Example Developer (TEAMID1234)'),
    'Example Developer (TEAMID1234)',
  );
  assert.equal(stripElectronBuilderPrefix('0123456789ABCDEF0123456789ABCDEF01234567'), '0123456789ABCDEF0123456789ABCDEF01234567');
});

test('isMachOFile distinguishes text files from Mach-O executables', async () => {
  const tempDir = await fs.mkdtemp(path.join(os.tmpdir(), 'air-eda-macho-test-'));
  try {
    const textFile = path.join(tempDir, 'script.js');
    await fs.writeFile(textFile, 'console.log("hello");\n', 'utf8');
    assert.deepEqual(await isMachOFile(textFile), { isMachO: false, isExecutable: false });

    if (process.platform === 'darwin') {
      assert.deepEqual(await isMachOFile('/usr/bin/true'), { isMachO: true, isExecutable: true });
    }
  } finally {
    await fs.rm(tempDir, { recursive: true, force: true });
  }
});

test('assertCodesignDetails validates Developer ID authority, timestamp, and CodeDirectory runtime flag', () => {
  const sampleValid = [
    'Executable=/Applications/AIR-eda.app/Contents/MacOS/AIR-eda',
    'CodeDirectory v=20500 size=403 flags=0x10000(runtime) hashes=2+7 location=embedded',
    'Authority=Developer ID Application: Example Developer (TEAMID1234)',
    'Authority=Developer ID Certification Authority',
    'Timestamp=Dec 11, 2026 at 19:04:33',
  ].join('\n');
  assert.doesNotThrow(() => assertCodesignDetails(sampleValid, 'AIR-eda'));

  const sampleMultiFlag = sampleValid.replace('flags=0x10000(runtime)', 'flags=0x10200(kill,runtime)');
  assert.doesNotThrow(() => assertCodesignDetails(sampleMultiFlag, 'AIR-eda'));

  const sampleNoRuntime = sampleValid.replace('flags=0x10000(runtime)', 'flags=0x0(none)');
  assert.throws(
    () => assertCodesignDetails(sampleNoRuntime, 'AIR-eda', { requireRuntime: true }),
    /Missing hardened runtime flag/,
  );
  assert.doesNotThrow(() => assertCodesignDetails(sampleNoRuntime, 'AIR-eda', { requireRuntime: false }));

  const sampleNoTimestamp = sampleValid.replace(/^Timestamp=.*\n?/m, '');
  assert.throws(
    () => assertCodesignDetails(sampleNoTimestamp, 'AIR-eda'),
    /Missing secure timestamp/,
  );

  const sampleWrongAuthority = sampleValid.replace(
    'Authority=Developer ID Application: Example Developer (TEAMID1234)',
    'Authority=Apple Development: Example',
  );
  assert.throws(
    () => assertCodesignDetails(sampleWrongAuthority, 'AIR-eda'),
    /Missing Developer ID Application authority/,
  );
});

test('parseNotarySubmissionOutput parses valid JSON and ignores non-JSON errors', () => {
  assert.deepEqual(
    parseNotarySubmissionOutput('{"id":"sub-123","status":"Accepted"}\n'),
    { id: 'sub-123', status: 'Accepted' },
  );
  assert.deepEqual(
    parseNotarySubmissionOutput('', '  {"id":"sub-456","status":"Invalid"}  '),
    { id: 'sub-456', status: 'Invalid' },
  );
  assert.equal(parseNotarySubmissionOutput('Error: HTTP 401 unauthorized'), null);
  assert.equal(parseNotarySubmissionOutput(''), null);
});

test('notarizeArtifact submits with --no-wait and survives transient poll network drops', async () => {
  const calls = [];
  let infoCalls = 0;
  const mockConfig = {
    notaryKeyPath: '/tmp/AuthKey.p8',
    notaryKeyId: 'KEY1234567',
    notaryIssuerId: '00000000-0000-0000-0000-000000000000',
  };
  const mockExec = async (cmd, args) => {
    calls.push([cmd, ...args]);
    if (args[1] === 'submit') {
      assert.ok(args.includes('--no-wait'));
      assert.ok(!args.includes('--wait'));
      return { stdout: JSON.stringify({ id: 'sub-001', message: 'Successfully uploaded file.' }), stderr: '' };
    }
    if (args[1] === 'info') {
      infoCalls += 1;
      if (infoCalls === 1) {
        return { stdout: JSON.stringify({ id: 'sub-001', status: 'In Progress' }), stderr: '' };
      }
      if (infoCalls === 2) {
        const err = new Error('NSURLErrorDomain Code=-1009');
        err.stderr = 'The Internet connection appears to be offline.';
        throw err;
      }
      return { stdout: JSON.stringify({ id: 'sub-001', status: 'Accepted' }), stderr: '' };
    }
    throw new Error(`Unexpected notarytool call: ${args.join(' ')}`);
  };

  const result = await notarizeArtifact('/tmp/AIR-eda.app.zip', mockConfig, {
    exec: mockExec,
    sleep: async () => {},
    pollIntervalMs: 1,
    maxWaitMs: 10000,
  });
  assert.deepEqual(result, { id: 'sub-001', status: 'Accepted' });
  assert.equal(calls.length, 4);
});

test('notarizeArtifact retries transient upload failures and succeeds', async () => {
  let submitAttempts = 0;
  const mockConfig = {
    notaryKeyPath: '/tmp/AuthKey.p8',
    notaryKeyId: 'KEY1234567',
    notaryIssuerId: '00000000-0000-0000-0000-000000000000',
  };
  const mockExec = async (cmd, args) => {
    if (args[1] === 'submit') {
      submitAttempts += 1;
      if (submitAttempts === 1) {
        const err = new Error('upload reset');
        err.stderr = 'Connection reset by peer';
        throw err;
      }
      return { stdout: JSON.stringify({ id: 'sub-002' }), stderr: '' };
    }
    if (args[1] === 'info') {
      return { stdout: JSON.stringify({ id: 'sub-002', status: 'Accepted' }), stderr: '' };
    }
    throw new Error(`Unexpected notarytool call: ${args.join(' ')}`);
  };

  const result = await notarizeArtifact('/tmp/app.dmg', mockConfig, {
    exec: mockExec,
    sleep: async () => {},
    pollIntervalMs: 1,
    maxWaitMs: 10000,
  });
  assert.equal(submitAttempts, 2);
  assert.deepEqual(result, { id: 'sub-002', status: 'Accepted' });
});

test('notarizeArtifact fetches notarytool log on Invalid status and throws', async () => {
  let fetchedLogFor = null;
  const mockConfig = {
    notaryKeyPath: '/tmp/AuthKey.p8',
    notaryKeyId: 'KEY1234567',
    notaryIssuerId: '00000000-0000-0000-0000-000000000000',
  };
  const mockExec = async (cmd, args) => {
    if (args[1] === 'submit') {
      return { stdout: JSON.stringify({ id: 'sub-003' }), stderr: '' };
    }
    if (args[1] === 'info') {
      return { stdout: JSON.stringify({ id: 'sub-003', status: 'Invalid' }), stderr: '' };
    }
    if (args[1] === 'log') {
      fetchedLogFor = args[2];
      return { stdout: JSON.stringify({ status: 'Invalid', issues: [] }), stderr: '' };
    }
    throw new Error(`Unexpected notarytool call: ${args.join(' ')}`);
  };

  await assert.rejects(
    () => notarizeArtifact('/tmp/bad.pkg', mockConfig, {
      exec: mockExec,
      sleep: async () => {},
      pollIntervalMs: 1,
      maxWaitMs: 10000,
    }),
    /Notarization failed for \/tmp\/bad\.pkg: status=Invalid id=sub-003/,
  );
  assert.equal(fetchedLogFor, 'sub-003');
});
