import { beforeEach, describe, expect, it, vi } from 'vitest';
vi.mock('./client', () => ({ apiJson:vi.fn(), jsonRequest:(method:string,body:unknown)=>({method,body:JSON.stringify(body)}) }));
import { apiJson } from './client';
import { browseFiles,browserFileTicket,fileSourceLink,saveFileBrowserGrant,type BrowserFile } from './fileBrowser';
describe('Origin Files contracts',()=>{
 beforeEach(()=>vi.clearAllMocks());
 it('encodes navigation and cursor without turning file names into URLs',async()=>{
  await browseFiles({prefix:'Records/Payroll & benefits/',q:'a?b',source:'records',history:true,cursor:'opaque+'});
  const [path]=vi.mocked(apiJson).mock.calls[0];const url=new URL(path as string,'https://origin.test');
  expect(url.pathname).toBe('/mx/v1/files');expect(url.searchParams.get('prefix')).toBe('Records/Payroll & benefits/');expect(url.searchParams.get('q')).toBe('a?b');expect(url.searchParams.get('cursor')).toBe('opaque+');expect(url.searchParams.get('limit')).toBe('50');
 });
 it('requests an application ticket rather than returning N1 capabilities',async()=>{
  const url='/mx/v1/files/media/5d568627-d7eb-40fc-8bbb-66cefa916afe';vi.mocked(apiJson).mockResolvedValue({url,expires_in_seconds:60});
  expect((await browserFileTicket(['record:x'],true)).url).toBe(url);
  expect(JSON.parse(String(vi.mocked(apiJson).mock.calls[0][1]?.body))).toEqual({ids:['record:x'],archive:true});
 });
 it.each(['https://outside.test/steal','//outside.test/path','javascript:alert(1)','/mx/v1/files/media/../secret'])('rejects untrusted download destinations %s',async(url)=>{
  vi.mocked(apiJson).mockResolvedValue({url});await expect(browserFileTicket(['record:x'])).rejects.toThrow('invalid download link');
 });
 it('retains policy revision and explicit deny in account overrides',async()=>{
  await saveFileBrowserGrant('account/a',7,{can_browse:false,can_export:false,scope:'own'});
  expect(vi.mocked(apiJson).mock.calls[0][0]).toBe('/mx/v1/files/grants/account%2Fa');expect(JSON.parse(String(vi.mocked(apiJson).mock.calls[0][1]?.body))).toEqual({revision:7,grant:{can_browse:false,can_export:false,scope:'own'}});
 });
 it('opens the original workspace using application identities only',()=>{
  const f={source:'records',module_uid:'m/a',record_uid:'r&b'} as BrowserFile;
  expect(fileSourceLink(f)).toBe('#module/m%2Fa?record=r%26b');expect(fileSourceLink({source:'assets'} as BrowserFile)).toBe('');
 });
});
