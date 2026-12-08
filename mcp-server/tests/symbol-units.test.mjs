import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {Client} from '@modelcontextprotocol/client';
import {StdioClientTransport} from '@modelcontextprotocol/client/stdio';

test('symbol unit tools inspect library definitions and preserve exact preview guards',async()=>{
  const calls=[];
  const server=createServer(async(req,res)=>{let raw='';for await(const chunk of req)raw+=chunk;
    calls.push({method:req.method,path:req.url,body:raw?JSON.parse(raw):null});
    res.setHeader('content-type','application/json');res.end(JSON.stringify({base_revision:'9007199254740999',plan_hash:'exact-hash',safe_to_apply:true,connectivity_preserved:true,board_unchanged:true}));});
  server.listen(0,'127.0.0.1');await once(server,'listening');
  const client=new Client({name:'unit-test',version:'1'});
  try{
    await client.connect(new StdioClientTransport({command:process.execPath,args:[fileURLToPath(new URL('../dist/index.js',import.meta.url))],env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${server.address().port}`},stderr:'pipe'}));
    const tools=(await client.listTools()).tools;
    assert.equal(tools.find(t=>t.name==='preview_symbol_units').annotations.readOnlyHint,true);
    const identity={project_id:'project/one',module_id:'module-top',component_id:'chip'};
    assert.ok(!(await client.callTool({name:'get_symbol_units',arguments:identity})).isError);
    assert.equal(calls.at(-1).path,'/api/v1/projects/project%2Fone/schematic/symbol-units?module_id=module-top&component_id=chip');
    const units=[{id:'a',name:'I/O',pins:['A1','A2']},{id:'b',name:'Power',pins:['B1']}];
    assert.ok(!(await client.callTool({name:'preview_symbol_units',arguments:{...identity,units}})).isError);
    assert.deepEqual(calls.at(-1).body,{module_id:'module-top',component_id:'chip',units});
    const before=calls.length;
    assert.equal((await client.callTool({name:'apply_symbol_units',arguments:{...identity,units}})).isError,true);
    assert.equal(calls.length,before);
    assert.ok(!(await client.callTool({name:'apply_symbol_units',arguments:{...identity,units,expected_revision:'9007199254740999',expected_plan_hash:'exact-hash'}})).isError);
    assert.deepEqual(calls.at(-1).body,{module_id:'module-top',component_id:'chip',units,expected_revision:'9007199254740999',expected_plan_hash:'exact-hash'});
  }finally{await client.close();server.close();}
});
