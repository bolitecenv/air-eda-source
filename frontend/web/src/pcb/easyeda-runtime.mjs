// Serialized into the extension. Only operate on a newly created, focused PCB.
export async function createCoupon(eda, data, images, filename = 'AIR-Color-Aligned') {
  const uuid = await eda.dmt_Pcb.createPcb();
  if (!uuid) throw Error('Create a blank test project first');
  await eda.dmt_EditorControl.openDocument(uuid);
  const active = async () => (await eda.dmt_SelectControl.getCurrentDocumentInfo())?.uuid === uuid;
  for (let i = 0; i < 50 && !(await active()); i++) await new Promise((r) => setTimeout(r, 100));
  async function checked(fn) {
    if (!(await active())) throw Error('Test PCB is not focused');
    const item = await fn();
    if (!item) throw Error('EasyEDA operation failed. Discard the incomplete coupon.');
    return item;
  }
  if (data.layers === 4) await checked(() => eda.pcb_Layer.setTheNumberOfCopperLayers(4));
  if (data.layers && (await checked(() => eda.pcb_Layer.getTheNumberOfCopperLayers())) !== data.layers)
    throw Error('Copper layer count mismatch');
  const outline = eda.pcb_MathPolygon.createPolygon(data.outline);
  if (!outline) throw Error('Invalid board outline');
  await checked(() => eda.pcb_PrimitivePolyline.create('', 11, outline, 4, false));
  for (const args of data.holes) {
    args[13] = undefined;
    await checked(() => eda.pcb_PrimitivePad.create(...args));
  }
  for (const args of data.lines) await checked(() => eda.pcb_PrimitiveLine.create(...args));
  for (const args of data.arcs ?? []) await checked(() => eda.pcb_PrimitiveArc.create(...args));
  for (const args of data.vias ?? []) await checked(() => eda.pcb_PrimitiveVia.create(...args));
  for (const [layer, net, path] of data.fills ?? []) {
    const polygon = eda.pcb_MathPolygon.createPolygon(path);
    if (!polygon) throw Error('Invalid copper contour');
    await checked(() => eda.pcb_PrimitiveFill.create(layer, polygon, net, 0, 0, false));
  }
  const [x, y, w, h] = data.image;
  for (const [i, img] of images.entries()) {
    // EasyEDA mirrors layer 4 about the insertion X. Anchor the print view at the right edge.
    await checked(() =>
      eda.pcb_PrimitiveObject.create(
        3 + i,
        i ? x + w : x,
        y,
        img,
        w,
        h,
        0,
        false,
        i ? 'back.png' : 'front.png',
        true,
      ),
    );
  }
  const file = await checked(() => eda.pcb_ManufactureData.getGerberFile(filename, true));
  if (!file.size) throw Error('Empty Gerber');
  await eda.sys_FileSystem.saveFile(file, filename + '.zip');
}
