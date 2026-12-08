import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {Client} from '@modelcontextprotocol/client';
import {StdioClientTransport} from '@modelcontextprotocol/client/stdio';

test('designer acceptance is transmitted separately from manufacturer qualification and can be revoked',async()=>{
  const calls=[];
  const server=createServer(async(req,res)=>{
    let body='';for await(const chunk of req)body+=chunk;
    const parsed=body?JSON.parse(body):{};calls.push({path:req.url,body:parsed});
    res.setHeader('content-type','application/json');res.end(JSON.stringify(parsed));
  });
  server.listen(0,'127.0.0.1');await once(server,'listening');
  const client=new Client({name:'process-acceptance-test',version:'1'});
  try {
    await client.connect(new StdioClientTransport({command:process.execPath,args:[fileURLToPath(new URL('../dist/index.js',import.meta.url))],env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${server.address().port}`},stderr:'pipe'}));
    const record={geometry_key:'via-in-pad-v1:exact-test-geometry',process:'epoxy_filled_capped',reason:'Explicit owner acceptance',accepted_by:'test owner'};
    assert.ok(!(await client.callTool({name:'update_design_rules_config',arguments:{project_id:'owner',config:{dfm_owner_process_acceptances:[record]}}})).isError);
    assert.deepEqual(calls.at(-1),{path:'/api/v1/projects/owner/design-rules-config',body:{dfm_owner_process_acceptances:[record]}});
    assert.ok(!('dfm_process_approvals' in calls.at(-1).body));
    const count=calls.length;
    assert.equal((await client.callTool({name:'update_design_rules_config',arguments:{project_id:'owner',config:{dfm_owner_process_acceptances:[{...record,accepted_by:''}]}}})).isError,true);
    assert.equal(calls.length,count);
    assert.ok(!(await client.callTool({name:'update_design_rules_config',arguments:{project_id:'owner',config:{dfm_owner_process_acceptances:[]}}})).isError);
    assert.deepEqual(calls.at(-1).body,{dfm_owner_process_acceptances:[]});
  } finally {await client.close();server.close();}
});
