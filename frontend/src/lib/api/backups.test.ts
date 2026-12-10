import {beforeEach, expect, it, vi} from 'vitest';
const {request}=vi.hoisted(()=>({request:vi.fn()}));
vi.mock('./client',()=>({
  apiJson: request,
  jsonRequest: (method: string, data: unknown) => ({method, body: JSON.stringify(data)}),
}));
import {createBackup,listBackups} from './backups';
beforeEach(()=>request.mockReset());
it('queues a durable backup operation with a caller supplied ID',async()=>{
  const uid = 'dcf0946e-c38b-493c-a2d3-116a2898b980';
  await createBackup(uid);
  const [path,options]=request.mock.calls[0];
  expect(path).toBe('/mx/v1/admin/backups');
  expect(options).toEqual({method:'POST',body:JSON.stringify({operation_uid:uid}),timeoutMs:10000,maxAttempts:1});
  expect(options.retrySafe).not.toBe(true);
});
it('keeps status checks cancellable and bounded; polling controls retries',async()=>{
  const controller=new AbortController();await listBackups(controller.signal);
  expect(request.mock.calls[0]).toEqual(['/mx/v1/admin/backups',{signal:controller.signal,cache:'no-store',timeoutMs:5000,maxAttempts:1}]);
});
