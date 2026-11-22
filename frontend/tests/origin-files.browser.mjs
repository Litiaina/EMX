// Component/interaction evidence against controlled API responses. Native
// authorization/bytes are verified separately by the PostgreSQL Rust suite.
import assert from 'node:assert/strict';
import { createServer } from 'vite';
import { chromium, firefox } from 'playwright';
import { mkdtemp, realpath, writeFile } from 'node:fs/promises';
import { isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
const root=fileURLToPath(new URL('../',import.meta.url));
const checkout=await realpath(resolve(root,'..'));
for(const key of ['TMPDIR','MX_ORIGIN_BROWSER_ARTIFACTS']) {
 assert.ok(process.env[key]&&isAbsolute(process.env[key]),`Set ${key} explicitly on the designated test disk`);
 const target=await realpath(process.env[key]);const inside=relative(checkout,target);
 assert.ok(inside==='..'||inside.startsWith(`..${sep}`)||isAbsolute(inside),`${key} must be outside the source checkout`);
}
const artifacts=await mkdtemp(join(process.env.MX_ORIGIN_BROWSER_ARTIFACTS,'files-ui-'));
const server=await createServer({root,appType:'custom',server:{host:'127.0.0.1',port:0,strictPort:false},plugins:[{
 name:'origin-files-review-fixture',configureServer(vite){
 vite.middlewares.use('/mx',(req,res)=>{
  // Native browser download navigations do not all pass Playwright page routes.
  // Never let this controlled fixture fall through to the real backend proxy.
  if(req.url?.startsWith('/v1/files/media/')){
   if(req.url.includes('preview=true')){res.setHeader('Content-Type','image/png');return res.end(Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a4xkAAAAASUVORK5CYII=','base64'));}
   res.setHeader('Content-Type','application/zip');res.setHeader('Content-Disposition','attachment; filename="mx-origin-files.zip"');return res.end('PK Origin controlled browser download fixture');
  }res.statusCode=501;res.end('Unmocked controlled UI request');
 });
 vite.middlewares.use('/__origin-files-review',async(_req,res)=>{
  const html=await vite.transformIndexHtml('/__origin-files-review',`<!doctype html><html data-theme="light"><head><meta name="viewport" content="width=device-width, initial-scale=1"></head><body><main id="app"></main><script type="module">import {mount} from 'svelte';import Files from '/src/lib/components/WorkspaceFiles.svelte';import '/src/styles/tokens.css';import '/src/styles/app.css';import '/src/styles/foundation.css';mount(Files,{target:document.getElementById('app'),props:{isAdmin:true}});</script></body></html>`);
  res.setHeader('Content-Type','text/html');res.end(html);
 });}
}]});
await server.listen();const base=`http://127.0.0.1:${server.httpServer.address().port}`;
const file=(n)=>({id:`record:${n}`,source:'records',file_name:n===1?'Quarterly summary.png':'Meeting notes.txt',folder:'Records/Operations/record-fixture/Documents/',mime_type:n===1?'image/png':'text/plain',size:14000+n,created_at:1800000000000,current_version:true,record_uid:'record-fixture',module_uid:'module-fixture',drive_uid:null,channel_uid:null});
const outcomes=[];let browser;
try {
 for(const engine of (process.env.MX_TEST_BROWSERS||'chromium,firefox').split(',')) {
  assert.ok(['chromium','firefox'].includes(engine),'Select chromium and/or firefox');
  const browserType=({chromium,firefox})[engine];
  const executablePath=process.env[`MX_ORIGIN_${engine.toUpperCase()}_EXECUTABLE`]||browserType.executablePath();
  browser=await browserType.launch({headless:true,executablePath,...(engine==='chromium'?{args:['--no-sandbox','--mute-audio']}:{}),env:{...process.env,TMPDIR:process.env.TMPDIR}});
  const context=await browser.newContext({viewport:{width:1440,height:1000},acceptDownloads:true});const page=await context.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  let enabled=true,scope='own',revision=1;let ticketCounter=0;const requests=[];
  const uid='5d568627-d7eb-40fc-8bbb-66cefa916afe';
  await context.route('**/mx/**',async(route)=>{
   const req=route.request(),url=new URL(req.url());requests.push({path:url.pathname,method:req.method()});
   let body={},status=200;
   if(url.pathname==='/mx/v1/files/access')body={can_browse:enabled,can_export:enabled,scope,revision};
   else if(url.pathname==='/mx/v1/auth/get')body={users:[{uid:'user-fixture',name:'Sample operator',email:'operator@example.invalid'}]};
   else if(url.pathname==='/mx/v1/files/policy'){
    if(req.method()==='PUT'){const p=req.postDataJSON();assert.equal(p.revision,revision);enabled=p.enabled;scope=p.scope;revision++;}
    body={policy:{enabled,scope,revision,browse_levels:[2],export_levels:[2]},grants:[]};
   }else if(url.pathname.startsWith('/mx/v1/files/grants/')) {revision++;body={ok:true};}
   else if(url.pathname==='/mx/v1/files/tickets'){ticketCounter++;body={url:`/mx/v1/files/media/${uid}`,expires_in_seconds:900};status=201;}
   else if(url.pathname===`/mx/v1/files/media/${uid}`){
    if(url.searchParams.get('preview')==='true')return route.fulfill({contentType:'image/png',body:Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a4xkAAAAASUVORK5CYII=','base64')});
    return route.fulfill({contentType:'application/zip',headers:{'content-disposition':'attachment; filename="mx-origin-files.zip"'},body:Buffer.from('PK Origin controlled browser download fixture')});
   }else if(url.pathname==='/mx/v1/files') {
    const prefix=url.searchParams.get('prefix')||'',q=url.searchParams.get('q')||'';
    const entries=q||prefix==='Records/Operations/'?[{kind:'file',file:file(1)},{kind:'file',file:file(2)}]:prefix==='Records/'?[{kind:'folder',name:'Operations',prefix:'Records/Operations/'}]:[{kind:'folder',name:'Records',prefix:'Records/'}];
    body={entries,next_cursor:null,can_export:true,scope,prefix,labels:{'record-fixture':'Record #42'}};
   }else return route.fulfill({status:404,json:{response:'Not part of this controlled UI fixture'}});
   return route.fulfill({status,json:body});
  });
  await page.goto(base+'/__origin-files-review');await page.getByRole('heading',{name:'Files',exact:true}).waitFor();
  const table=page.locator('.files-table');
  await table.getByRole('button',{name:'Record attachments',exact:true}).click();
  await page.getByRole('complementary',{name:'Selection details'}).getByRole('heading',{name:'Record attachments'}).waitFor();
  await table.getByRole('button',{name:'Record attachments',exact:true}).dblclick();
  await table.getByRole('button',{name:'Operations',exact:true}).press('Enter');
  const fileButton=table.getByRole('button',{name:'Quarterly summary.png',exact:true});
  await fileButton.click();
  const details=page.getByRole('complementary',{name:'Selection details'});
  await details.getByRole('heading',{name:'Quarterly summary.png'}).waitFor();
  assert.match(await details.innerText(),/Record #42/);
  assert.equal(await page.getByRole('dialog').count(),0,'one click selects and inspects without opening');
  await table.getByRole('button',{name:'Meeting notes.txt',exact:true}).click({modifiers:['Shift']});
  assert.match(await page.locator('.status-bar').innerText(),/2 selected/);
  const download=page.waitForEvent('download');await page.getByRole('button',{name:'Export ZIP',exact:true}).click();await(await download).saveAs(join(artifacts,`${engine}-export.zip`));
  assert.match(await page.getByRole('status').innerText(),/Wait for the archive/);
  await table.getByRole('button',{name:'Actions for Quarterly summary.png',exact:true}).click();
  await page.locator('.context-menu').getByRole('button',{name:'Download file'}).waitFor();
  await page.keyboard.press('Escape');
  assert.ok(await table.getByRole('button',{name:'Actions for Quarterly summary.png',exact:true}).evaluate(e=>document.activeElement===e));
  await fileButton.dblclick();const preview=page.getByRole('dialog',{name:'Quarterly summary.png',exact:true});await preview.waitFor();await preview.getByRole('img').waitFor();await page.keyboard.press('Escape');await preview.waitFor({state:'hidden'});
  await fileButton.click({button:'right'});await page.locator('.context-menu').getByRole('button',{name:'Preview',exact:true}).click();
  await preview.waitFor();await page.mouse.click(3,3);await preview.waitFor({state:'hidden'});
  await page.getByRole('button',{name:'Up one folder'}).click();await table.getByRole('button',{name:'Operations',exact:true}).waitFor();
  await page.getByRole('button',{name:'Back',exact:true}).click();await fileButton.waitFor();
  await page.getByRole('button',{name:'Forward',exact:true}).click();await table.getByRole('button',{name:'Operations',exact:true}).waitFor();
  const access=page.getByRole('button',{name:'Access settings',exact:true});await access.click();const settings=page.getByRole('dialog',{name:'Files access',exact:true});await settings.waitFor();await settings.getByRole('combobox',{name:'Default visibility for permitted users'}).selectOption('accessible');
  assert.ok(await settings.getByRole('combobox',{name:'Account',exact:true}).isDisabled(),'unsaved workspace policy cannot be discarded by saving an account override');
  await settings.getByRole('button',{name:'Save workspace policy',exact:true}).click();await settings.getByRole('status').filter({hasText:'Workspace policy saved.'}).waitFor();
  await page.waitForFunction(()=>document.querySelector('.locations p')?.textContent==='Files you can access');
  await settings.getByRole('checkbox',{name:'Enable the Files workspace'}).uncheck();await settings.getByRole('button',{name:'Save workspace policy',exact:true}).click();await page.getByRole('heading',{name:'Files access is not enabled for this account'}).waitFor();
  await settings.getByRole('checkbox',{name:'Enable the Files workspace'}).check();await settings.getByRole('button',{name:'Save workspace policy',exact:true}).click();await page.keyboard.press('Escape');await settings.waitFor({state:'hidden'});
  assert.ok(await access.evaluate(e=>document.activeElement===e),'native dialog returns focus to its opener');
  await page.getByRole('searchbox',{name:'Search files in this location'}).fill('summary');await page.getByRole('button',{name:'Search',exact:true}).click();await fileButton.waitFor();
  assert.ok(!(await page.getByRole('checkbox',{name:'Select all files on this page'}).isChecked()),'navigation clears selection');
  await fileButton.click();
  for(const theme of ['light','dark']) {await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);await page.screenshot({path:join(artifacts,`${engine}-${theme}.png`),fullPage:true});}
  await page.evaluate(()=>document.documentElement.style.fontSize='24px');await page.setViewportSize({width:390,height:850});await page.screenshot({path:join(artifacts,`${engine}-mobile-large-text.png`),fullPage:true});
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+2),'table scroll remains contained with large text on narrow screens');
  assert.ok(await table.evaluate(e=>e.scrollWidth<=e.clientWidth+2),'filename and the action button fit at enlarged text size');
  assert.ok(ticketCounter>=3);assert.deepEqual(errors,[]);outcomes.push({engine,passed:true,requests:requests.length});await context.close();await browser.close();browser=null;
 }
 await writeFile(join(artifacts,'result.json'),JSON.stringify({passed:true,outcomes,scope:'controlled component UI; not native authorization or complete application proof'},null,2));console.log(JSON.stringify({passed:true,outcomes,artifacts}));
}catch(error){if(browser)for(const context of browser.contexts())for(const page of context.pages())await page.screenshot({path:join(artifacts,'failure.png'),fullPage:true}).catch(()=>{});await writeFile(join(artifacts,'failure.txt'),String(error.stack||error));throw error;}
finally{await browser?.close();await server.close();}
