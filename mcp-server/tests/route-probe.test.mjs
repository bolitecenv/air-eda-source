import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {Client} from '@modelcontextprotocol/client';
import {StdioClientTransport} from '@modelcontextprotocol/client/stdio';

test('route probes preserve all evidence, require a revision and never issue a board write', async () => {
  const calls=[];
  const evidence={revision:'123',geometry_revision:'resolved-hash',native_preview_required:true,
    authored_silk_hole_clearance_checked:true,minimum_silk_hole_clearance_canvas:1.5,
    queries:[{negative_margin_count:4,nearest_by_kind:{pad:{total:500,negative_count:4,truncated:true,witnesses:[{id:'/U1.2',margin:-0.25,obstacle:{shape:'circle',x:1.25,y:2.5}}]}}}],
    route_facts:{not_a_full_route_contract_check:true}};
  const server=createServer(async (req,res)=>{
    let raw='';for await (const chunk of req) raw+=chunk;
    calls.push({method:req.method,path:req.url,body:JSON.parse(raw)});
    res.setHeader('content-type','application/json');
    if (calls.at(-1).body.revision==='stale') {res.statusCode=409;res.end(JSON.stringify({error:'project changed; re-observe pads and copper'}));}
    else res.end(JSON.stringify(evidence));
  });
  server.listen(0,'127.0.0.1');await once(server,'listening');
  const client=new Client({name:'route-probe-test',version:'1'});
  try {
    await client.connect(new StdioClientTransport({command:process.execPath,
      args:[fileURLToPath(new URL('../dist/index.js',import.meta.url))],
      env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${server.address().port}`},stderr:'pipe'}));
    const tool=(await client.listTools()).tools.find(t=>t.name==='probe_board_route_geometry');
    assert.match(tool.description,/physical drill hole/);assert.match(tool.description,/0.15 mm/);
    assert.equal(tool.annotations.readOnlyHint,true);assert.equal(tool.annotations.destructiveHint,false);
    assert.ok(!JSON.stringify(tool.inputSchema).includes('prefixItems'));
    assert.ok(tool.inputSchema.required.includes('revision'));
    const args={project_id:'board/one',revision:'123',geometry_revision:'resolved-hash',net_name:'SIGNAL',
      width:1.5,via_spec:{diameter:4.5,drill:2.5,count:1},allowed_bbox:[0,0,100,100],
      request:{queries:[{kind:'via',point:[12.125,10.25]},{kind:'segment',points:[[0,0],[10.5,10.5]],layer:'front_copper'}]}};
    const result=await client.callTool({name:tool.name,arguments:args});assert.ok(!result.isError);
    assert.deepEqual(JSON.parse(result.content[0].text),evidence);
    const {project_id,...expected}=args;assert.deepEqual(calls,[{method:'POST',path:'/api/v1/projects/board%2Fone/board/route-geometry',body:{...expected,witness_limit:1}}]);
    const route={route:{points:[[0,0],[10,0],[10,0],[20,0]],layers:['front_copper','front_copper','back_copper','back_copper']}};
    await client.callTool({name:tool.name,arguments:{...args,request:route}});
    assert.deepEqual(calls.at(-1).body.request,route);
    for(const bad of [
      {...args,revision:undefined},
      {...args,request:{queries:[]}},
      {...args,request:{queries:Array.from({length:33},()=>({kind:'via',point:[0,0]}))}},
      {...args,request:{queries:[{kind:'via',point:['12.125',10.25]}]}},
      {...args,request:{queries:[{kind:'via',point:[1,2,3]}]}},
      {...args,request:{...route,queries:args.request.queries}},
      {...args,witness_limit:0},
      {...args,remove_via_ids:['unreviewed']},
    ]) {
      const count=calls.length;
      assert.equal((await client.callTool({name:tool.name,arguments:bad})).isError,true);
      assert.equal(calls.length,count,'invalid input must not reach HTTP');
    }
    assert.equal((await client.callTool({name:tool.name,arguments:{...args,revision:'stale'}})).isError,true);
    assert.ok(calls.every(c=>c.method==='POST' && c.path.endsWith('/board/route-geometry')));
  } finally {await client.close();await new Promise(resolve=>server.close(resolve));}
});
