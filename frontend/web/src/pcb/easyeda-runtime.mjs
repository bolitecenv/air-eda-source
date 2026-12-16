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
  if (data.layers > 2) await checked(() => eda.pcb_Layer.setTheNumberOfCopperLayers(data.layers));
  if (data.layers && (await checked(() => eda.pcb_Layer.getTheNumberOfCopperLayers())) !== data.layers)
    throw Error('Copper layer count mismatch');
  if (data.spans?.length) {
    const current = await checked(() => eda.pcb_Drc.getCurrentRuleConfiguration());
    const rules = current.config?.Physics?.['Blind/Buried Via']?.blindVia;
    if (!Array.isArray(rules?.table) || rules.table.length)
      throw Error('Expected a new PCB with empty blind via rules');
    rules.table = data.spans.map((span, i) => ({ ...span, used: false, key: 'blind' + i, viaSizeRule: '' }));
    await checked(() => eda.pcb_Drc.overwriteCurrentRuleConfiguration(current.config));
    const updated = await checked(() => eda.pcb_Drc.getCurrentRuleConfiguration());
    const table = updated.config?.Physics?.['Blind/Buried Via']?.blindVia?.table;
    if (
      !data.spans.every((s) =>
        table?.some((r) => r.name === s.name && r.startLayer === s.startLayer && r.endLayer === s.endLayer),
      )
    )
      throw Error('Via layer rules were not applied');
  }
  const outline = eda.pcb_MathPolygon.createPolygon(data.outline);
  if (!outline) throw Error('Invalid board outline');
  await checked(() => eda.pcb_PrimitivePolyline.create('', 11, outline, 4, false));
  for (const args of data.holes) {
    args[13] = undefined;
    await checked(() => eda.pcb_PrimitivePad.create(...args));
  }
  for (const args of data.lines) await checked(() => eda.pcb_PrimitiveLine.create(...args));
  for (const args of data.arcs ?? []) await checked(() => eda.pcb_PrimitiveArc.create(...args));
  for (const args of data.vias ?? []) {
    const via = await checked(() => eda.pcb_PrimitiveVia.create(...args));
    if (args[5] === 1 && (via.getState_ViaType() !== 1 || via.getState_DesignRuleBlindViaName() !== args[6]))
      throw Error('Via span mismatch');
  }
  for (const [layer, net, path] of data.fills ?? []) {
    const polygon = eda.pcb_MathPolygon.createPolygon(path);
    if (!polygon) throw Error('Invalid copper contour');
    await checked(() => eda.pcb_PrimitiveFill.create(layer, polygon, net, 0, 0, false));
  }
  if (data.spans?.length) {
    const src = await checked(() => eda.sys_FileManager.getDocumentSource());
    // EasyEDA Pro 4.1.128 leaves SDK-created blind vias on the default span
    // until the native document is parsed. Do this before adding image resources.
    // Compare native records, ignoring volatile tickets and primitive IDs.
    const snapshot = (text) => {
      const records = [];
      for (const line of text.split('\n')) {
        if (!line.startsWith('{"type":"VIA",') && !line.startsWith('{"type":"RULE",')) continue;
        const sep = line.indexOf('||');
        const header = JSON.parse(line.slice(0, sep));
        if (header.type === 'RULE' && !header.id.includes('"BLIND"')) continue;
        const item = JSON.parse(line.slice(sep + 2, line.lastIndexOf('|')));
        if (header.type === 'RULE') {
          const content = item.ruleContext.blinds.content;
          if (
            !data.spans.every((s) =>
              content.some(
                (r) => r.name === s.name && r.staLayerId === s.startLayer && r.endLayerId === s.endLayer,
              ),
            )
          )
            throw Error('Native layer span mismatch');
          records.push(JSON.stringify(content));
        } else
          records.push(
            JSON.stringify([
              item.netName,
              item.centerX,
              item.centerY,
              item.holeDiameter,
              item.viaDiameter,
              item.viaType,
              item.ruleName,
            ]),
          );
      }
      if (records.length !== data.vias.length + 1) throw Error('Cannot verify native blind via records');
      return JSON.stringify(records.sort());
    };
    const before = snapshot(src);
    await checked(() => eda.sys_FileManager.setDocumentSource(src));
    const after = snapshot(await checked(() => eda.sys_FileManager.getDocumentSource()));
    if (before !== after) throw Error('Via geometry or layer pair changed after reload. Do not submit.');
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
  if (!(await active())) throw Error('Focus changed');
  const file = await eda.pcb_ManufactureData.getGerberFile(filename, true);
  if (!file) throw Error('Gerber export failed. Check via layer pairs.');
  if (!file.size) throw Error('Empty Gerber');
  await eda.sys_FileSystem.saveFile(file, filename + '.zip');
}
