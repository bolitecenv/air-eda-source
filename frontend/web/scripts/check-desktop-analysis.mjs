// Run against the packaged desktop app with its own empty profile/database.
import assert from 'node:assert/strict';
import { expect } from '@playwright/test';

export async function checkDesktopAnalysis(page) {
  const project = 'desktop-thermal-test';
  const origin = new URL(page.url()).origin;
  const base = '/api/v1/projects/' + project;
  async function api(path, body, method = body ? 'POST' : 'GET') {
    const response = await page.request.fetch(origin + path, { method, data: body });
    assert.ok(response.ok(), method + ' ' + path + ' returned ' + response.status());
    return response.json();
  }

  const { board } = await api('/api/v1/projects', { id: project, name: 'Desktop thermal test' });
  const corners = [[0, 0], [100, 0], [100, 100], [0, 100]];
  board.traces = corners.map(([x1, y1], i) => {
    const [x2, y2] = corners[(i + 1) % corners.length];
    return { id: 'edge-' + i, layer: 'board_outline', width: 0.1, x1, y1, x2, y2 };
  });
  await api(base + '/board', board);
  const { parameters, revision, execution } = await api(base + '/analysis/conditions');
  assert.equal(execution.mode, 'desktop');
  // 0.1 W distributed over two 10 mm square faces at h = 10 W/m²K gives a 50 K rise.
  parameters.mesh_step_mm = 1;
  parameters.sources = ['front_copper', 'back_copper'].map(layer => ({
    id: layer, layer, power_w: 0.05, x_mm: 5, y_mm: 5, width_mm: 10, height_mm: 10,
  }));
  await api(base + '/analysis/conditions', { expected_revision: revision, parameters }, 'PUT');

  await page.goto(origin + '/?project=' + project + '&view=analysis');
  const dialog = page.getByRole('dialog', { name: '解析条件' });
  await dialog.getByLabel('解析する機能').selectOption('thermal');
  await expect(dialog).toContainText('同梱の計算プログラム');
  await expect(dialog.getByText('PCを接続・管理する', { exact: true })).toHaveCount(0);
  await dialog.getByRole('button', { name: '解析ジョブを実行' }).click();
  await expect(page.locator('.pcb-analysis-legend')).toContainText(/(最高|Peak) 75\.0 °C/, { timeout: 60000 });
  const { jobs } = await api(base + '/analysis/jobs');
  assert.equal(jobs.length, 1);
  const job = await api(base + '/analysis/jobs/' + jobs[0].id);
  assert.equal(job.status, 'succeeded');
  assert.equal(job.execution, 'desktop');
  assert.ok(Math.abs(job.result.min_temperature_c - 75) < 1e-5);
  assert.ok(Math.abs(job.result.max_temperature_c - 75) < 1e-5);
  assert.deepEqual((await api(base + '/analysis/runners')).runners, []);
}
