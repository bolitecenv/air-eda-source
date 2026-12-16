import assert from 'node:assert/strict';

// Only public health metadata crosses the network, never a project or login.
export async function verifyProjectCompatibility(local, cloud) {
  const [desktop, server] = await Promise.all([local, cloud].map(async origin => {
    const response = await fetch(new URL('/health', origin), {
      cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(15000),
    });
    assert.ok(response.ok, 'Project compatibility check failed: ' + response.status);
    const { project_archive } = await response.json();
    assert.match(project_archive ?? '', /^[a-f0-9]{64}$/, 'Project archive fingerprint unavailable at ' + origin);
    return project_archive;
  }));
  assert.equal(desktop, server, 'Deploy the matching cloud archive reader before publishing Desktop.');
}
