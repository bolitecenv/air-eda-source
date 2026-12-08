import { expect, test } from 'vitest';
import { createAnalysisSampler } from './analysisProbe';
const rect = (x: number, y: number, w: number, h: number) => [[x,y],[x+w,y],[x+w,y+h],[x,y+h]];
test('samples the containing mesh cell and preserves holes and disjoint islands', () => {
  const sample = createAnalysisSampler([
    { contours: [rect(0,0,100,100),rect(25,25,50,50),rect(120,0,10,10)], temperature_c: 55 },
    { contours: [rect(100,50,50,50)], temperature_c: 32 },
    { contours: [rect(200,0,10,10)], temperature_c: NaN },
  ], 'temperature_c');
  expect(sample(10,10)).toBe(55);
  expect(sample(50,50)).toBeNull();
  expect(sample(110,75)).toBe(32);
  expect(sample(125,5)).toBe(55);
  expect(sample(115,5)).toBeNull();
  expect(sample(-10,0)).toBeNull();
  expect(sample(205,5)).toBeNull();
});
test('uses the requested quantity, including zero loss and negative temperatures', () => {
  const cells = [{contours:[rect(0,0,10,10)],temperature_c:-5,loss_w:0}];
  expect(createAnalysisSampler(cells,'loss_w')(5,5)).toBe(0);
  expect(createAnalysisSampler(cells,'temperature_c')(5,5)).toBe(-5);
});

test('DC quantities preserve units and signed values but exclude floating and unevaluated contacts', () => {
  const cells = [
    {contours:[rect(0,0,10,10)],voltage_v:-.5,drop_mv:5500,current_density_a_mm2:8,loss_w:.002},
    {contours:[rect(10,0,10,10)],voltage_v:5,drop_mv:0,current_density_a_mm2:999,loss_w:0,ideal_contact:true},
    {contours:[rect(20,0,10,10)],voltage_v:5,drop_mv:0,current_density_a_mm2:999,loss_w:0,floating:true},
    {contours:[rect(30,0,10,10)],voltage_v:null},
  ];
  expect(createAnalysisSampler(cells,'voltage_v')(5,5)).toBe(-.5);
  expect(createAnalysisSampler(cells,'drop_mv')(5,5)).toBe(5500);
  expect(createAnalysisSampler(cells,'current_density_a_mm2')(5,5)).toBe(8);
  expect(createAnalysisSampler(cells,'loss_w')(5,5)).toBe(.002);
  expect(createAnalysisSampler(cells,'current_density_a_mm2')(15,5)).toBeNull();
  expect(createAnalysisSampler(cells,'voltage_v')(15,5)).toBe(5);
  expect(createAnalysisSampler(cells,'loss_w')(25,5)).toBeNull();
  expect(createAnalysisSampler(cells,'voltage_v')(35,5)).toBeNull();
});

test('far-field probe uses circular azimuth, fixed-distance samples and no value at the origin or outside the plot', async () => {
  const {createFarFieldSampler}=await import('./analysisProbe');
  const sample=createFarFieldSampler([0,90,180,270],[1,.1,0,.01],{x_mm:30,y_mm:30},100);
  expect(sample(350,300)).toEqual({value:1,detail:'φ 0°（最寄り計算点）'});
  expect(sample(300,250).value).toBe(.1);
  expect(sample(250,300).value).toBe(0);
  expect(sample(350,301).detail).toContain('φ 0°');
  expect(sample(300,300).value).toBeNull();
  expect(sample(450,300).value).toBeNull();
});
