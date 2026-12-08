import { describe, expect, it } from 'vitest';
import { remapRenderPoint, renderGeometryFollowingParts, type RenderPartTransform } from './partRenderTransform';
import type { PcbPart, RenderSilk } from './types';

const saved: RenderPartTransform = { id: 'part-a', component_id: 'r', component_path: '/top/i/a/c/r', footprint_ref: 'Test:Asymmetric', x: 100, y: 200, rotation: 0, flipped: false, side: 'front', width: 80, height: 40 };
const live: PcbPart = { id: 'part-a', sourceKey: 'a', componentId: 'r', componentPath: saved.component_path!, refdes: 'R1', footprint: saved.footprint_ref, x: 100, y: 200, layer: 'parts_name', rotation: 0, flipped: false };
const silk: RenderSilk = { partId: saved.component_path!, side: 'front', width: 1.2, points: [[110,205],[125,205]] };
const close = (actual: [number,number], expected: [number,number]) => { expect(actual[0]).toBeCloseTo(expected[0],10); expect(actual[1]).toBeCloseTo(expected[1],10); };

describe('part-owned render geometry', () => {
  it('rotates around the actual non-square footprint centre', () => {
    close(remapRenderPoint(saved,{...live,rotation:90},[110,205]),[155,190]);
    close(remapRenderPoint(saved,{...live,rotation:180},[110,205]),[170,235]);
  });
  it('undoes the saved mirror and rotation before applying a moved placement', () => {
    close(remapRenderPoint({...saved,rotation:90,flipped:true,side:'back'},{...live,x:300,y:400,rotation:180},[155,250]),[370,435]);
    close(remapRenderPoint(saved,{...live,rotation:90,flipped:true},[110,205]),[155,250]);
  });
  it('does not rotate an already-refreshed frame twice', () => {
    const rotated = {...live,rotation:90};
    const once=renderGeometryFollowingParts([silk],[],[saved],[rotated]).silk;
    const refreshed=renderGeometryFollowingParts(once,[],[{...saved,rotation:90}],[rotated]).silk;
    expect(refreshed).toEqual(once);
    const twice=renderGeometryFollowingParts(once,[],[{...saved,rotation:90}],[{...rotated,rotation:180}]).silk;
    close(twice[0].points[0],[170,235]);
  });
  it('keeps repeated module component IDs separate and leaves standalone artwork fixed', () => {
    const otherSaved={...saved,id:'part-b',component_path:'/top/i/b/c/r',x:500};
    const otherPart={...live,id:'part-b',componentPath:otherSaved.component_path,x:500};
    const otherSilk={...silk,partId:otherSaved.component_path,points:[[510,205],[525,205]] as Array<[number,number]>};
    const authored={...silk,partId:'drawing-1'};
    const result=renderGeometryFollowingParts([silk,otherSilk,authored],[],[saved,otherSaved],[{...live,rotation:90},otherPart]);
    close(result.silk[0].points[0],[155,190]);
    expect(result.silk[1]).toBe(otherSilk); expect(result.silk[2]).toBe(authored);
  });
  it('moves both front and back silk to the opposite physical layer on a flip', () => {
    const opposite={...silk,side:'back' as const};
    const result=renderGeometryFollowingParts([silk,opposite],[],[saved],[{...live,flipped:true}]);
    expect(result.silk.map((s)=>s.side)).toEqual(['back','front']);
    close(result.silk[0].points[0],[170,205]);
  });
  it('applies the same transform to part-owned copper while preserving inner layers', () => {
    const copper={id:'g1',part_id:saved.id,layer:'front_copper' as const,width:2,x1:110,y1:205,x2:125,y2:205};
    const result=renderGeometryFollowingParts([],[copper,{...copper,id:'inner',layer:'in1_copper'}],[saved],[{...live,rotation:90,flipped:true}]);
    close([result.copper[0].x1,result.copper[0].y1],[155,250]);
    expect(result.copper[0].layer).toBe('back_copper'); expect(result.copper[1].layer).toBe('in1_copper');
  });
  it('does not retain stale artwork after a part is removed or its footprint changes', () => {
    expect(renderGeometryFollowingParts([silk],[],[saved],[]).silk).toEqual([]);
    expect(renderGeometryFollowingParts([silk],[],[saved],[{...live,footprint:'Test:Other'}]).silk).toEqual([]);
  });
});
