import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('polygon tools advertise numeric items, preserve fractional coordinates and reject malformed points before HTTP', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = raw ? JSON.parse(raw) : null;
    calls.push({method:req.method, path:req.url, body});
    res.setHeader('content-type', 'application/json');
    if (req.url.endsWith('/validation')) res.end(JSON.stringify({report:{issues:[]}}));
    else if (req.method === 'GET') res.end(JSON.stringify({id:'test',board:{parts:[],traces:[],vias:[],zones:[]}}));
    else res.end(JSON.stringify({safe_to_apply:true,regression_issue_count:0,applied_changeset_id:'test'}));
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  const client = new Client({name:'coordinate-schema-test',version:'1'});
  try {
    await client.connect(new StdioClientTransport({command:process.execPath,
      args:[fileURLToPath(new URL('../dist/index.js', import.meta.url))],
      env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${server.address().port}`},stderr:'pipe'}));
    const {tools} = await client.listTools();
    for (const name of ['preview_board_changeset','stitch_pour_vias','set_board_keepout']) {
      const schema = tools.find(t => t.name === name).inputSchema;
      assert.ok(!JSON.stringify(schema).includes('prefixItems'), name);
      let pointSchemas = 0;
      function inspect(value) {
        if (!value || typeof value !== 'object') return;
        if (value.type === 'array' && value.minItems === 2 && value.maxItems === 2) {
          assert.equal(value.items.type, 'number'); pointSchemas += 1;
        }
        for (const v of Object.values(value)) inspect(v);
      }
      inspect(schema); assert.ok(pointSchemas > 0, name);
    }
    const outline = [[0.125,0.25],[20.375,0.25],[20.375,20.625],[0.125,20.625]];
    const zone = {op:'add_board_zone',zone:{id:'z',layer:'front_copper',net_name:'GND',outline,
      clearance:1.5,edge_clearance:2,thermal_relief:true,spoke_width:2}};
    const keepout = {op:'add_board_keepout',keepout:{id:'k',outline,layers:['front_copper'],forbid_vias:true}};
    const cases = [
      ['preview_board_changeset', points => ({project_id:'test',operations:[{...zone,zone:{...zone.zone,outline:points}}]}), body => body.operations[0].zone.outline],
      ['preview_board_changeset', points => ({project_id:'test',operations:[{...keepout,keepout:{...keepout.keepout,outline:points}}]}), body => body.operations[0].keepout.outline],
      ['stitch_pour_vias', points => ({project_id:'test',extra_operations:[{...zone,zone:{...zone.zone,outline:points}}]}), body => body.extra_operations[0].zone.outline],
      ['set_board_keepout', points => ({project_id:'test',keepout_id:'k',outline:points,layers:['front_copper'],forbid_vias:true}), body => body.operations[0].keepout.outline],
    ];
    for (const [name,args,extract] of cases) {
      const start = calls.length;
      const result = await client.callTool({name,arguments:args(outline)});
      assert.ok(!result.isError, JSON.stringify(result));
      const post = calls.slice(start).find(c => c.method === 'POST');
      assert.deepEqual(extract(post.body),outline);
      for (const malformed of [['0.125',0.25],[0.125],[0.125,0.25,1],[null,0.25],[true,0.25]]) {
        const count = calls.length;
        const rejected = await client.callTool({name,arguments:args([malformed,...outline.slice(1)])});
        assert.equal(rejected.isError,true);
        assert.equal(calls.length,count,'invalid input must not reach HTTP');
      }
      const count = calls.length;
      assert.equal((await client.callTool({name,arguments:args(outline.slice(0,2))})).isError,true);
      assert.equal(calls.length,count);
    }
  } finally {
    await client.close(); server.closeAllConnections(); await new Promise(r => server.close(r));
  }
});
