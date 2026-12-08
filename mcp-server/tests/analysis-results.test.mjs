import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('shared extension MCP workflow forwards guards and presentation without large fields by default', async () => {
  const calls = [];
  const job = { id: 'job 1', extension: 'emc-radiation-openems', status: 'succeeded', stale: false, result: { status: 'unverified', warnings: ['not converged'], mesh: { cells: 100 }, samples: [{ frequency_mhz: 100, e_rms_v_m: [[1,2]], peak_e_dbuv_m: 120 }], dc_reports: [{ result: { cells: [{contours: []}] } }] } };
  const api = createServer(async (req, res) => {
    const chunks=[]; for await (const chunk of req) chunks.push(chunk);
    const raw=Buffer.concat(chunks).toString(); const body=raw ? JSON.parse(raw) : null;
    calls.push({method:req.method,url:req.url,body}); res.setHeader('content-type','application/json');
    if (body?.job_id === 'stale') { res.statusCode=409; res.end(JSON.stringify({error:'analysis result is stale'})); return; }
    if (req.url.endsWith('/jobs') && req.method === 'GET') { res.end(JSON.stringify({jobs:[job,{id:'heat',extension:'thermal-steady-2d5'}]})); return; }
    if (req.url.includes('/jobs/job%201') && req.method === 'GET') { res.end(JSON.stringify(job)); return; }
    res.end(JSON.stringify({revision:'9007199254740999',fingerprint:'exact',status:'requested',id:'job 1',selection:body}));
  });
  api.listen(0,'127.0.0.1'); await once(api,'listening');
  const client=new Client({name:'analysis-contract',version:'1'});
  const transport=new StdioClientTransport({command:process.execPath,args:[fileURLToPath(new URL('../dist/index.js',import.meta.url))],env:{...process.env,AIR_EDA_API_BASE:`http://127.0.0.1:${api.address().port}`},stderr:'pipe'});
  const call=async(name,args={})=>client.callTool({name,arguments:args});
  const data=r=>JSON.parse(r.content[0].text);
  try {
    await client.connect(transport);
    const names=(await client.listTools()).tools.map(t=>t.name);
    for (const name of ['get_analysis_pc_app','get_analysis_pc_status','list_analysis_extensions','get_analysis_conditions','set_analysis_conditions','run_analysis','list_analysis_results','get_analysis_result','show_analysis_result','hide_analysis_result','get_analysis_view','cancel_analysis']) assert.ok(names.includes(name),name);
    await call('get_analysis_pc_app', {project_id:'board A',platform:'macos-arm64'});
    assert.equal(calls.at(-1).method,'GET');
    assert.equal(calls.at(-1).url,'/api/v1/projects/board%20A/analysis/pc-app?platform=macos-arm64');
    await call('get_analysis_pc_status', {project_id:'board A'});
    assert.equal(calls.at(-1).url,'/api/v1/projects/board%20A/analysis/runners');
    assert.equal(calls.at(-1).method,'GET');
    await call('list_analysis_extensions'); assert.equal(calls.at(-1).url,'/api/v1/analysis/extensions');
    const base={project_id:'board A',extension:'emc-radiation-openems'};
    const c=data(await call('get_analysis_conditions',base)); assert.equal(c.revision,'9007199254740999');
    assert.equal(calls.at(-1).url,'/api/v1/projects/board%20A/analysis/conditions?extension=emc-radiation-openems');
    const params={port:{x_mm:1,y_mm:2},frequencies_mhz:[100]};
    await call('set_analysis_conditions',{...base,expected_revision:c.revision,parameters:params});
    assert.deepEqual(calls.at(-1).body,{extension:base.extension,expected_revision:c.revision,parameters:params});
    await call('run_analysis',{...base,expected_revision:c.revision,expected_fingerprint:c.fingerprint,parameters:params});
    assert.equal(calls.at(-1).method,'POST'); assert.equal(calls.at(-1).body.expected_fingerprint,'exact');
    assert.equal(data(await call('list_analysis_results',base)).jobs.length,1);
    const ids={project_id:'board A',job_id:'job 1'};
    const compact=data(await call('get_analysis_result',ids));
    assert.equal(compact.result.mesh.cells,100); assert.equal(compact.result.samples[0].e_rms_v_m,undefined); assert.equal(compact.result.samples[0].e_rms_v_m_count,1);
    assert.equal(compact.result.dc_reports[0].result.cells,undefined); assert.equal(compact.result.dc_reports[0].result.cells_count,1);
    assert.equal(compact.result.status,'unverified'); assert.deepEqual(compact.result.warnings,['not converged']);
    assert.deepEqual(data(await call('get_analysis_result',{...ids,include_field:true})).result.samples[0].e_rms_v_m,[[1,2]]);
    await call('show_analysis_result',{...ids,allow_unverified:true,opacity:.4,frequency_index:0});
    assert.deepEqual(calls.at(-1),{method:'PUT',url:'/api/v1/projects/board%20A/analysis/view',body:{job_id:'job 1',allow_unverified:true,opacity:.4,frequency_index:0,visible:true}});
    await call('show_analysis_result',ids); assert.equal(calls.at(-1).body.allow_unverified,false);
    const stale=await call('show_analysis_result',{...ids,job_id:'stale'}); assert.equal(stale.isError,true); assert.match(stale.content[0].text,/stale/);
    const before=calls.length; const invalid=await call('show_analysis_result',{...ids,opacity:1.1}); assert.equal(invalid.isError,true); assert.equal(calls.length,before);
    await call('hide_analysis_result',{project_id:'board A'}); assert.deepEqual(calls.at(-1).body,{job_id:null,visible:false});
    await call('get_analysis_view',{project_id:'board A'}); assert.equal(calls.at(-1).method,'GET');
    await call('cancel_analysis',ids); assert.equal(calls.at(-1).url,'/api/v1/projects/board%20A/analysis/jobs/job%201/cancel');
  } finally { await client.close(); api.closeAllConnections(); await new Promise(r=>api.close(r)); }
});
