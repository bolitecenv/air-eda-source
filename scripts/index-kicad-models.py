"""Build reference metadata only. Archive bytes are streamed, never shipped with AIR-eda.
Usage: python3 scripts/index-kicad-models.py [footprints|models] [optional pinned archive]
"""
import argparse
import hashlib
import json
import re
import tarfile
from pathlib import Path, PurePosixPath
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[1] / 'backend/api-rs/src/official_3d'
REVISIONS = {
    'footprints': ('kicad-footprints', 'e515f1c3213317d436e492c8c06620ef4caca84e'),
    'models': ('kicad-packages3D', 'd5db5cea003fe2b4b1c9b145f5fcbd5fdb48f8ca'),
}

def declaration(data):
    # Match direct children in the canonical pretty-printed 9.0 footprint files.
    blocks = re.findall(r'^\t\(model "[^"\n]+"[^\n]*\n.*?^\t\)', data, re.M | re.S)
    if len(blocks) != 1:
        return None
    block = blocks[0]
    match = re.match(r'\s*\(model "\$\{KICAD9_3DMODEL_DIR\}/([^"]+?)\.(?:wrl|step|stp)"', block, re.I)
    if not match or '(hide' in block:
        return None
    transforms = []
    for name, default in [('offset', 0), ('scale', 1), ('rotate', 0)]:
        xyz = re.search(r'\('+name+r'\s+\(xyz\s+([^()]+)\)', block)
        values = [float(v) for v in xyz[1].split()] if xyz else [default]*3
        if len(values) != 3:
            raise ValueError('Invalid model transform')
        transforms.append(values)
    row = [match[1]+'.step']
    if transforms != [[0]*3,[1]*3,[0]*3]:
        row.append(json.dumps(transforms, separators=(',',':')))
    return row

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kind', choices=REVISIONS)
    parser.add_argument('archive', nargs='?', type=Path)
    args = parser.parse_args()
    repo, rev = REVISIONS[args.kind]
    url = f'https://gitlab.com/kicad/libraries/{repo}/-/archive/{rev}/{repo}-{rev}.tar.gz'
    rows = []
    with (args.archive.open('rb') if args.archive else urlopen(url)) as stream, tarfile.open(fileobj=stream, mode='r|gz') as archive:
        for entry in archive:
            p = PurePosixPath(entry.name)
            if p.parts[0] != f'{repo}-{rev}':
                raise ValueError('Unexpected archive revision')
            if not entry.isfile() or len(p.parts) != 3:
                continue
            if args.kind == 'footprints' and p.suffix == '.kicad_mod':
                fields = declaration(archive.extractfile(entry).read().decode())
                if fields:
                    rows.append([p.parent.name.removesuffix('.pretty')+':'+p.stem, *fields])
            elif args.kind == 'models' and p.suffix.lower() in ('.step','.stp'):
                digest = hashlib.file_digest(archive.extractfile(entry),'sha256').hexdigest()
                rows.append([digest,str(entry.size),'/'.join(p.parts[1:])])
    if not rows:
        raise ValueError('Empty index')
    (ROOT / (args.kind+'.tsv')).write_text(''.join('\t'.join(row)+'\n' for row in sorted(rows)))
    print(args.kind,len(rows))

if __name__ == '__main__':
    main()
