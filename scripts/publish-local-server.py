"""Publish already tested server packages at the exact verified public commit."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

PACKAGES = ('air-eda-desktop-linux-x64.deb', 'air-eda-desktop-macos-arm64.dmg',
            'air-eda-desktop-macos-x64.dmg', 'air-eda-desktop-macos-arm64.pkg', 'air-eda-desktop-macos-x64.pkg', 'air-eda-desktop-windows-x64.exe',
            'air-eda-linux-x64.tar.gz', 'air-eda-macos-arm64.zip',
            'air-eda-macos-x64.zip', 'air-eda-windows-x64.zip')


def lookup(endpoint):
    result = subprocess.run(['gh', 'api', endpoint], capture_output=True, text=True)
    if result.returncode == 0:
        return json.loads(result.stdout)
    if '(HTTP 404)' in result.stderr:
        return None
    raise RuntimeError(result.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('repo')
    parser.add_argument('tag')
    parser.add_argument('commit')
    parser.add_argument('assets', type=Path)
    parser.add_argument('--channel', required=True, choices=['stable', 'preview'])
    args = parser.parse_args()
    if not re.fullmatch(r'v\d+\.\d+\.\d+', args.tag) or not re.fullmatch(r'[a-f0-9]{40}', args.commit):
        raise ValueError('Expected a release tag and public commit SHA')
    if {p.name for p in args.assets.iterdir()} - {'SHA256SUMS'} != set(PACKAGES):
        raise ValueError('Expected the tested desktop installers and standalone server packages')
    files = [args.assets / name for name in PACKAGES]
    hashes = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in files}
    sums = args.assets / 'SHA256SUMS'
    sums.write_bytes(''.join(f'{digest}  {name}\n' for name, digest in hashes.items()).encode())
    files.append(sums)
    hashes[sums.name] = hashlib.sha256(sums.read_bytes()).hexdigest()

    endpoint = f'repos/{args.repo}'
    ref = lookup(f'{endpoint}/git/ref/tags/{args.tag}')
    if ref is None:
        subprocess.run(['gh', 'api', '-X', 'POST', endpoint + '/git/refs',
                        '-f', 'ref=refs/tags/' + args.tag, '-f', 'sha=' + args.commit], check=True)
    elif ref['object']['sha'] != args.commit or ref['object']['type'] != 'commit':
        raise ValueError('Existing public tag does not point directly at the verified public commit')

    def release(*cmd):
        subprocess.run(['gh', 'release', *cmd, '--repo', args.repo], check=True)

    def read_release():
        result = subprocess.run(['gh', 'release', 'view', args.tag, '--repo', args.repo,
                                 '--json', 'isDraft,assets'], capture_output=True, text=True)
        if result.returncode == 0:
            return json.loads(result.stdout)
        if result.stderr.strip() == 'release not found':
            return None
        raise RuntimeError(result.stderr)

    current = read_release()
    if current is None:
        notes = Path(__file__).resolve().parents[1] / 'docs' / 'releases' / (args.tag + '.md')
        body = notes.read_text(encoding='utf-8') if notes.is_file() else ''
        title = 'AIR-eda ' + args.tag
        if args.channel == 'stable' and body.startswith('## ' + title + ' LTS\n'):
            title += ' LTS'
        release('create', args.tag, '--verify-tag', '--target', args.commit, '--draft', '--title', title,
                '--notes', body + '\n' + 'Install AIR-eda Desktop using the EXE (Windows), PKG (macOS), or DEB (Linux). '
                'For the browser edition, extract the archive for your OS and run air-eda '
                '(air-eda.exe on Windows). The editor opens in your browser. macOS packages are Developer ID signed and notarized; Windows installers are not yet publisher-signed. SHA256SUMS lists the archive checksums.')
        current = read_release()
    if not current:
        raise RuntimeError('Cannot read the draft release')
    if current['isDraft']:
        release('upload', args.tag, *map(str, files), '--clobber')
        current = read_release()
    uploaded = {a['name']: a['digest'] for a in current['assets']}
    if uploaded != {name: 'sha256:' + value for name, value in hashes.items()}:
        raise ValueError('Release asset names or SHA-256 digests differ from the verified packages')
    if current['isDraft']:
        release('edit', args.tag, '--prerelease=' + str(args.channel == 'preview').lower(), '--draft=false')


if __name__ == '__main__':
    main()
