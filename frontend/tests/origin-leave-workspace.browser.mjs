// Runs against an empty, disposable Origin preview with native PostgreSQL.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {readFile,realpath,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {chromium,firefox,request} from 'playwright';

assert.equal(process.env.MX_ORIGIN_LEAVE_TEST_CONFIRM,'empty-local-preview');
const origin=new URL(process.env.MX_ORIGIN_LEAVE_TEST_ORIGIN);
assert.equal(origin.hostname,'127.0.0.1');
assert.equal(origin.protocol,'https:');
const artifacts=await realpath(process.env.MX_ORIGIN_LEAVE_TEST_ARTIFACTS);
assert.ok(artifacts.startsWith('/mnt/HDD1TB001/mx-origin-tests/')||artifacts.startsWith('/mnt/HDD1TB002/mx-origin-tests/'));
const password=randomUUID()+'! disposable';
const env=await readFile(process.env.MX_ORIGIN_LEAVE_TEST_ENV,'utf8');
const bootstrap=env.match(/^AUTH_KEYS=(\S+)$/m)?.[1];
assert.ok(bootstrap);
const api=await request.newContext({baseURL:origin.href,ignoreHTTPSErrors:true});
const actors={};
const call=async(path,{actor,method='GET',data,status=200}={})=>{
  const response=await api.fetch(path,{method,data,headers:actor?{Authorization:'Bearer '+(actors[actor]?.access_token??actor)}:{}});
  assert.equal(response.status(),status,`${method} ${path} returned ${response.status()}: ${response.status()>=400?await response.text():''}`);
  return response.json();
};
const email=role=>`${role}@preview.invalid`;
async function changeAnimatedTab(button, panelSelector, direction) {
  const motion = await button.evaluate(async (tab, { panelSelector, direction }) => {
    const track = tab.closest('.tab-track');
    const marker = () => new DOMMatrixReadOnly(getComputedStyle(track, '::before').transform);
    const previous = marker();
    tab.focus();
    tab.click();
    let markerMoved = false;
    let panelMoved = false;
    const started = performance.now();
    while (performance.now() - started < 500) {
      await new Promise(requestAnimationFrame);
      const frame = marker();
      const target = Math.hypot(frame.m41 - tab.offsetLeft, frame.m42 - tab.offsetTop);
      const travelled = Math.hypot(frame.m41 - previous.m41, frame.m42 - previous.m42);
      markerMoved ||= travelled > 1 && target > 1;
      const panel = document.querySelector(panelSelector);
      if (panel) {
        const position = new DOMMatrixReadOnly(getComputedStyle(panel).transform).m41 * direction;
        panelMoved ||= position > 1 && position < 20;
      }
      if (markerMoved && panelMoved) break;
    }
    return { markerMoved, panelMoved };
  }, { panelSelector, direction });
  assert.deepEqual(motion, { markerMoved: true, panelMoved: true }, 'Tab selection moves the marker and the incoming panel');
}
let browser;
try{
  const status=await call('/mx/v1/auth/bootstrap/status');
  assert.equal(status.setup_required,true,'Refusing to write into an existing preview');
  await call('/mx/v1/auth/create',{method:'POST',data:{email:email('admin'),name:'Test administrator',password},actor:bootstrap,status:201});
  const login=role=>call('/mx/v1/auth/authenticate',{method:'POST',data:{email:email(role),password}});
  actors.admin=await login('admin');
  const people={requester:2,manager:1,reader:3};
  for(const [role,access_level] of Object.entries(people)){
    await call('/mx/v1/user/create',{actor:'admin',method:'POST',data:{email:email(role),name:role,password,access_level},status:201});
    actors[role]=await login(role);
  }
  const createModule=async(name,singular_name)=>(
    await call('/mx/v1/admin/modules',{actor:'admin',method:'POST',data:{name,singular_name},status:201})
  ).module;
  const staff=await createModule('Staff','Staff member');
  const requests=await createModule('Time off requests','Request');
  const base=`/mx/v1/modules/${requests.uid}`;
  const field=(module,key,label,field_type,config={},required=false)=>call(
    `/mx/v1/admin/modules/${module.uid}/fields`,
    {actor:'admin',method:'POST',data:{key,label,field_type,required,searchable:field_type==='text',config},status:201}
  );
  await field(staff,'name','Full name','text',{},true);
  await field(staff,'balance','Days available','decimal');
  const employee=await call(`/mx/v1/modules/${staff.uid}/records`,{actor:'admin',method:'POST',data:{values:{name:'Taylor Sample',balance:5}},status:201});
  await call(`/mx/v1/modules/${staff.uid}/workspace`,{actor:'admin',method:'PUT',data:{revision:0,layout:{
    default_view:'staff',views:[{id:'staff',kind:'cards',name:'Staff directory',title_field:'name',fields:['balance']}],
  }}});
  await field(requests,'title','Request title','text',{},true);
  await field(requests,'staff','Staff member','relationship',{target_module_uid:staff.uid,label_field:'name'},true);
  await field(requests,'category','Request category','select',{options:['Leave','Time off']},true);
  await field(requests,'leave_type','Leave type','select',{
    options:['Annual','Wellness'],form_rules:{
      visible_when:{match:'all',conditions:[{field:'category',operator:'eq',value:'Leave'}]},
    },
  });
  await field(requests,'start_date','Start date','date',{},true);
  await field(requests,'end_date','End date','date',{},true);
  await field(requests,'days','Requested days','decimal',{},true);
  await field(requests,'reason','Reason','long_text');
  const optionalFile=await field(requests,'form','Request form file','attachments');
  for(const role of Object.keys(people)){
    const path=`/mx/v1/admin/accounts/${actors[role].uid}/modules`;
    const grant=await call(path,{actor:'admin'});
    const grants=[staff,requests].map(module=>({
      module_uid:module.uid,can_read:true,can_create:module===requests&&role==='requester',
      can_update:module===requests&&role!=='reader',can_report:false,
      can_attachments:true,can_configure:false,can_delete:false,
    }));
    await call(path,{actor:'admin',method:'PUT',data:{revision:grant.revision,grants}});
  }
  const invalidLayout={default_view:'q',views:[{id:'q',kind:'queue',name:'Approvals'}]};
  await call(base+'/workspace',{actor:'admin',method:'PUT',data:{revision:0,layout:invalidLayout},status:400});

  const errors=[];
  const engine=process.env.MX_ORIGIN_LEAVE_TEST_BROWSER||'chromium';
  const browserType=({chromium,firefox})[engine];
  assert.ok(browserType);
  browser=await browserType.launch({
    headless:true,executablePath:process.env.MX_ORIGIN_LEAVE_TEST_EXECUTABLE||browserType.executablePath(),
    ...(engine==='chromium'?{args:['--no-sandbox','--mute-audio']}:{}),
  });
  async function openAs(actor,hash){
    const context=await browser.newContext({ignoreHTTPSErrors:true,viewport:{width:1280,height:900},reducedMotion:'no-preference'});
    const page=await context.newPage();
    page.on('pageerror',error=>errors.push(error.message));
    await page.goto(origin.href);
    await page.getByLabel('Email',{exact:true}).fill(email(actor));
    await page.getByLabel('Password',{exact:true}).fill(password);
    await page.getByRole('button',{name:'Sign in',exact:true}).click();
    await page.locator('.sidebar').waitFor();
    await page.goto(origin.href+hash);
    return page;
  }

  const moduleHash=`#module/${requests.uid}`;
  const admin=await openAs('admin',`#admin?module=${requests.uid}`);
  // Display settings must load and preserve their draft while login's inbox
  // request is still pending, even when saved appearance already exists.
  const preferences='/mx/v1/account/preferences';
  const initial=await call(preferences,{actor:'admin'});
  await call(preferences,{actor:'admin',method:'PUT',data:{
    revision:initial.revision,preferences:{...initial.preferences,font_family:'mono',font_size_px:24}
  }});
  const inboxRoute=/\/mx\/v1\/notifications\?unread_only=false$/;
  let resolveInbox;
  const inboxStarted=admin.waitForRequest(inboxRoute,{timeout:10000});
  const inboxReleased=new Promise(resolve=>{resolveInbox=resolve;});
  const holdInbox=async route=>{
    await inboxReleased;
    await route.continue();
  };
  await admin.route(inboxRoute,holdInbox,{times:1});
  try {
    await admin.reload();
    await inboxStarted;
    await admin.getByRole('button',{name:'Personal settings',exact:true}).click();
    const settings=admin.getByRole('dialog',{name:'Display and refresh'});
    const font=settings.getByRole('combobox',{name:'Interface font',exact:true});
    await font.waitFor({timeout:8000});
    assert.equal(await font.inputValue(),'mono');
    await font.selectOption('');
    await settings.getByRole('button',{name:'Use administrator text size',exact:true}).click();
    const inboxReturned=admin.waitForResponse(inboxRoute,{timeout:10000});
    resolveInbox();
    await (await inboxReturned).finished();
    await settings.getByRole('button',{name:'Save preferences',exact:true}).click();
    await settings.waitFor({state:'hidden',timeout:8000});
    const saved=await call(preferences,{actor:'admin'});
    assert.equal(saved.preferences.font_family,null);
    assert.equal(saved.preferences.font_size_px,null);
    console.log(`${engine}: returning to administrator appearance survived a delayed background inbox refresh`);
  } finally {
    resolveInbox();
    await admin.unroute(inboxRoute,holdInbox);
  }
  await admin.getByRole('heading',{name:'Set up Time off requests',exact:true}).waitFor();
  await admin.screenshot({path:join(artifacts,'setup-guide.png')});
  await admin.getByRole('button',{name:'Open Process & actions',exact:true}).click();
  await admin.getByRole('button',{name:'Leave & time off',exact:true}).click();
  await admin.getByRole('combobox',{name:/^Queue title field/}).selectOption('title');
  await admin.getByLabel('Enable this process for Time off requests').check();
  await admin.getByRole('button',{name:'Save process',exact:true}).click();
  await admin.getByText(/Process saved and enabled/).waitFor();
  const navigation=admin.getByRole('navigation',{name:'Module configuration sections'});
  await navigation.getByRole('button',{name:'Notifications',exact:true}).click();
  const activePolicy=admin.getByRole('region',{name:'Module notifications'});
  await activePolicy.getByRole('checkbox',{name:'The person assigned to the record',exact:true}).uncheck();
  await activePolicy.getByRole('button',{name:'Save notifications',exact:true}).click();
  await activePolicy.getByText('Notification settings saved.',{exact:true}).waitFor();
  await admin.screenshot({path:join(artifacts,'module-notifications.png')});

  await changeAnimatedTab(navigation.getByRole('button',{name:'Views & layout',exact:true}),'.module-section-content',-1);
  const builder=admin.getByRole('region',{name:'Module layout builder'});
  const preview=builder.locator('.preview-surface');
  const viewName=builder.getByRole('textbox',{name:'View name',exact:true});
  await builder.getByRole('button',{name:/^Collect information in a form/}).click();
  await viewName.fill('New request');
  await preview.locator('h2').filter({hasText:'New request'}).waitFor();
  await builder.getByRole('button',{name:'Add another screen',exact:true}).click();
  await builder.getByRole('button',{name:/^List records in a table/}).click();
  await viewName.fill('Request history');
  await builder.getByRole('button',{name:'Add another screen',exact:true}).click();
  await builder.getByRole('button',{name:/^Give reviewers an approval queue/}).click();
  await viewName.fill('Approvals');
  await builder.getByRole('button',{name:'Move Approvals earlier',exact:true}).click();
  const steps=builder.getByRole('navigation',{name:'Layout steps'});
  await changeAnimatedTab(steps.getByRole('button',{name:'Choose what to show',exact:true}),'.step-content',1);
  await builder.getByRole('list',{name:'Screens in this module'}).getByRole('button',{name:'Request history',exact:true}).click();
  for(const field of ['Request title','Start date','Requested days']){
    await builder.getByRole('checkbox',{name:field,exact:true}).check();
  }
  await builder.getByRole('button',{name:'Move Requested days earlier',exact:true}).click();
  await preview.locator('.records-table thead th').filter({hasText:'Requested days'}).waitFor();
  const order=await preview.locator('.records-table thead th').allTextContents();
  assert.ok(order.join(' ').indexOf('Requested days')<order.join(' ').indexOf('Start date'));
  await builder.getByRole('button',{name:/^New request/}).click();
  await builder.getByRole('button',{name:'Add a section',exact:true}).click();
  const section=builder.getByRole('group',{name:'New section',exact:true});
  await section.getByRole('checkbox',{name:'Start date',exact:true}).check();
  await section.getByRole('checkbox',{name:'End date',exact:true}).check();
  await section.getByRole('textbox',{name:'Section name',exact:true}).fill('Request dates');
  await preview.locator('h3').filter({hasText:'Request dates'}).waitFor();
  assert.equal((await call(base+'/workspace',{actor:'requester'})).revision,0,'Preview never persists a draft');
  await builder.getByRole('button',{name:/Next: preview & save/}).click();
  await admin.screenshot({path:join(artifacts,'layout-builder.png')});
  await builder.getByRole('button',{name:'Save workspace layout',exact:true}).click();
  await admin.getByText('Workspace saved for Time off requests.',{exact:true}).waitFor();
  const savedLayout=await call(base+'/workspace',{actor:'requester'});
  assert.deepEqual(savedLayout.layout.views.map(view=>view.kind),['form','queue','records']);

  const requester=await openAs('requester',`#module/${staff.uid}`);
  await requester.getByRole('searchbox',{name:'Search this collection'}).fill('taylor');
  await requester.getByRole('button',{name:'Search',exact:true}).click();
  await requester.getByRole('button',{name:'Taylor Sample',exact:true}).waitFor();
  assert.ok((await requester.locator('.collection-grid').innerText()).includes('Days available'));

  await requester.goto(origin.href+moduleHash);
  const form=requester.getByRole('region',{name:'New request',exact:true});
  await form.waitFor();
  assert.equal(await requester.getByRole('dialog').count(),0);
  await form.getByRole('textbox',{name:/Request title/}).fill('Example annual leave');
  await form.getByRole('combobox',{name:'Choose Staff member'}).selectOption(employee.uid);
  await form.getByRole('combobox',{name:/Request category/}).selectOption('Time off');
  assert.equal(await form.getByRole('combobox',{name:/Leave type/}).count(),0);
  await form.getByRole('combobox',{name:/Request category/}).selectOption('Leave');
  await form.getByRole('combobox',{name:/Leave type/}).selectOption('Annual');
  await form.getByLabel(/^Start date/).fill('2026-11-25');
  await form.getByLabel(/^End date/).fill('2026-11-25');
  await form.getByRole('spinbutton',{name:/Requested days/}).fill('0.5');
  await form.getByRole('textbox',{name:'Reason',exact:true}).fill('Personal appointment');
  await form.locator(`[data-field-uid="${optionalFile.uid}"] input[type=file]:enabled`).setInputFiles({
    name:'queue-persistence.txt',mimeType:'text/plain',buffer:Buffer.from('Synthetic file kept in the unsaved form'),
  });
  const queuedFile = form.getByRole('button',{name:'Remove queue-persistence.txt',exact:true});
  await queuedFile.waitFor();
  const refreshedLayout=requester.waitForResponse(response =>
    new URL(response.url()).pathname===base+'/workspace'&&response.request().method()==='GET');
  await call(base+'/workspace',{actor:'admin',method:'PUT',data:savedLayout});
  await (await refreshedLayout).finished();
  await queuedFile.waitFor();
  const tabs=requester.getByRole('navigation',{name:'Module views'});
  await changeAnimatedTab(tabs.getByRole('button',{name:'Approvals',exact:true}),'.module-workspace > .tab-panel',1);
  await requester.getByRole('region',{name:'Approvals',exact:true}).waitFor();
  await changeAnimatedTab(tabs.getByRole('button',{name:'New request',exact:true}),'.module-workspace > .tab-panel',-1);
  async function setPersonalMotion(reduce) {
    await requester.getByRole('button',{name:'Personal settings',exact:true}).click();
    const settings=requester.getByRole('dialog',{name:'Display and refresh'});
    await settings.getByRole('checkbox',{name:'Reduce animation and motion',exact:true}).setChecked(reduce);
    await settings.getByRole('button',{name:'Save preferences',exact:true}).click();
    await settings.waitFor({state:'hidden'});
    assert.equal((await call(preferences,{actor:'requester'})).preferences.reduced_motion,reduce);
  }
  for (const via of ['app', 'system']) {
    if (via==='app') await setPersonalMotion(true);
    else await requester.emulateMedia({reducedMotion:'reduce'});
    const queueTab=tabs.getByRole('button',{name:'Approvals',exact:true});
    assert.equal(await queueTab.evaluate(async tab=>{
      tab.click();
      await new Promise(requestAnimationFrame);
      const panel=document.querySelector('.module-workspace > .tab-panel');
      const marker=getComputedStyle(tab.closest('.tab-track'),'::before');
      return panel.getAnimations().length===0 && Number.parseFloat(marker.transitionDuration)<0.001;
    }),true,`Tabs respect ${via} reduced motion`);
    await tabs.getByRole('button',{name:'New request',exact:true}).click();
    if(via==='app') await setPersonalMotion(false);
    else await requester.emulateMedia({reducedMotion:'no-preference'});
  }
  assert.equal(await form.getByRole('textbox',{name:/Request title/}).inputValue(),'Example annual leave');
  await form.getByText('queue-persistence.txt',{exact:false}).waitFor();
  await requester.waitForFunction(()=>document.querySelector('.module-workspace > .tab-panel')?.getAnimations().length===0);
  await form.getByRole('button',{name:'Remove queue-persistence.txt',exact:true}).click();
  await requester.screenshot({path:join(artifacts,'request-form.png')});
  await requester.setViewportSize({width:390,height:844});
  await requester.evaluate(()=>document.documentElement.style.fontSize='22px');
  assert.ok(await form.evaluate(node=>{
    const bounds=node.getBoundingClientRect();
    return bounds.left>=0&&bounds.right<=window.innerWidth+1&&node.scrollWidth<=node.clientWidth+1;
  }),'The request form fits a narrow screen with enlarged text');
  await requester.screenshot({path:join(artifacts,'request-form-mobile.png')});
  await requester.evaluate(()=>document.documentElement.style.removeProperty('font-size'));
  await requester.setViewportSize({width:1280,height:900});
  await form.getByRole('button',{name:'Save Request',exact:true}).click();
  await requester.getByRole('button',{name:'Open saved record',exact:true}).click();
  async function chooseDecision(page,label,note=''){
    const dialog=page.getByRole('dialog');
    const panel=dialog.getByRole('region',{name:'Record process',exact:true});
    await panel.getByRole('button',{name:label,exact:true}).click();
    if(note)await panel.getByLabel(/Action note/).fill(note);
    await panel.getByRole('button',{name:`Confirm ${label.toLowerCase()}`,exact:true}).click();
    await panel.getByText('Action saved to EMX with a record snapshot.',{exact:true}).waitFor();
  }
  await chooseDecision(requester,'Submit request');
  await requester.getByRole('dialog').getByRole('button',{name:'Close',exact:true}).click();

  const manager=await openAs('manager',moduleHash);
  const managerTabs=manager.getByRole('navigation',{name:'Module views'});
  await managerTabs.getByRole('button',{name:'Approvals',exact:true}).click();
  const queue=manager.getByRole('region',{name:'Approvals',exact:true});
  await queue.getByRole('combobox',{name:'Stage',exact:true}).selectOption('supervisor');
  await queue.getByRole('searchbox',{name:'Search by title'}).fill('EXAMPLE');
  await queue.getByRole('button',{name:'Search',exact:true}).click();
  await queue.getByRole('row').filter({hasText:'Example annual leave'}).getByRole('button',{name:'Review record',exact:true}).waitFor();
  await manager.screenshot({path:join(artifacts,'approval-queue.png')});
  await queue.getByRole('button',{name:'Review record',exact:true}).click();
  await chooseDecision(manager,'Verify availability','Availability confirmed');
  // A refresh may start between approval clicks. The visible revision is
  // still usable while the read is pending, and MX checks it when saving.
  const workflowPanel = manager.getByRole('region',{name:'Record process',exact:true});
  await manager.evaluate(() => {
    const originalFetch = window.fetch;
    let resume;
    const held = new Promise(resolve => { resume = resolve; });
    window.workflowTestRefresh = {
      started: false,
      release() { window.fetch = originalFetch; resume(); }
    };
    window.fetch = async (input, options) => {
      if ((options?.method || 'GET') === 'GET' && /\/records\/[^/]+\/workflow$/.test(String(input))) {
        window.workflowTestRefresh.started = true;
        await held;
      }
      return originalFetch.call(window, input, options);
    };
  });
  try {
    // A live event may already have started the read. Otherwise request one.
    await manager.waitForFunction(() => window.workflowTestRefresh.started
      || document.querySelector('.record-process header button')?.disabled === false, null, {timeout:10000});
    await workflowPanel.getByRole('button',{name:'Refresh process',exact:true}).evaluate(button => {
      if (!window.workflowTestRefresh.started && !button.disabled) button.click();
    });
    await manager.waitForFunction(() => window.workflowTestRefresh.started, null, {timeout:10000});
    await workflowPanel.getByRole('button',{name:'Countersign request',exact:true}).click({timeout:5000});
    await workflowPanel.getByLabel(/Action note/).fill('Confirmed by a manager');
    await workflowPanel.getByRole('button',{name:'Confirm countersign request',exact:true}).click({timeout:5000});
    await workflowPanel.getByText('Action saved to EMX with a record snapshot.',{exact:true}).waitFor();
  } finally {
    await manager.evaluate(() => window.workflowTestRefresh.release());
  }
  assert.equal(await manager.getByRole('dialog').getByRole('button',{name:'Grant request',exact:true}).count(),0);

  await admin.goto(origin.href+moduleHash);
  await admin.getByRole('navigation',{name:'Module views'}).getByRole('button',{name:'Approvals',exact:true}).click();
  const adminQueue=admin.getByRole('region',{name:'Approvals',exact:true});
  await adminQueue.getByRole('combobox',{name:'Stage',exact:true}).selectOption('final_review');
  await adminQueue.getByRole('button',{name:'Review record',exact:true}).click();
  await chooseDecision(admin,'Grant request','Approved for this test');
  await admin.getByRole('dialog').getByRole('button',{name:'Decision history',exact:true}).click();
  await admin.getByText('Approved for this test',{exact:true}).waitFor();
  await admin.getByText('Availability confirmed',{exact:true}).waitFor();

  const reader=await openAs('reader',moduleHash);
  await reader.getByText(/Ask its administrator for permission to create/).waitFor();
  assert.equal(await reader.getByRole('region',{name:'New request',exact:true}).count(),0);
  await reader.getByRole('navigation',{name:'Module views'}).getByRole('button',{name:'Approvals',exact:true}).click();
  await reader.getByRole('region',{name:'Approvals',exact:true}).getByText('Granted',{exact:true}).last().waitFor();
  await call(base+'/records',{actor:'reader',method:'POST',data:{values:{title:'Denied test'}},status:403});

  const records=await call(base+'/records',{actor:'admin'});
  const recordUid=records.data.find(row=>row.values.title==='Example annual leave').uid;
  const recordUrl=origin.href+moduleHash+'?record='+recordUid;
  await requester.goto(origin.href+'#dashboard?inbox=1');
  const inbox=requester.getByRole('region',{name:'My inbox',exact:true});
  await inbox.waitFor();
  await inbox.getByRole('searchbox',{name:'Search notifications',exact:true}).fill('example ANNUAL');
  await inbox.getByRole('button',{name:'Search',exact:true}).click();

  // Route an assignment and a reply through the UI. Only the creator should
  // receive the reply because the administrator disabled assignee reply alerts.
  await admin.goto(recordUrl);
  const details=admin.locator('.record-dialog');
  await details.getByRole('button',{name:'Discussion',exact:true}).click();
  const discussion=details.getByRole('region',{name:'Discussion',exact:true});
  await discussion.getByRole('button',{name:'Assign record',exact:true}).click();
  await discussion.getByRole('button',{name:'manager',exact:true}).click();
  await discussion.getByText('Assignment saved.',{exact:true}).waitFor();
  await discussion.getByRole('textbox',{name:'Write a reply',exact:true}).fill('Please include the confirmation number.');
  await discussion.getByRole('button',{name:'Post reply',exact:true}).click();
  await discussion.getByText('Reply posted.',{exact:true}).waitFor();
  const replyNotice=inbox.getByRole('button',{name:/New reply on your record/});
  await replyNotice.waitFor();
  await requester.screenshot({path:join(artifacts,'personal-inbox.png')});
  await replyNotice.click();
  await requester.locator('[data-focused-reply="true"]').getByText('Please include the confirmation number.',{exact:true}).waitFor();

  const managerInbox=await call('/mx/v1/notifications',{actor:'manager'});
  assert.ok(managerInbox.notifications.some(item=>item.kind==='record.assigned'&&item.target_uid===recordUid));
  assert.ok(managerInbox.notifications.every(item=>item.kind!=='record.reply'));
  const readerInbox=await call('/mx/v1/notifications',{actor:'reader'});
  assert.ok(readerInbox.notifications.every(item=>item.target_uid!==recordUid));
  await requester.goto(origin.href+'#dashboard?inbox=1');
  await inbox.getByRole('searchbox',{name:'Search notifications',exact:true}).fill('Example annual');
  await inbox.getByRole('button',{name:'Search',exact:true}).click();
  await replyNotice.waitFor();
  assert.equal(await replyNotice.locator('.notification-item-meta i').count(),0,'Read replies are searchable');
  // Prove the live inbox is quiet for ordinary changes.
  const before=await call('/mx/v1/notifications',{actor:'requester'});
  const latest=await call(base+'/records/'+recordUid,{actor:'admin'});
  await call(base+'/records/'+recordUid,{actor:'admin',method:'PATCH',data:{base_revision:latest.revision,changes:{reason:'Ordinary correction'}}});
  assert.equal((await call('/mx/v1/notifications',{actor:'requester'})).notifications.length,before.notifications.length);

  await details.getByRole('button',{name:'Close',exact:true}).click();
  const sidebar=admin.getByRole('navigation',{name:'Main navigation'});
  await changeAnimatedTab(sidebar.getByRole('button',{name:'Administration',exact:true}),'.main-stage > .admin-page',1);
  assert.deepEqual(errors,[]);
  for(const context of browser.contexts())await context.close();
  await browser.close();
  browser=undefined;
  console.log(`${engine}: manual layout with live preview, staff search, conditional form, three-stage approval, targeted live inbox, search and deep link passed against PostgreSQL`);
}catch(error){
  for(const [i,context] of (browser?.contexts()||[]).entries()){
    for(const [j,page] of context.pages().entries()){
      await page.screenshot({path:join(artifacts,`failure-${i}-${j}.png`)}).catch(()=>{});
      const snapshot=await page.locator('body').ariaSnapshot().catch(()=>null);
      if(snapshot)await writeFile(join(artifacts,`failure-${i}-${j}.txt`),snapshot);
    }
  }
  throw error;
}finally{
  await browser?.close();
  await api.dispose();
}
