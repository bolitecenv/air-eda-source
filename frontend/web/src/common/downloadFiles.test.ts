import { expect, it } from 'vitest';
import { filesZip } from './downloadFiles';
import { execFileSync } from 'node:child_process';
it('produces an independently readable ZIP with exact UTF-8 files and CRCs', async () => {
  const zip = await filesZip({'test.gtl':'%TF.FileFunction,Copper,L1,Top*%\nM02*\n', '検証.json':'{"警告":0}', 'board.drl':'M48\nM30\n'}).arrayBuffer();
  const result = execFileSync('python3', ['-c', 'import sys,io,zipfile,json; z=zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())); assert z.testzip() is None; print(json.dumps({n:z.read(n).decode() for n in z.namelist()},ensure_ascii=False))'], {input:Buffer.from(zip)});
  expect(JSON.parse(result.toString())).toEqual({'test.gtl':'%TF.FileFunction,Copper,L1,Top*%\nM02*\n', '検証.json':'{"警告":0}', 'board.drl':'M48\nM30\n'});
});
it('rejects unsafe archive paths', () => {
  expect(() => filesZip({'../secret':'x'})).toThrow();
  expect(() => filesZip({'/absolute':'x'})).toThrow();
});
