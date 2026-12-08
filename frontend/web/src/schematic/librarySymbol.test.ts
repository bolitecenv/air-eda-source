import { expect, it } from 'vitest';
import { librarySymbolGraphic } from './librarySymbol';
import { resolveComponentGraphic } from './symbolGraphics';
import { physicalComponentId, unitSuffix } from './symbolUnits';
it('loads concrete library units without inventing partitions or losing geometry',()=>{
  const pin={number:'A1',name:'VCC',pin_type:'power_in',x:-10.16,y:2.54,angle:0,length:5.08};
  const rectangle={kind:'rectangle',x1:-5,y1:-3,x2:5,y2:3};
  const graphic=librarySymbolGraphic('fpga',{symbol:{pins:[pin],primitives:[rectangle],units:[{unit:4,label:'Power',pins:[pin],primitives:[rectangle]}]}})!;
  expect(graphic.primitives[0]).toEqual(rectangle);
  expect(graphic.units?.[0].label).toBe('Power');
  expect(resolveComponentGraphic({fpga:graphic},{refdes:'U1',symbol_ref:'fpga#4'})?.pins[0]).toEqual(pin);
  expect(physicalComponentId('symbol-unit:chip:variant:unit-4')).toBe('chip:variant');
  expect([0,25,26,27].map(unitSuffix)).toEqual(['A','Z','AA','AB']);
});
