// Print proof only. The bottom view is already reflected in the SVG.
export async function proof(svg: SVGSVGElement, format: 'svg' | 'png' | 'pdf', dpi: number) {
  const xml = new XMLSerializer().serializeToString(svg);
  const file = new Blob([xml], { type: 'image/svg+xml' });
  if (format === 'svg') return file;
  const { width, height } = svg.viewBox.baseVal;
  const canvas = document.createElement('canvas');
  const w = Math.ceil((width * dpi) / 254),
    h = Math.ceil((height * dpi) / 254);
  if (w * h > 32000000 || Math.max(w, h) > 16384) throw Error('silk.limit');
  canvas.width = w;
  canvas.height = h;
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const ctx = canvas.getContext('2d')!;
    if (format === 'pdf') {
      ctx.fillStyle = 'white';
      ctx.fillRect(0, 0, w, h);
    }
    ctx.drawImage(img, 0, 0, w, h);
    const pixels = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(Error('silk.limit'))),
        format === 'pdf' ? 'image/jpeg' : 'image/png',
        0.98,
      ),
    );
    return format === 'png' ? pixels : pdf(pixels, w, h, (width * 72) / 254, (height * 72) / 254);
  } finally {
    URL.revokeObjectURL(url);
  }
}
// A single, exact-size page with a DeviceRGB JPEG. Byte offsets are Blob sizes.
function pdf(image: Blob, w: number, h: number, x: number, y: number) {
  const data: Blob[] = [];
  const offsets: number[] = [];
  let size = 0;
  function add(...parts: BlobPart[]) {
    const b = new Blob(parts);
    size += b.size;
    data.push(b);
  }
  function obj(...parts: BlobPart[]) {
    offsets.push(size);
    add(offsets.length + ' 0 obj\n', ...parts, '\nendobj\n');
  }
  add('%PDF-1.4\n%âãÏÓ\n');
  obj('<< /Type /Catalog /Pages 2 0 R >>');
  obj('<< /Type /Pages /Count 1 /Kids [3 0 R] >>');
  obj(
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${x} ${y}] /Resources << /XObject << /Im 4 0 R >> >> /Contents 5 0 R >>`,
  );
  obj(
    `<< /Type /XObject /Subtype /Image /Width ${w} /Height ${h} /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /DCTDecode /Length ${image.size} >>\nstream\n`,
    image,
    '\nendstream',
  );
  const command = `q ${x} 0 0 ${y} 0 0 cm /Im Do Q\n`;
  obj(`<< /Length ${command.length} >>\nstream\n${command}endstream`);
  const start = size;
  add(
    'xref\n0 6\n0000000000 65535 f \n',
    ...offsets.map((n) => String(n).padStart(10, '0') + ' 00000 n \n'),
    `trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`,
  );
  return new Blob(data, { type: 'application/pdf' });
}
