// Read matching official STEP files from the user's KiCad installation only.
const fs = require('node:fs/promises');
const path = require('node:path');
const { createHash } = require('node:crypto');

async function roots() {
  const candidates = [process.env.KICAD9_3DMODEL_DIR, process.env.KICAD10_3DMODEL_DIR, process.env.KISYS3DMOD];
  if (process.platform === 'darwin') candidates.push('/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels');
  if (process.platform === 'linux') candidates.push('/usr/share/kicad/3dmodels','/usr/local/share/kicad/3dmodels',
    '/app/share/kicad/3dmodels','/var/lib/flatpak/app/org.kicad.KiCad/current/active/files/share/kicad/3dmodels');
  if (process.platform === 'win32' && process.env.ProgramFiles) {
    const base = path.join(process.env.ProgramFiles, 'KiCad');
    for (const entry of await fs.readdir(base, { withFileTypes: true }).catch(() => [])) {
      if (entry.isDirectory()) candidates.push(path.join(base, entry.name,'share','kicad','3dmodels'));
    }
  }
  return candidates.filter(Boolean);
}
async function localStep(relative, digest, size) {
  if (typeof relative !== 'string' || relative.length > 512 || /[\\:\x00-\x1f]/.test(relative) ||
      !/^[^/]+\.3dshapes\/[^/]+\.(step|stp)$/i.test(relative) || !/^[a-f0-9]{64}$/.test(digest) ||
      !Number.isSafeInteger(size) || size < 1 || size > 128 * 1024 * 1024) return null;
  for (const candidate of await roots()) {
    try {
      const root = await fs.realpath(candidate);
      const file = await fs.realpath(path.join(root, relative));
      if (!file.startsWith(root + path.sep)) continue;
      const stat = await fs.stat(file);
      if (!stat.isFile() || stat.size !== size) continue;
      const bytes = await fs.readFile(file);
      if (createHash('sha256').update(bytes).digest('hex') === digest) return bytes;
    } catch { /* Optional installation or file is absent. */ }
  }
  return null;
}
module.exports = {localStep};
