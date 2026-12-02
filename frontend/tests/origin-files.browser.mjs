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
const imageTicket = '5d568627-d7eb-40fc-8bbb-66cefa916afe';
const pdfTicket = '5d568627-d7eb-40fc-8bbb-66cefa916aff';
const revokedTicket = '5d568627-d7eb-40fc-8bbb-66cefa916afd';
const server=await createServer({root,appType:'custom',server:{host:'127.0.0.1',port:0,strictPort:false},plugins:[{
 name:'origin-files-review-fixture',configureServer(vite){
 vite.middlewares.use('/mx',(req,res)=>{
  // Native browser download navigations do not all pass Playwright page routes.
  // Never let this controlled fixture fall through to the real backend proxy.
  if(req.url?.startsWith('/v1/files/media/')){
   if(req.url.includes('preview=true')){
    if(req.url.includes(revokedTicket)){
     res.writeHead(404,{'Content-Type':'application/json'});
     return res.end(JSON.stringify({response:'The selected file is no longer available.'}));
    }
    if(req.url.includes(pdfTicket)){
     res.setHeader('Content-Type','application/pdf');
     res.setHeader('Content-Disposition','inline; filename="Report.pdf"');
     res.setHeader('Content-Security-Policy',"default-src 'none'; frame-ancestors 'self'; base-uri 'none'; form-action 'none'");
     res.setHeader('X-Content-Type-Options','nosniff');
     res.setHeader('Accept-Ranges','bytes');
     if(req.headers.range==='bytes=0-0'){
      res.statusCode=206;
      res.setHeader('Content-Range',`bytes 0-0/${pdf.length}`);
      res.setHeader('Content-Length',1);
      return res.end(pdf.subarray(0,1));
     }
     res.setHeader('Content-Length',pdf.length);
     return res.end(pdf);
    }
    res.setHeader('Content-Type','image/png');
    return res.end(Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a4xkAAAAASUVORK5CYII=','base64'));
   }
   res.setHeader('Content-Type','application/zip');res.setHeader('Content-Disposition','attachment; filename="mx-origin-files.zip"');return res.end('PK Origin controlled browser download fixture');
  }res.statusCode=501;res.end('Unmocked controlled UI request');
 });
 vite.middlewares.use('/__origin-files-review',async(_req,res)=>{
  const html=await vite.transformIndexHtml('/__origin-files-review',`<!doctype html><html data-theme="light"><head><meta name="viewport" content="width=device-width, initial-scale=1"></head><body><main id="app"></main><script type="module">import {mount} from 'svelte';import Files from '/src/lib/components/WorkspaceFiles.svelte';import '/src/styles/tokens.css';import '/src/styles/app.css';import '/src/styles/foundation.css';mount(Files,{target:document.getElementById('app'),props:{isAdmin:true}});</script></body></html>`);
  res.setHeader('Content-Type','text/html');res.end(html);
 });
 vite.middlewares.use('/__origin-workspace-review',async(_req,res)=>{
  const html=await vite.transformIndexHtml('/__origin-workspace-review',
    '<!doctype html><html><head><meta name="viewport" content="width=device-width, initial-scale=1"></head><body><div id="app"></div><script type="module" src="/src/main.ts"></script></body></html>');
  res.setHeader('Content-Type','text/html');res.end(html);
 });
 vite.middlewares.use('/__origin-discussion-review',async(_req,res)=>{
  const html=await vite.transformIndexHtml('/__origin-discussion-review',
   `<!doctype html><html><body><main id="app"></main><script type="module">
   import {mount} from 'svelte';
   import Discussion from '/src/lib/components/RecordDiscussion.svelte';
   mount(Discussion,{target:document.getElementById('app'),props:{moduleUid:'module-fixture',recordUid:'record-fixture'}});
   </script></body></html>`);
  res.setHeader('Content-Type','text/html');res.end(html);
 });
 }
}]});
await server.listen();const base=`http://127.0.0.1:${server.httpServer.address().port}`;
const file=(n)=>({id:`record:${n}`,source:'records',file_name:n===1?'Quarterly summary.png':n===2?'Meeting notes.txt':'Report.pdf',folder:'Records/Operations/record-fixture/Documents/',mime_type:n===1?'image/png':n===2?'text/plain':'application/pdf',size:14000+n,created_at:1800000000000,current_version:true,record_uid:'record-fixture',module_uid:'module-fixture',drive_uid:null,channel_uid:null});
// A real PDF with a visible, searchable line of text.
function pdfFixture() {
 const page = 'BT /F1 24 Tf 32 110 Td (Origin PDF preview fixture) Tj ET';
 const objects = [
  '<< /Type /Catalog /Pages 2 0 R >>',
  '<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 480 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  `<< /Length ${page.length} >>\nstream\n${page}\nendstream`,
 ];
 let pdf = '%PDF-1.4\n';
 const offsets = objects.map((object, index) => { const offset = pdf.length; pdf += `${index + 1} 0 obj\n${object}\nendobj\n`; return offset; });
 const xref = pdf.length;
 pdf += `xref\n0 ${offsets.length + 1}\n0000000000 65535 f \n`;
 for (const offset of offsets) pdf += String(offset).padStart(10, '0') + ' 00000 n \n';
 return Buffer.from(pdf + `trailer\n<< /Size ${offsets.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`);
}
const pdf = pdfFixture();
const outcomes=[];let browser;
try {
 for(const engine of (process.env.MX_TEST_BROWSERS||'chromium,firefox').split(',')) {
  assert.ok(['chromium','firefox'].includes(engine),'Select chromium and/or firefox');
  const browserType=({chromium,firefox})[engine];
  const executablePath=process.env[`MX_ORIGIN_${engine.toUpperCase()}_EXECUTABLE`]||browserType.executablePath();
  browser=await browserType.launch({headless:true,executablePath,...(engine==='chromium'?{args:['--no-sandbox','--mute-audio']}:{firefoxUserPrefs:{'pdfjs.disabled':false}}),env:{...process.env,TMPDIR:process.env.TMPDIR}});
  const context=await browser.newContext({viewport:{width:1440,height:1000},acceptDownloads:true});const page=await context.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  let enabled=true,scope='own',revision=1,accessLevel=0;let ticketCounter=0, previewDenied=false;const requests=[];
  let fileLinkDenied = false;
  let pauseListing;
  const direct = {uid:'file-link-chat',kind:'direct',name:'Sam Rivera',description:'',
   created_by:'user-fixture',created_at:Date.now(),role:'member',notification_level:'all',
   invite_policy:'owner',member_count:2,unread_count:0,last_message_at:null,direct_user_uid:'recipient'};
  let sentMessage;
  await context.route('**/mx/**',async(route)=>{
   const req=route.request(),url=new URL(req.url());requests.push({path:url.pathname,method:req.method()});
   let body={},status=200;
   if(url.pathname==='/mx/v1/files/access')body={can_browse:enabled,can_export:enabled,scope,revision};
   else if(url.pathname==='/mx/v1/auth/session')body={uid:'user-fixture',name:'Alex Chen',email:'alex@example.invalid',access_level:accessLevel,access_name:accessLevel===0?'Administrator':'Editor',totp_enabled:false};
   else if(url.pathname==='/mx/v1/auth/bootstrap/status')body={setup_required:false};
   else if(url.pathname==='/mx/v1/account/preferences')body={preferences:{auto_scale:true,font_size_px:16,notifications:{}},revision:1};
   else if(url.pathname==='/mx/v1/modules')body={modules:[]};
   else if(url.pathname==='/mx/v1/modules/module-fixture/records/record-fixture/discussion')body={
    assignment:{revision:1,person:null},editable:false,has_more:false,anchored:false,
    replies:[{uid:'reply-fixture',sequence:1,author_name:'Alex Chen',created_at:Date.now(),
     body:`Please review.\n${base}/__origin-discussion-review#file?id=record%3A1\nhttps://unrelated.invalid/#file?id=record%3A1`,
     parent_uid:null,parent_name:null,mention_name:null}],
   };
   else if(url.pathname==='/mx/v1/collaboration/channels')body={channels:sentMessage?[direct]:[]};
   else if(url.pathname==='/mx/v1/collaboration/people')body={people:[{uid:'recipient',name:'Sam Rivera'}],total:1};
   else if(url.pathname==='/mx/v1/collaboration/direct') {
    assert.deepEqual(req.postDataJSON(), {user_uid:'recipient'});
    body={uid:direct.uid,created:true};status=201;
   }
   else if(url.pathname===`/mx/v1/collaboration/channels/${direct.uid}/messages`) {
    if(req.method()==='POST') {
     const submitted=req.postDataJSON();
     assert.deepEqual(submitted.record_uids,[]);
     assert.match(submitted.operation_uid,/^[a-f0-9-]{36}$/);
     sentMessage={uid:'file-link-message',channel_uid:direct.uid,sender_uid:'user-fixture',
      sender_name:'Alex Chen',body:submitted.body,reply_to_uid:null,created_at:Date.now(),
      edited_at:null,deleted_at:null,sequence:1,
      files:[{uid:'chat-attachment',file_name:'Chat sample.docx',mime_type:'application/vnd.openxmlformats-officedocument.wordprocessingml.document',size:20}],
      record_links:[]};
     body={message:sentMessage};status=201;
    } else body={messages:[sentMessage],pinned_messages:[],read_states:[],has_more:false,page_size:30};
   }
   else if(url.pathname===`/mx/v1/collaboration/channels/${direct.uid}/members`)body={members:[]};
   else if(url.pathname===`/mx/v1/collaboration/channels/${direct.uid}/read`)body={read_state:{}};
   else if(url.pathname==='/mx/v1/collaboration/calls')body={calls:[]};
   else if(url.pathname==='/mx/v1/notifications')body={notifications:[],unread:0,server_time:Date.now()};
   else if(url.pathname==='/mx/v1/presence')body={online:0,accounts:[]};
   else if(url.pathname==='/mx/v1/dashboard/config')body={config:{widgets:[],show_user_performance:false},revision:1};
   else if(url.pathname==='/mx/v1/system/update-health')body={configured:false,ready:true,maintenance:false};
   else if(url.pathname==='/mx/v1/drive')body={
    items:[{uid:'drive-fixture',current_version_uid:'saved-version',name:'Drive sample.txt',kind:'file',
     owner_uid:'user-fixture',parent_uid:null,permission:'owner',size:12,mime_type:'text/plain',
     revision:1,created_at:1800000000000,updated_at:1800000000000,starred:false,trashed_at:null}],
    breadcrumbs:[],total:1,limit:50,offset:0,used_bytes:12,quota_bytes:100000,reserved_bytes:0,
   };
   else if(url.pathname==='/mx/v1/auth/get')body={users:[{uid:'user-fixture',name:'Sample operator',email:'operator@example.invalid'}]};
   else if(url.pathname==='/mx/v1/files/policy'){
    if(req.method()==='PUT'){const p=req.postDataJSON();assert.equal(p.revision,revision);enabled=p.enabled;scope=p.scope;revision++;}
    body={policy:{enabled,scope,revision,browse_levels:[2],export_levels:[2]},grants:[]};
   }else if(url.pathname.startsWith('/mx/v1/files/grants/')) {revision++;body={ok:true};}
   else if(url.pathname==='/mx/v1/files/tickets'){
    ticketCounter++;
    const ticket = previewDenied ? revokedTicket : req.postDataJSON().ids[0]==='record:3' ? pdfTicket : imageTicket;
    body={url:`/mx/v1/files/media/${ticket}`,expires_in_seconds:900};status=201;
   }else if(url.pathname.startsWith('/mx/v1/files/media/'))return route.continue();
   else if(decodeURIComponent(url.pathname)==='/mx/v1/files/link/record:1') {
    if(fileLinkDenied) {status=404;body={response:'Not found'};}
    else body={...file(1),uid:'record:1',file_uid:'1',original_file_name:file(1).file_name};
   }
   else if(url.pathname==='/mx/v1/records/record-fixture/attachments/1/preview-ticket'){
    body={url:`/mx/v1/files/media/${imageTicket}?preview=true`,file_name:file(1).file_name,mime_type:'image/png'};
   }
   else if(url.pathname==='/mx/v1/files') {
    if (!url.searchParams.has('recent') && pauseListing) await pauseListing;
    const prefix=url.searchParams.get('prefix')||'',q=url.searchParams.get('q')||'';
    const kind = url.searchParams.get('kind');
    const files = [1, 2, 3].map(n => ({ kind:'file', file:file(n) }));
    const entries = url.searchParams.get('recent') ? files.slice().reverse() :
      prefix==='Records/' && !q && !kind ? [{kind:'folder',name:'Operations',prefix:'Records/Operations/'}] :
      files.filter(entry => (!kind || kind==='pdf' && entry.file.mime_type==='application/pdf') &&
        (!q || entry.file.file_name.toLowerCase().includes(q.toLowerCase())));
    body={entries,next_cursor:null,can_export:true,scope,prefix,labels:{'record-fixture':'Record #42'}};
   }else return route.fulfill({status:404,json:{response:'Not part of this controlled UI fixture'}});
   return route.fulfill({status,json:body});
  });
  const initialListing=Promise.withResolvers();
  pauseListing=initialListing.promise;
  await page.goto(base+'/__origin-files-review');await page.getByRole('heading',{name:'Files',exact:true}).waitFor();
  const table=page.locator('.files-table');
  await table.getByRole('status').getByText('Loading files…').waitFor();
  assert.equal(await page.locator('.status-bar').getByText('0 items',{exact:true}).count(),0);
  pauseListing=undefined;
  initialListing.resolve();
  await table.getByRole('table').waitFor();
  await page.getByRole('region',{name:'Recently added'}).getByText('Report.pdf').waitFor();
  await page.getByRole('button',{name:'PDFs',exact:true}).click();
  await table.getByRole('button',{name:'Report.pdf',exact:true}).waitFor();
  assert.equal(await table.getByRole('button',{name:'Meeting notes.txt',exact:true}).count(),0);
  await page.getByRole('button',{name:'View all',exact:true}).click();
  await page.getByRole('navigation',{name:'File locations'}).getByRole('button',{name:'Record attachments',exact:true}).click();
  const listBounds=()=>table.evaluate(el=>{const {x,y,width}=el.getBoundingClientRect();return {x,y,width};});
  const folder=table.getByRole('button',{name:'Operations',exact:true});
  await folder.waitFor();
  const foldersBounds=await listBounds();
  await folder.click();
  await page.getByRole('group',{name:'File commands'}).getByRole('button',{name:'Open folder',exact:true}).waitFor();
  assert.deepEqual(await listBounds(),foldersBounds,'selecting a folder leaves the list in place');
  await page.getByRole('button',{name:'Clear selection',exact:true}).click();
  assert.deepEqual(await listBounds(),foldersBounds,'clearing a folder leaves the list in place');
  await folder.press('Enter');
  const fileButton=table.getByRole('button',{name:'Quarterly summary.png',exact:true});
  await fileButton.waitFor();
  const filesBounds=await listBounds();
  await fileButton.click();
  assert.deepEqual(await listBounds(),filesBounds,'selecting a file leaves the list in place');
  const details=page.getByRole('complementary',{name:'Selection details'});
  assert.equal(await details.count(),0,'selecting a row preserves the list width');
  await page.getByRole('button',{name:'Details pane',exact:true}).click();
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
  await table.getByRole('button',{name:'Actions for Quarterly summary.png',exact:true}).click();
  await page.locator('.context-menu').getByRole('button',{name:'Send file',exact:true}).click();
  const menuSend=page.getByRole('dialog',{name:'Send file',exact:true});
  await menuSend.getByText('Quarterly summary.png', {exact:true}).waitFor();
  assert.equal(await page.getByRole('dialog',{name:'Quarterly summary.png',exact:true}).count(),0);
  await menuSend.getByRole('button',{name:'Cancel',exact:true}).click();
  await fileButton.dblclick();const preview=page.getByRole('dialog',{name:'Quarterly summary.png',exact:true});await preview.waitFor();await preview.getByRole('img').waitFor();await page.keyboard.press('Escape');await preview.waitFor({state:'hidden'});
  await fileButton.click({button:'right'});await page.locator('.context-menu').getByRole('button',{name:'Preview',exact:true}).click();
  await preview.waitFor();await preview.getByRole('img').waitFor();await page.mouse.click(3,3);await preview.waitFor({state:'hidden'});
  await page.getByRole('button',{name:'Close details pane'}).click();
  await page.getByRole('button',{name:'Filters',exact:true}).click();
  await page.getByRole('button',{name:'Tiles',exact:true}).click();
  await table.getByRole('list',{name:'Files and folders'}).waitFor();
  await page.getByRole('button',{name:'List',exact:true}).click();
  await page.getByRole('button',{name:'Filters',exact:true}).click();
  await table.getByRole('table').waitFor();
  const pdfButton=table.getByRole('button',{name:'Report.pdf',exact:true});
  const pdfLoad=page.waitForResponse(response=>response.url().includes('preview=true')&&response.request().isNavigationRequest());
  await pdfButton.press('Enter');
  const pdfDialog=page.getByRole('dialog',{name:'Report.pdf',exact:true});
  const frame=pdfDialog.locator('iframe[title="Preview of Report.pdf"]');
  await frame.waitFor();
  assert.equal(await frame.getAttribute('sandbox'),null);
  assert.equal((await pdfLoad).headers()['content-type'],'application/pdf');
  if(engine==='firefox') {
   await frame.contentFrame().locator('.textLayer').filter({hasText:'Origin PDF preview fixture'}).waitFor();
  } else {
   const viewer = page.frames().find(child=>child.url().startsWith('chrome-extension://')) ??
    await page.waitForEvent('framenavigated', {predicate: child=>child.url().startsWith('chrome-extension://'), timeout: 5000});
   // Navigation alone also succeeds when the plugin is blocked. The page
   // count is populated only after the PDF bytes reach the native viewer.
   await viewer.waitForFunction(() => document.querySelector('pdf-viewer')?.documentDimensions?.pageDimensions?.length === 1);
  }
  await page.screenshot({path:join(artifacts,`${engine}-pdf.png`)});
  await pdfDialog.getByRole('button',{name:'Close preview',exact:true}).click();
  await pdfDialog.waitFor({state:'hidden'});
  previewDenied=true;
  await pdfButton.press('Enter');
  const failureMessage = pdfDialog.getByRole('alert').filter({hasText:'The selected file is no longer available.'});
  await failureMessage.waitFor();
  assert.equal(await pdfDialog.locator('iframe').count(),0);
  const fallback = pdfDialog.locator('.preview-fallback');
  for (const width of [1440, 375]) {
   await page.setViewportSize({width,height:850});
   const aligned = await fallback.evaluate(node => {
    const box = node.getBoundingClientRect();
    const actions = node.querySelector('.preview-fallback-actions');
    const container = node.closest('.preview-content').getBoundingClientRect();
    const buttons = [...actions.querySelectorAll('button')].map(button => button.getBoundingClientRect());
    const rows = Map.groupBy(buttons, button => Math.round(button.top));
    return Math.abs(box.left + box.width/2 - (container.left + container.width/2)) < 2 &&
      [...rows.values()].every(row => Math.abs((row[0].left+row.at(-1).right)/2 - (box.left+box.width/2)) < 2) &&
      actions.scrollWidth <= actions.clientWidth + 1;
   });
   assert.ok(aligned, `Preview message and actions are centered at ${width}px`);
  }
  await page.setViewportSize({width:1440,height:1000});
  previewDenied=false;
  await pdfDialog.getByRole('button',{name:'Retry preview',exact:true}).click();
  await pdfDialog.getByTitle('Preview of Report.pdf').waitFor();
  await pdfDialog.getByRole('button',{name:'Close preview',exact:true}).click();
  await page.getByRole('button',{name:'Up one folder'}).click();await table.getByRole('button',{name:'Operations',exact:true}).waitFor();
  await page.getByRole('button',{name:'Back',exact:true}).click();await fileButton.waitFor();
  await page.getByRole('button',{name:'Forward',exact:true}).click();await table.getByRole('button',{name:'Operations',exact:true}).waitFor();
  assert.equal(await page.getByRole('button',{name:'Access settings',exact:true}).count(),0);
  await page.getByRole('searchbox',{name:'Search files in this location'}).fill('summary');await page.getByRole('button',{name:'Search',exact:true}).click();await fileButton.waitFor();
  assert.ok(!(await page.getByRole('checkbox',{name:'Select all files on this page'}).isChecked()),'navigation clears selection');
  await page.getByRole('button',{name:'Clear search',exact:true}).click();
  await page.getByRole('navigation',{name:'Folder path'}).getByRole('button',{name:'All files',exact:true}).click();
  await page.getByRole('region',{name:'Recently added'}).getByText('Report.pdf').waitFor();
  for(const theme of ['light','dark']) {await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);await page.screenshot({path:join(artifacts,`${engine}-${theme}.png`),fullPage:true});}
  await page.evaluate(()=>document.documentElement.style.fontSize='24px');await page.setViewportSize({width:390,height:850});await page.screenshot({path:join(artifacts,`${engine}-mobile-large-text.png`),fullPage:true});
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+2),'table scroll remains contained with large text on narrow screens');
  assert.ok(await table.evaluate(e=>e.scrollWidth<=e.clientWidth+2),'filename and the action button fit at enlarged text size');
  {
   await page.setViewportSize({width:1440,height:950});
   await context.addInitScript(() => {
    if (location.pathname==='/__origin-workspace-review') {
     sessionStorage.setItem('mx_origin_access_token','synthetic-review-session');
     Object.defineProperty(navigator, 'clipboard', {
      value: {writeText: async text => sessionStorage.setItem('fixture-clipboard',text)},
     });
    }
   });
   await page.goto(base+'/__origin-workspace-review#files');
   const sidebar=page.getByRole('complementary',{name:'Workspace navigation'});
   const navigation=sidebar.getByRole('navigation',{name:'Main navigation'});
   const topbar=page.locator('.workspace-topbar');
   await sidebar.getByRole('button',{name:'My account',exact:true}).waitFor();
   assert.equal(await page.locator('.application').evaluate(element=>element.classList.contains('expanded-navigation')),false);
   await topbar.getByRole('button',{name:'Open navigation',exact:true}).click();
   await sidebar.getByText('Alex Chen').waitFor();
   await page.getByRole('region',{name:'Recently added'}).getByText('Report.pdf').waitFor();
   await table.getByRole('button',{name:'Quarterly summary.png',exact:true}).click();
   const refreshedListing=Promise.withResolvers();
   pauseListing=refreshedListing.promise;
   await topbar.getByRole('button',{name:'Refresh current workspace',exact:true}).click();
   await page.waitForFunction(()=>document.querySelector('.files-table')?.getAttribute('aria-busy')==='true');
   await table.getByRole('checkbox',{name:'Select Quarterly summary.png',exact:true}).waitFor();
   assert.ok(await table.getByRole('checkbox',{name:'Select Quarterly summary.png',exact:true}).isChecked());
   assert.match(await page.locator('.status-bar').innerText(),/1 selected/);
   pauseListing=undefined;
   refreshedListing.resolve();
   await page.waitForFunction(()=>document.querySelector('.files-table')?.getAttribute('aria-busy')==='false');
   assert.ok(await table.getByRole('checkbox',{name:'Select Quarterly summary.png',exact:true}).isChecked());
   await page.getByRole('button',{name:'Clear selection',exact:true}).click();

   const settingsButton=sidebar.getByRole('button',{name:'Personal settings',exact:true});
   await settingsButton.click();
   const settingsDialog=page.getByRole('dialog',{name:'Display and refresh',exact:true});
   await settingsDialog.getByRole('heading',{name:'Text and interface size'}).waitFor();
   const actionsVisible = dialog => {
    const footer = dialog.querySelector('footer').getBoundingClientRect();
    const fields = dialog.querySelector('.display-fields').getBoundingClientRect();
    return footer.bottom <= innerHeight && fields.bottom <= footer.top + 1 &&
      fields.height >= innerHeight * .48 &&
      dialog.scrollWidth <= dialog.clientWidth + 1;
   };
   assert.ok(await settingsDialog.evaluate(actionsVisible),'settings footer stays separate at desktop size');
   await page.screenshot({path:join(artifacts,`${engine}-display-settings.png`)});
   await page.setViewportSize({width:390,height:740});
   await settingsDialog.getByRole('button',{name:'200%',exact:true}).click();
   assert.ok(await settingsDialog.evaluate(actionsVisible),'settings actions remain reachable with enlarged text on mobile');
   await page.screenshot({path:join(artifacts,`${engine}-display-settings-enlarged.png`)});
   await page.setViewportSize({width:1440,height:950});
   await settingsDialog.getByRole('button',{name:'Cancel',exact:true}).click();
   await settingsDialog.waitFor({state:'hidden'});
   await page.waitForFunction(()=>document.documentElement.style.fontSize==='100%');
   assert.ok(await settingsButton.evaluate(el=>el===document.activeElement),'settings returns focus to its opener');

   await page.getByRole('region',{name:'Recently added'}).getByRole('button',{name:/Quarterly summary/}).click();
   const linkedPreview=page.getByRole('dialog',{name:'Quarterly summary.png',exact:true});
   const url=base+'/__origin-workspace-review#file?id=record%3A1';
   await linkedPreview.getByRole('button',{name:'Copy link',exact:true}).click();
   await linkedPreview.getByText('File link copied.').waitFor();
   assert.equal(await page.evaluate(()=>sessionStorage.getItem('fixture-clipboard')),url);
   const actions=linkedPreview.getByRole('button',{name:'Send file',exact:true});
   await actions.click();
   const send=page.getByRole('dialog',{name:'Send file',exact:true});
   await send.getByRole('button',{name:'Sam Rivera'}).click();
   await send.getByRole('textbox',{name:/Message/}).fill('Please review.');
   await send.getByRole('button',{name:'Send file',exact:true}).click();
   await send.getByRole('heading',{name:'Sent to Sam Rivera'}).waitFor();
   assert.equal(sentMessage.body,'Please review.\n\n#file?id=record%3A1');
   await send.getByRole('button',{name:'Done',exact:true}).click();
   await linkedPreview.getByRole('button',{name:'Close preview',exact:true}).click();
   await page.goto(base+`/__origin-workspace-review#collaboration?channel=${direct.uid}`);
   await page.getByRole('link',{name:'Open file',exact:true}).click();
   await linkedPreview.waitFor();
   await linkedPreview.getByRole('img').waitFor();
   await linkedPreview.getByRole('button',{name:'Close preview',exact:true}).click();
   assert.equal(new URL(page.url()).hash,`#collaboration?channel=${direct.uid}`);
   await page.getByRole('button',{name:'Add context',exact:true}).click();
   const contextInput=page.getByRole('textbox',{name:'Record or file to link'});
   const composer=page.getByRole('textbox',{name:'Message',exact:true});
   await composer.fill('Use this file.');
   await contextInput.fill('https://unrelated.invalid/__origin-workspace-review#file?id=record%3A1');
   await contextInput.press('Enter');
   assert.equal(await composer.inputValue(),'Use this file.');
   await contextInput.fill(url);
   await contextInput.press('Enter');
   await contextInput.fill('#file?id=record:1');
   await page.getByRole('button',{name:'Add link',exact:true}).click();
   assert.equal(await composer.inputValue(),'Use this file.\n\n#file?id=record%3A1');
   await page.getByRole('button',{name:'Send',exact:true}).click();
   await page.getByText('Use this file.',{exact:false}).waitFor();
   assert.equal(sentMessage.body,'Use this file.\n\n#file?id=record%3A1');
   await page.getByRole('button',{name:'Send file Chat sample.docx',exact:true}).click();
   const chatSend=page.getByRole('dialog',{name:'Send file',exact:true});
   await chatSend.getByText('Chat sample.docx',{exact:true}).waitFor();
   await chatSend.getByRole('button',{name:'Sam Rivera'}).click();
   await chatSend.getByRole('button',{name:'Send file',exact:true}).click();
   await chatSend.getByRole('heading',{name:'Sent to Sam Rivera'}).waitFor();
   assert.equal(sentMessage.body,'Please view this file.\n\n#file?id=message%3Achat-attachment');
   await chatSend.getByRole('button',{name:'Done',exact:true}).click();
   await page.goto(url);
   await linkedPreview.waitFor();
   await linkedPreview.getByRole('button',{name:'Close preview',exact:true}).click();
   fileLinkDenied=true;
   await page.goto(url);
   const unavailable=page.getByRole('dialog',{name:'File link',exact:true});
   await unavailable.getByRole('alert').getByText(/no longer has access/).waitFor();
   await unavailable.getByRole('button',{name:'Close',exact:true}).click();
   assert.equal(await linkedPreview.count(),0);
   fileLinkDenied=false;
   await page.goto(base+'/__origin-workspace-review#files');
   assert.ok(await page.locator('.application').evaluate(element=>element.classList.contains('expanded-navigation')));
   await page.screenshot({path:join(artifacts,`${engine}-origin-desktop.png`),fullPage:true});
   await sidebar.getByRole('button',{name:'Collapse navigation',exact:true}).click();
   assert.equal(await page.locator('.application').evaluate(element=>element.classList.contains('expanded-navigation')),false);
   const rail = await sidebar.boundingBox();
   const stage = await page.locator('.main-stage').boundingBox();
   assert.ok(rail && stage && Math.abs(rail.x)<1 && Math.abs(rail.x+rail.width-stage.x)<1,
    'the collapsed desktop rail occupies the space reserved by the content');
   const dashboardButton = await navigation.getByRole('button',{name:'Dashboard',exact:true}).boundingBox();
   const searchButton = await navigation.getByRole('button',{name:'Search workspace',exact:true}).boundingBox();
   assert.ok(dashboardButton && searchButton && Math.abs(dashboardButton.x-searchButton.x)<1 &&
    searchButton.y-dashboardButton.y-dashboardButton.height<12,
    'Search sits directly below Dashboard and aligns with it in the icon rail');
   await navigation.getByRole('button',{name:'Files',exact:true}).click();
   await page.screenshot({path:join(artifacts,`${engine}-origin-collapsed.png`),fullPage:true});
   await topbar.getByRole('button',{name:'Open navigation',exact:true}).click();
   await navigation.getByRole('button',{name:'Dashboard',exact:true}).click();
   await page.getByRole('heading',{name:'Dashboard',exact:true}).waitFor();
   await navigation.getByRole('button',{name:'EMX Drive',exact:true}).click();
   await page.getByRole('heading',{name:'EMX Drive',exact:true}).waitFor();
   await page.getByRole('navigation',{name:'Drive views',exact:true}).waitFor();
   await page.getByRole('button',{name:'More actions for Drive sample.txt',exact:true}).click();
   await page.getByRole('menuitem',{name:'Send file',exact:true}).click();
   const driveSend=page.getByRole('dialog',{name:'Send file',exact:true});
   await driveSend.getByText('Drive sample.txt',{exact:true}).waitFor();
   await driveSend.getByRole('button',{name:'Sam Rivera'}).click();
   await driveSend.getByRole('button',{name:'Send file',exact:true}).click();
   await driveSend.getByRole('heading',{name:'Sent to Sam Rivera'}).waitFor();
   assert.equal(sentMessage.body,'Please view this file.\n\n#file?id=drive%3Asaved-version');
   await driveSend.getByRole('button',{name:'Done',exact:true}).click();
   await navigation.getByRole('button',{name:'Administration',exact:true}).click();
   await page.getByRole('heading',{name:'Administration',exact:true}).waitFor();
   await page.getByRole('navigation',{name:'Administration sections'}).getByRole('button',{name:'Files access',exact:true}).click();
   const settings=page.getByRole('region',{name:'Files access',exact:true});
   await settings.getByRole('combobox',{name:'Default visibility for permitted users'}).selectOption('accessible');
   assert.ok(await settings.getByRole('combobox',{name:'Account',exact:true}).isDisabled(),'save the workspace policy before editing overrides');
   await settings.getByRole('checkbox',{name:'Enable the Files workspace'}).uncheck();
   await settings.getByRole('button',{name:'Save workspace policy',exact:true}).click();
   await settings.getByRole('status').filter({hasText:'Workspace policy saved.'}).waitFor();
   await navigation.getByRole('button',{name:'Files',exact:true}).click();
   const setup=page.getByRole('link',{name:'Open Files access in Administration'});
   await setup.click();
   await settings.getByRole('checkbox',{name:'Enable the Files workspace'}).check();
   await settings.getByRole('button',{name:'Save workspace policy',exact:true}).click();
   await settings.getByRole('status').filter({hasText:'Workspace policy saved.'}).waitFor();
   await navigation.getByRole('button',{name:'Collaboration',exact:true}).click();
   await page.getByRole('heading',{name:'Messages',exact:true}).waitFor();
   await navigation.getByRole('button',{name:'Files',exact:true}).click();
   await page.getByRole('region',{name:'Recently added'}).getByText('Report.pdf').waitFor();
   await topbar.getByRole('button',{name:'More workspace actions'}).click();
   await topbar.getByRole('menuitem',{name:'Change theme'}).click();
   await page.waitForFunction(()=>{
    const card=document.querySelector('.source-cards button');
    return document.documentElement.dataset.theme==='dark' &&
      card && getComputedStyle(card).backgroundColor === 'rgb(26, 30, 41)';
   });
   await page.screenshot({path:join(artifacts,`${engine}-origin-desktop-dark.png`),fullPage:true});
   await page.setViewportSize({width:390,height:850});
   await sidebar.waitFor({state:'hidden'});
   await topbar.getByRole('button',{name:'Open navigation',exact:true}).click();
   await sidebar.waitFor();
   await page.keyboard.press('Escape');
   await sidebar.waitFor({state:'hidden'});
   assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+2),'full workspace fits on mobile');
   await page.screenshot({path:join(artifacts,`${engine}-origin-mobile.png`),fullPage:true});
   accessLevel=2;
   const policyRequests=requests.filter(request=>request.path==='/mx/v1/files/policy').length;
   await page.goto(base+'/__origin-workspace-review?role=editor#admin?section=files-access');
   await page.getByRole('heading',{name:'Dashboard',exact:true}).waitFor();
   assert.equal(await page.getByRole('region',{name:'Files access',exact:true}).count(),0);
   assert.equal(requests.filter(request=>request.path==='/mx/v1/files/policy').length,policyRequests);
   await page.goto(base+'/__origin-discussion-review');
   const discussionLink=page.getByRole('link',{name:'Open file',exact:true});
   await discussionLink.waitFor();
   assert.equal(await discussionLink.getAttribute('href'),'#file?id=record%3A1');
   assert.equal(await discussionLink.count(),1,'external sites stay plain text');
  }
  assert.ok(ticketCounter>=3);assert.deepEqual(errors,[]);outcomes.push({engine,passed:true,requests:requests.length});await context.close();await browser.close();browser=null;
 }
 await writeFile(join(artifacts,'result.json'),JSON.stringify({passed:true,outcomes,scope:'controlled component UI; not native authorization or complete application proof'},null,2));console.log(JSON.stringify({passed:true,outcomes,artifacts}));
}catch(error){if(browser)for(const context of browser.contexts())for(const page of context.pages())await page.screenshot({path:join(artifacts,'failure.png'),fullPage:true}).catch(()=>{});await writeFile(join(artifacts,'failure.txt'),String(error.stack||error));throw error;}
finally{await browser?.close();await server.close();}
