import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createCoupon, coupon } from './easyeda-coupon.mjs';

test('refuse an unreviewed coupon before generating an extension', () => {
  assert.throws(() => coupon({}, [], [], { revision: 'other' }), /revision/);
});

test('color export uses right-anchored bottom print and stops if focus changes', async () => {
  const images = [], files = [];
  let focus = 'new';
  const eda = {
    dmt_Pcb: { createPcb: () => 'new' },
    dmt_EditorControl: { openDocument: () => {} },
    dmt_SelectControl: { getCurrentDocumentInfo: () => ({ uuid: focus }) },
    pcb_MathPolygon: { createPolygon: () => ({}) },
    pcb_PrimitivePolyline: { create: () => ({}) },
    pcb_PrimitiveObject: { create: (...args) => images.push(args) },
    pcb_ManufactureData: { getGerberFile: (_, color) => color && { size: 1 } },
    sys_FileSystem: { saveFile: (_, name) => files.push(name) },
  };
  const data = { image: [1, 2, 3, 4], holes: [], lines: [] };
  await createCoupon(eda, data, ['front', 'back']);
  assert.deepEqual(images.map(args => args.slice(0, 8)), [
    [3, 1, 2, 'front', 3, 4, 0, false],
    [4, 4, 2, 'back', 3, 4, 0, false],
  ]);
  assert.deepEqual(files, ['AIR-Color-Aligned.zip']);
  eda.pcb_PrimitivePolyline.create = () => (focus = 'other');
  await assert.rejects(createCoupon(eda, data, ['front', 'back']), /focused/);
  assert.equal(images.length, 2);
  assert.equal(files.length, 1);
});

test('HDI requires matching native layer pairs and unchanged holes after reparse', async () => {
  const span = {name:'1-2', startLayer:1, endLayer:15};
  const config = {Physics:{'Blind/Buried Via':{blindVia:{table:[]}}}};
  const record = (type, id, item) => JSON.stringify({type,id})+'||'+JSON.stringify(item)+'|';
  const source = (holeDiameter) => [
    record('RULE','["RULE","BLIND","blindVia"]',{ruleContext:{blinds:{content:[{name:'1-2',staLayerId:1,endLayerId:15}]}}}),
    record('VIA','v',{ruleName:'1-2',viaType:'BLIND',holeDiameter}),
  ].join('\n');
  let text=source(4);
  let saved=0;
  const eda={
    dmt_Pcb:{createPcb:()=> 'new'},
    dmt_EditorControl:{openDocument:()=>{}},
    dmt_SelectControl:{getCurrentDocumentInfo:()=>({uuid:'new'})},
    pcb_Drc:{getCurrentRuleConfiguration:()=>({config}),overwriteCurrentRuleConfiguration:()=>true},
    pcb_MathPolygon:{createPolygon:()=>({})},
    pcb_PrimitivePolyline:{create:()=>({})},
    pcb_PrimitiveVia:{create:()=>({getState_ViaType:()=>1,getState_DesignRuleBlindViaName:()=>'1-2'})},
    sys_FileManager:{getDocumentSource:()=>text,setDocumentSource:()=>{text=source(5);return true}},
    pcb_ManufactureData:{getGerberFile:()=>({size:1})},
    sys_FileSystem:{saveFile:()=>saved++},
  };
  const data={spans:[span],vias:[['NET',0,0,4,10,1,'1-2']],holes:[],lines:[],image:[0,0,1,1]};
  await assert.rejects(createCoupon(eda,data,[]),/changed after reload/);
  assert.equal(saved,0);
  assert.deepEqual(config.Physics['Blind/Buried Via'].blindVia.table[0].endLayer,15);
  await assert.rejects(createCoupon(eda,data,[]),/empty blind via rules/);
});
