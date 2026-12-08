import { describe, expect, it } from 'vitest';
import { boardPadsToNetAnchors, ratsnestFollowingParts, resolveLiveBoardPads } from './usePcbConnectivityGeometry';
import type { BoardPadDto } from './useBoardPads';
import type { RenderPartTransform } from './partRenderTransform';
import type { PcbPart } from './types';

const saved: RenderPartTransform = {id:'part-a',component_id:'r',component_path:'/top/i/a/c/r',footprint_ref:'Test:Asymmetric',x:100,y:200,rotation:0,flipped:false,side:'front',width:80,height:40};
const part: PcbPart = {id:saved.id,componentId:'r',componentPath:saved.component_path!,sourceKey:'a',refdes:'R1',footprint:saved.footprint_ref,x:100,y:200,rotation:0,flipped:false,layer:'parts_name'};
const pad: BoardPadDto = {refdes:'R1',component_id:'r',component_path:saved.component_path,pin:'1',net:'SIG',x:110,y:205,w:8,h:8,side:'front',plated:false};
const connection = {net_name:'SIG',from:`${saved.component_path}:1`,to:'peer:1',from_x:110,from_y:205,to_x:500,to_y:200};
const expectPoint=(actual:{x:number;y:number},x:number,y:number)=>{expect(actual.x).toBeCloseTo(x,9);expect(actual.y).toBeCloseTo(y,9);};
const lineStart=(line:{x1:number;y1:number})=>({x:line.x1,y:line.y1});

describe('PCB routing anchors and live unrouted lines',()=>{
  it('moves and rotates display pads while routing targets remain persisted',()=>{
    const live={...part,x:200,y:300,rotation:90};
    expectPoint(resolveLiveBoardPads([pad],[live],[saved])[0],255,290);
    expectPoint(boardPadsToNetAnchors([pad])[0],110,205);
  });
  it('follows rotation, further movement and a flip around the non-square footprint centre',()=>{
    for(const [live,x,y] of [
      [{...part,x:200,y:300,rotation:90},255,290],
      [{...part,x:240,y:330,rotation:180},310,365],
      [{...part,x:240,y:330,rotation:90,flipped:true},295,380],
    ] as const){
      const [line]=ratsnestFollowingParts([connection],[live],[saved]);
      expectPoint(lineStart(line),x,y);expect(line.x2).toBe(500);expect(line.y2).toBe(200);
      expectPoint(resolveLiveBoardPads([pad],[live],[saved])[0],x,y);
    }
  });
  it('does not double-rotate or jump when fresh pads and older connectivity arrive separately',()=>{
    const live={...part,x:200,y:300,rotation:90};
    const freshPose={...saved,x:200,y:300,rotation:90};
    const freshPad={...pad,x:255,y:290};
    const freshConnection={...connection,from_x:255,from_y:290};
    expectPoint(resolveLiveBoardPads([freshPad],[live],[freshPose])[0],255,290);
    expectPoint(lineStart(ratsnestFollowingParts([connection],[live],[saved])[0]),255,290);
    expectPoint(lineStart(ratsnestFollowingParts([freshConnection],[live],[freshPose])[0]),255,290);
    const next={...live,rotation:180};
    expectPoint(lineStart(ratsnestFollowingParts([freshConnection],[next],[freshPose])[0]),270,335);
    expectPoint(lineStart(ratsnestFollowingParts([connection],[next],[saved])[0]),270,335);
  });
  it('uses physical occurrence ownership even when repeated component IDs have coincident pads',()=>{
    const otherSaved={...saved,id:'part-b',component_path:'/top/i/b/c/r'};
    const other={...part,id:'part-b',componentPath:otherSaved.component_path};
    const otherPad={...pad,component_path:otherSaved.component_path};
    const otherConnection={...connection,from:`${otherSaved.component_path}:1`};
    const live={...part,x:200,y:300,rotation:90};
    const lines=ratsnestFollowingParts([connection,otherConnection],[live,other],[saved,otherSaved]);
    expectPoint(lineStart(lines[0]),255,290);expectPoint(lineStart(lines[1]),110,205);
    const pads=resolveLiveBoardPads([pad,otherPad],[live,other],[saved,otherSaved]);
    expectPoint(pads[0],255,290);expectPoint(pads[1],110,205);
  });
  it('preserves the exact selected contact of a compound pad rather than re-matching its token',()=>{
    const contacts=[connection,{...connection,from_x:115,from_y:210}];
    const lines=ratsnestFollowingParts(contacts,[{...part,rotation:90}],[saved]);
    expectPoint(lineStart(lines[0]),155,190);expectPoint(lineStart(lines[1]),150,195);
  });
  it('retains the last authoritative coordinates if a source pose is missing',()=>{
    expectPoint(resolveLiveBoardPads([pad],[{...part,rotation:90}],[])[0],110,205);
    expectPoint(lineStart(ratsnestFollowingParts([connection],[part],[])[0]),110,205);
  });
  it('carries side and plating on persisted routing anchors and live flipped pads',()=>{
    expect(boardPadsToNetAnchors([{...pad,side:'back',plated:true}])[0]).toMatchObject({side:'back',plated:true});
    expect(resolveLiveBoardPads([pad],[{...part,flipped:true}],[saved])[0].side).toBe('back');
  });
});
