"""Package a native local-web build from the exported public source."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]  # Installed under scripts/ in the public tree.


def notices(dest):
    library = ROOT / 'backend/api-rs/src/local/kicad'
    copy_licenses(library, dest / 'KiCad')
    copy_licenses(library.parent / 'registry', dest / 'air-eda-libraries')
    fonts = ROOT / 'backend/stroke-text-rs/data'
    for name in ('NOTICE.md', 'LICENSE-WHATWG', 'hershey/hershey.txt', 'kst32b/KST32B.MAN', 'kst32b/KST32B.RDM'):
        target = dest / 'fonts' / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(fonts / name, target)

    web = ROOT / 'frontend/web'
    lock = json.loads((web / 'package-lock.json').read_bytes())
    for name, info in lock['packages'].items():
        if not name or info.get('dev'):
            continue
        copy_licenses(web / name, dest / name)

    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--locked', '--format-version=1', '--features', 'api-rs/local-web',
    ], cwd=ROOT / 'backend'))
    for package in metadata['packages']:
        if package['source']:
            name = package['name'] + '-' + package['version']
            target = dest / 'crates' / name
            copy_licenses(Path(package['manifest_path']).parent, target)
            if not target.exists():
                supplement = name
                if package['name'] in ('winapi-i686-pc-windows-gnu', 'winapi-x86_64-pc-windows-gnu'):
                    supplement = 'winapi-gnu-' + package['version']
                copy_licenses(ROOT / 'third-party' / supplement, target)
            if not target.exists():
                raise RuntimeError(f'Missing license material for {name}')


def copy_licenses(source, dest):
    for file in source.rglob('*'):
        if file.is_file() and file.name.lower().startswith(('license', 'licence', 'notice', 'copying', 'copyright')):
            target = dest / file.relative_to(source)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(file, target)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('platform', choices=['linux-x64', 'windows-x64', 'macos-arm64', 'macos-x64'])
    parser.add_argument('binary', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    name = 'air-eda-' + args.platform
    exe = 'air-eda.exe' if args.platform == 'windows-x64' else 'air-eda'
    with tempfile.TemporaryDirectory() as tmp:
        bundle = Path(tmp) / name
        bundle.mkdir()
        shutil.copy2(args.binary, bundle / exe)
        for filename in ('LICENSE', 'LICENSE-MIT', 'LICENSE-APACHE', 'LICENSE-BRAND',
                         'NOTICE', 'ATTRIBUTION.md', 'THIRD-PARTY-LICENSES.txt'):
            shutil.copyfile(ROOT / filename, bundle / filename)
        notices(bundle / 'ThirdPartyNotices')
        archive = shutil.make_archive(str(args.output.resolve() / name),
                                      'gztar' if args.platform == 'linux-x64' else 'zip', tmp, name)
        print(archive)


if __name__ == '__main__':
    main()
