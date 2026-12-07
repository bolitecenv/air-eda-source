import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';
import { schematicSvg, schematicPng } from '../dist/schematicRender.js';

const module = {
  id:'m',name:'Module',components:[{id:'u',refdes:'U1',value:'A < B & C'}],
  layout:{components:{u:{x:100,y:200,rotation:90}},no_connects:['u:2'],annotations:{note:{kind:'text',x:50,y:20,text:'<script>alert("x")</script>'}}},
};
const sheet = {
  symbols:{u:{width:80,height:100,cx:40,cy:50,unresolved:false,pins:[
    {number:'1',name:'IN',x:0,y:50,inner_x:20,inner_y:50},
    {number:'2',name:'OUT',x:80,y:50,inner_x:60,inner_y:50}],
    primitives:[{kind:'rectangle',x1:20,y1:20,x2:60,y2:80},{kind:'arc',x1:20,y1:50,xm:40,ym:30,x2:60,y2:50}]}},
  pin_anchors:[{pin:'u:1',component_id:'u',view_id:'u',x:140,y:210,connected:true},{pin:'u:2',component_id:'u',view_id:'u',x:140,y:290,connected:false}],
  wires:[{key:'w',net:'IN',points:[[0,210],[140,210]]}],junctions:[],labels:[],
  hierarchy:{instances:[],terminals:[],net_labels:[],pin_labels:[]},
};

test('review image escapes names, preserves transforms and respects pixel/canvas bounds', () => {
  const result=schematicSvg(sheet,module,{max_dimension:700});
  assert.match(result.svg,/A &lt; B &amp; C/);
  assert.ok(!result.svg.includes('<script>'));
  assert.match(result.svg,/translate\(100 200\) rotate\(90 40 50\)/);
  assert.ok(result.viewport.x<=0 && result.viewport.x+result.viewport.width>=140);
  assert.ok(result.viewport.y<=20 && result.viewport.y+result.viewport.height>=290);
  const png=schematicPng(result.svg);
  assert.equal(png.subarray(1,4).toString(),'PNG');
  assert.equal(png.readUInt32BE(16),result.width);
  assert.equal(png.readUInt32BE(20),result.height);
  assert.equal(Math.max(result.width,result.height),700);
  const closeup=schematicSvg(sheet,module,{max_dimension:800,viewport:{x:100,y:200,width:80,height:100}});
  assert.equal(closeup.width,640);assert.equal(closeup.height,800);
  assert.match(closeup.svg,/viewBox="100 200 80 100"/);
  assert.throws(()=>schematicSvg(sheet,module,{max_dimension:100000}),/max_dimension/);
});

test('missing and unplaced symbols remain explicit and split units keep their owner',()=>{
  const broken=structuredClone(sheet);broken.symbols.u.unresolved=true;
  assert.deepEqual(schematicSvg(broken,module).unresolved_symbols,['u']);
  assert.deepEqual(schematicSvg(sheet,{...module,layout:{components:{}}}).unplaced_symbols,['u']);
  const split=structuredClone(sheet);split.symbols={'symbol-unit:u:unit-1':split.symbols.u};
  split.pin_anchors.forEach(p=>p.view_id='symbol-unit:u:unit-1');
  const result=schematicSvg(split,{...module,layout:{components:{'symbol-unit:u:unit-1':{x:100,y:200,rotation:90}}}});
  assert.match(result.svg,/U1/);assert.deepEqual(result.unplaced_symbols,[]);
});

test('fresh MCP advertises geometry and PNG tools, serves shared guidance and propagates API errors',async()=>{
  const calls=[];
  const server=createServer((req,res)=>{
    calls.push({method:req.method,path:req.url});res.setHeader('content-type','application/json');
    if(req.url.includes('/missing')){res.statusCode=404;res.end(JSON.stringify({error:'module not found'}));}
    else if(req.url.endsWith('/hierarchy'))res.end(JSON.stringify({top_module_id:'m'}));
    else if(req.url.endsWith('/sheet'))res.end(JSON.stringify(sheet));
    else res.end(JSON.stringify(module));
  });
  server.listen(0,'127.0.0.1');await once(server,'listening');
  const client=new Client({name:'schematic-render-test',version:'1'});
  const transport=new StdioClientTransport({command:process.execPath,args:[fileURLToPath(new URL('../dist/index.js',import.meta.url))],env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${server.address().port}`},stderr:'pipe'});
  try{
    await client.connect(transport);
    const listed=(await client.listTools()).tools.map(t=>t.name);
    assert.ok(listed.includes('get_schematic_sheet'));assert.ok(listed.includes('render_schematic'));
    const geometry=await client.callTool({name:'get_schematic_sheet',arguments:{project_id:'p /'}});
    assert.ok(!geometry.isError,JSON.stringify(geometry));
    assert.deepEqual(JSON.parse(geometry.content[0].text).sheet.pin_anchors,sheet.pin_anchors);
    assert.deepEqual(calls.map(c=>c.path),['/api/v1/projects/p%20%2F/hierarchy','/api/v1/projects/p%20%2F/modules/m/sheet','/api/v1/projects/p%20%2F/modules/m']);
    const result=await client.callTool({name:'render_schematic',arguments:{project_id:'p',module_id:'child /',max_dimension:512}});
    assert.ok(!result.isError,JSON.stringify(result));assert.equal(result.content[1].type,'image');assert.equal(result.content[1].mimeType,'image/png');
    assert.equal(Buffer.from(result.content[1].data,'base64').subarray(1,4).toString(),'PNG');
    assert.equal(JSON.parse(result.content[0].text).svg,undefined);
    assert.equal(calls.at(-2).path,'/api/v1/projects/p/modules/child%20%2F/sheet');
    const failed=await client.callTool({name:'render_schematic',arguments:{project_id:'p',module_id:'missing'}});
    assert.equal(failed.isError,true);assert.match(failed.content[0].text,/module not found/);
    const count=calls.length;
    const invalid=await client.callTool({name:'render_schematic',arguments:{project_id:'p',max_dimension:99999}});
    assert.equal(invalid.isError,true);assert.equal(calls.length,count);
    assert.ok(calls.every(c=>c.method==='GET'));
    const guide=await client.readResource({uri:'skill://air-eda-schematic-capture/references/readability.md'});
    assert.ok(guide.contents[0].text.length>1000);
  }finally{await client.close();server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
});
