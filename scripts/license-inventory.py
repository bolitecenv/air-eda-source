"""List locked dependency declarations, including build and platform variants."""
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
metadata = json.loads(subprocess.check_output([
    'cargo', 'metadata', '--locked', '--format-version=1', '--features', 'api-rs/local-web',
], cwd=ROOT / 'backend'))
print('project\tdependency\tversion\tlicense')
for package in sorted(metadata['packages'], key=lambda p: (p['name'], p['version'])):
    if package['source']:
        print('backend', package['name'], package['version'],
              package['license'] or package['license_file'] or 'UNKNOWN', sep='\t')
for directory in ('frontend/web', 'desktop', 'mcp-server', 'site'):
    lock = json.loads((ROOT / directory / 'package-lock.json').read_bytes())
    for path, package in sorted(lock['packages'].items()):
        if not path:
            continue
        name = package.get('name') or path.split('node_modules/')[-1]
        license_id = package.get('license')
        if (name, package['version']) == ('zod-to-ts', '1.2.0') and not license_id:
            # Verified in the npm tarball's LICENSE, absent in the lockfile.
            license_id = 'MIT'
        print(directory, name, package['version'], license_id or 'UNKNOWN', sep='\t')
