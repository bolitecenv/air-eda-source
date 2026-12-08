import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {Client} from '@modelcontextprotocol/client';
import {StdioClientTransport} from '@modelcontextprotocol/client/stdio';

test('native outline tools keep exact shapes and preview guards; legacy rectangle previews before writing',async()=>{
  const calls=[];let unsafe=false;
  const server=createServer(async(req,res)=>{let raw='';for await(const chunk of req)raw+=chunk;
    calls.push({method:req.method,path:req.url,body:raw?JSON.parse(raw):null});
    res.setHeader('content-type','application/json');res.end(JSON.stringify({base_revision:'9007199254740999',plan_hash:'exact-profile',preview:{safe_to_apply:!unsafe,new_issue_count:unsafe?1:0,regression_issue_count:unsafe?1:0}}));});
  server.listen(0,'127.0.0.1');await once(server,'listening');
  const client=new Client({name:'outline-test',version:'1'});
  try {
    await client.connect(new StdioClientTransport({command:process.execPath,args:[fileURLToPath(new URL('../dist/index.js',import.meta.url))],env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${server.address().port}`},stderr:'pipe'}));
    const tools=(await client.listTools()).tools;
    assert.equal(tools.find(t=>t.name==='preview_board_outline').annotations.readOnlyHint,true);
    const project_id='profile/one',outline={kind:'circle',center:[200,300],radius:150};
    assert.ok(!(await client.callTool({name:'preview_board_outline',arguments:{project_id,outline}})).isError);
    assert.deepEqual(calls.at(-1),{method:'POST',path:'/api/v1/projects/profile%2Fone/board/outline/preview',body:{outline}});
    const count=calls.length;
    assert.equal((await client.callTool({name:'apply_board_outline',arguments:{project_id,outline}})).isError,true);assert.equal(calls.length,count);
    const request={project_id,outline,expected_revision:'9007199254740999',expected_plan_hash:'exact-profile'};
    assert.ok(!(await client.callTool({name:'apply_board_outline',arguments:request})).isError);
    assert.deepEqual(calls.at(-1).body,{outline,expected_revision:request.expected_revision,expected_plan_hash:request.expected_plan_hash});
    const rectangle={project_id,x:10,y:20,width:100,height:80,corner_radius:5};
    assert.ok(!(await client.callTool({name:'set_board_outline',arguments:rectangle})).isError);
    assert.equal(calls.at(-2).path,'/api/v1/projects/profile%2Fone/board/outline/preview');
    assert.deepEqual(calls.at(-1).body.outline.vertices.map(v=>v.corner),Array.from({length:4},()=>({kind:'chamfer',size:5})));
    assert.deepEqual(calls.at(-2).body.outline,calls.at(-1).body.outline);
    unsafe=true;const before=calls.length;
    assert.ok(!(await client.callTool({name:'set_board_outline',arguments:rectangle})).isError);
    assert.equal(calls.length,before+1);assert.equal(calls.at(-1).path,'/api/v1/projects/profile%2Fone/board/outline/preview');
  }finally{await client.close();server.close();}
});
