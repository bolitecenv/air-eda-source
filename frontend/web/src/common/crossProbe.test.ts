import { describe, expect, it } from 'vitest';
import { parseComponentPath, resolveCrossProbeModule } from './crossProbe';

describe('cross-probe', () => {
  it('reads a top-level and a nested component path', () => {
    expect(parseComponentPath('/top/c/c1')).toEqual({ instanceIds: [], componentId: 'c1' });
    expect(parseComponentPath('/top/i/drv%2Fa/i/half/c/q1')).toEqual({ instanceIds: ['drv/a', 'half'], componentId: 'q1' });
    expect(parseComponentPath('c1')).toBeNull();
    expect(parseComponentPath('/top/x/1/c/c1')).toBeNull();
  });

  it('walks instances down to the defining module', async () => {
    const modules: Record<string, Array<{ id: string; module_id: string }>> = {
      top: [{ id: 'drv', module_id: 'driver' }],
      driver: [{ id: 'half', module_id: 'half_bridge' }],
    };
    const load = async (id: string) => modules[id] ?? null;
    expect(await resolveCrossProbeModule('top', ['drv', 'half'], load)).toBe('half_bridge');
    expect(await resolveCrossProbeModule('top', [], load)).toBe('top');
    expect(await resolveCrossProbeModule('top', ['nope'], load)).toBeNull();
  });
});
