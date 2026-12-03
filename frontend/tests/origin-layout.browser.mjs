// Requires a fresh loopback preview using disposable PostgreSQL and N1 storage.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { chromium, firefox, request } from 'playwright';

assert.equal(process.env.MX_ORIGIN_LAYOUT_TEST_CONFIRM, 'empty-local-preview');
const origin = new URL(process.env.MX_ORIGIN_LAYOUT_TEST_URL);
assert.equal(origin.protocol, 'https:');
assert.equal(origin.hostname, '127.0.0.1');
const credentials = await readFile(process.env.MX_ORIGIN_LAYOUT_TEST_ENV, 'utf8');
const setup = credentials.match(/^AUTH_KEYS=(\S+)$/m)?.[1];
assert.ok(setup);
const api = await request.newContext({ baseURL:origin.href, ignoreHTTPSErrors:true });
const accounts = {};
const password = randomUUID()+'! disposable example';
const email = role => `${role}@layout.test.invalid`;
const base = module => `/mx/v1/modules/${module.uid}`;
const run = async (path, { actor, method='GET', status=200, data } = {}) => {
  const token = accounts[actor]?.access_token || actor;
  const response = await api.fetch(path, { method,data,headers:token?{Authorization:'Bearer '+token}:{} });
  assert.equal(response.status(), status, `${method} ${path}: ${response.status() >= 400 ? await response.text() : ''}`);
  return response;
};
const json = async (path, options) => (await run(path, options)).json();
const field = (module,key,label,type,config={}) => json(`/mx/v1/admin/modules/${module.uid}/fields`, {
  actor:'admin',method:'POST',status:201,data:{key,label,field_type:type,searchable:type==='text',config},
});
const record = (module,actor,values) => json(base(module)+'/records', {
  actor,method:'POST',status:201,data:{values,operation_uid:randomUUID()},
});

function twoPagePdf() {
  const stream = (gray, drawing) => {
    const content = `${gray} G ${drawing} S\n`;
    return `<< /Length ${content.length} >>\nstream\n${content}endstream`;
  };
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 360 240] /Contents 5 0 R /Resources << >> >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 260] /Contents 6 0 R /Resources << >> >>',
    stream('0', '20 20 310 190 re'),
    stream('0', '25 25 360 200 re 210 25 m 210 225 l 25 125 m 385 125 l'),
  ];
  let pdf = '%PDF-1.4\n';
  const offsets = objects.map((object,i)=>{const start=pdf.length;pdf+=`${i+1} 0 obj\n${object}\nendobj\n`;return start;});
  const xref = pdf.length;
  pdf += `xref\n0 ${objects.length+1}\n0000000000 65535 f \n`;
  for (const offset of offsets) pdf += `${String(offset).padStart(10,'0')} 00000 n \n`;
  return Buffer.from(pdf+`trailer\n<< /Size ${objects.length+1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`);
}

let browser, page;
try {
  assert.equal((await json('/mx/v1/auth/bootstrap/status')).setup_required,true,'Refusing a populated workspace');
  for (const [role,access_level] of [['admin',0],['staff',2],['map-only',3]]) {
    await run(role==='admin'?'/mx/v1/auth/create':'/mx/v1/user/create', {
      actor:role==='admin'?setup:'admin',method:'POST',status:201,data:{email:email(role),name:role,password,access_level},
    });
    accounts[role]=await json('/mx/v1/auth/authenticate',{method:'POST',data:{email:email(role),password}});
  }
  const make=async(name,config={}) => (await json('/mx/v1/admin/modules',{actor:'admin',method:'POST',status:201,data:{name,singular_name:name,config}})).module;
  const site=await make('Location register');
  const people=await make('People register',{record_visibility:'creator'});
  await field(site,'code','Plot code','text');
  await field(site,'internal','Internal reference','text',{access_scope:'administrators'});
  await field(people,'name','Full name','text');
  const reference=await field(people,'note','Reference','text');
  await field(people,'status','Entry status','select',{options:['Pending','Closed','Active']});
  await json(`/mx/v1/admin/modules/${people.uid}/fields`, {
    actor:'admin',method:'POST',status:201,data:{
      key:'review_state',label:'Review state',field_type:'select',searchable:true,
      config:{options:['READY'],option_details:[{value:'READY',label:'Ready for review'}]},
    },
  });
  const attachment=await field(people,'files','Supporting documents','attachments');
  await field(people,'secret','Private note','text',{access_scope:'administrators'});
  await field(people,'combined','Combined note','formula',{result_type:'text',parts:['name','secret'],separator:' ',access_scope:'administrators'});
  await field(people,'location','Plot location','relationship',{target_module_uid:site.uid,label_field:'code'});
  for (const role of ['staff','map-only']) {
    const path=`/mx/v1/admin/accounts/${accounts[role].uid}/modules`;
    const {revision}=await json(path,{actor:'admin'});
    const grants=[site,...(role==='staff'?[people]:[])].map(module=>({
      module_uid:module.uid,can_read:true,can_create:module===people,can_update:false,
      can_report:false,can_attachments:false,can_configure:false,can_delete:false,
    }));
    await run(path,{actor:'admin',method:'PUT',data:{revision,grants}});
  }
  const first=await record(site,'admin',{code:'B-14',internal:'RESTRICTED%_519'});
  const second=await record(site,'admin',{code:'C-02'});
  const visible=await record(people,'staff',{name:'Elena Sample',note:'REFERENCE-778',location:first.uid,status:'Active',review_state:'READY'});
  const privateRecord=await record(people,'admin',{name:'Private Sample',secret:'CONFIDENTIAL-339',location:first.uid,status:'Pending'});
  await record(people,'admin',{name:'Elena Sample',note:'Different matched area',location:second.uid});

  const policyPath=base(people)+'/notification-policy';
  const policy=await json(policyPath,{actor:'admin'});
  await run(policyPath,{actor:'admin',method:'PUT',data:{...policy,policy:{...policy.policy,status_field:'status',status_creator:true}}});
  const uploaded=await api.post(`/mx/v1/records/${visible.uid}/attachments/fields/${attachment.uid}`,{
    headers:{Authorization:'Bearer '+accounts.admin.access_token},
    multipart:{base_revision:String(visible.revision),operation_uid:randomUUID(),files:{
      name:'Example permit.pdf',mimeType:'application/pdf',buffer:twoPagePdf()
    }},
  });
  assert.ok(uploaded.ok(),await uploaded.text());
  const search = async (q,actor,limit=30) => (await json(
    '/mx/v1/search?'+new URLSearchParams({q,limit:String(limit)}), {actor}
  )).results;
  assert.equal((await search('ELENA','admin')).length,2);
  assert.equal((await search('elena','admin',1)).length,1);
  assert.deepEqual((await search('ElEnA','staff')).map(result=>result.uid),[visible.uid]);
  assert.deepEqual(await search('elena','map-only'),[]);
  const lookupModules = async (q, actor) => (await json(
    '/mx/v1/search?' + new URLSearchParams({q}), {actor}
  )).modules;
  assert.deepEqual((await lookupModules('people register','staff')).map(module=>module.uid),[people.uid]);
  assert.deepEqual(await lookupModules('people register','map-only'),[]);
  assert.deepEqual((await search('b-14 elena','staff')).map(result=>result.uid),[visible.uid]);
  assert.deepEqual((await search('ready for review','staff')).map(result=>result.uid),[visible.uid]);
  const records = async (actor, q, match='contains') => (await json(
    base(people) + '/records?' + new URLSearchParams({q,match}), {actor}
  )).data.map(record=>record.uid);
  assert.deepEqual(await records('staff','b-14 elena'),[visible.uid]);
  assert.deepEqual(await records('staff','ready for review','exact'),[visible.uid]);
  assert.deepEqual(await records('staff','b-1','prefix'),[visible.uid]);
  assert.deepEqual(await records('staff','b-1','exact'),[]);
  assert.deepEqual(await search('Private Sample','staff'),[]);
  assert.deepEqual((await search('rEsTrIcTeD%_519','admin')).map(result=>result.uid),[first.uid]);
  assert.deepEqual(await search('restricted%_519','map-only'),[]);
  assert.deepEqual(await search('%_','staff'),[]);
  assert.equal((await search('example PERMIT','admin'))[0]?.context,'File: Example permit.pdf');
  assert.deepEqual(await search('Example permit','staff'),[]);

  const {attachments:[permit],record_revision: originalRevision} = await uploaded.json();
  const permitPath = `/mx/v1/records/${visible.uid}/attachments/${permit.uid}`;
  const permitRecordPath = base(people) + '/records/' + visible.uid;
  const {versions:[originalVersion]} = await json(permitRecordPath+'/versions',{actor:'admin'});
  const originalBytes = await (await run(permitPath+'/download',{actor:'admin'})).body();
  const changeName = (name, base_revision) => ({name,base_revision});
  await run(permitPath,{actor:'staff',method:'PATCH',status:403,data:changeName('Denied.pdf',originalRevision)});
  await run(permitPath,{actor:'admin',method:'PATCH',status:400,data:changeName('../Invalid.pdf',originalRevision)});
  const renamed = await json(permitPath,{actor:'admin',method:'PATCH',data:changeName('Reviewed permit.pdf',originalRevision)});
  assert.equal(renamed.record_revision,originalRevision+1);
  assert.equal(renamed.attachment.uid,permit.uid);
  assert.equal(renamed.attachment.file_name,'Reviewed permit.pdf');
  await run(permitPath,{actor:'admin',method:'PATCH',status:409,data:changeName('Stale.pdf',originalRevision)});
  assert.deepEqual(await (await run(permitPath+'/download',{actor:'admin'})).body(),originalBytes);
  assert.deepEqual(await search('Example permit','admin'),[]);
  assert.equal((await search('Reviewed permit','admin'))[0]?.context,'File: Reviewed permit.pdf');
  const {policy: filePolicy} = await json('/mx/v1/files/policy',{actor:'admin'});
  await run('/mx/v1/files/policy',{actor:'admin',method:'PUT',data:{...filePolicy,enabled:true,browse_levels:[2]}});
  const browserRename = '/mx/v1/files/rename/' + encodeURIComponent('record:'+permit.uid);
  await run(browserRename,{actor:'staff',method:'PATCH',status:404,data:changeName('Denied.pdf',renamed.record_revision)});
  const browserPermit = (await json('/mx/v1/files?flat=true&q=Reviewed%20permit',{actor:'admin'})).entries[0]?.file;
  assert.equal(browserPermit?.rename_revision,renamed.record_revision);

  const editorAccessPath = `/mx/v1/admin/accounts/${accounts.staff.uid}/modules`;
  const initialAccess = await json(editorAccessPath,{actor:'admin'});
  const initialGrants = initialAccess.modules.map(module=>module.grant);
  const grantAttachmentRead = initialGrants.map(grant=>grant.module_uid === people.uid ? {...grant,can_attachments:true} : grant);
  const setEditorGrants = async grants => {
    const {revision} = await json(editorAccessPath,{actor:'admin'});
    await run(editorAccessPath,{actor:'admin',method:'PUT',data:{revision,grants}});
  };
  await setEditorGrants(grantAttachmentRead);
  const readOnlyPermit = (await json('/mx/v1/files?flat=true&q=Reviewed%20permit',{actor:'staff'})).entries[0]?.file;
  assert.equal(readOnlyPermit?.id,browserPermit.id);
  assert.equal(readOnlyPermit.rename_revision,null);
  await run(browserRename,{actor:'staff',method:'PATCH',status:403,data:changeName('Denied.pdf',renamed.record_revision)});
  await setEditorGrants(grantAttachmentRead.map(grant=>grant.module_uid === people.uid ? {...grant,can_update:true} : grant));
  const writablePermit = (await json('/mx/v1/files?flat=true&q=Reviewed%20permit',{actor:'staff'})).entries[0]?.file;
  assert.equal(writablePermit?.rename_revision,renamed.record_revision);
  await run(browserRename,{actor:'staff',method:'PATCH',data:changeName('Final permit.pdf',writablePermit.rename_revision)});
  await setEditorGrants(initialGrants);
  const history = await json(permitRecordPath+'/versions/'+originalVersion.uid,{actor:'admin'});
  assert.equal(history.attachments[0].file_name,'Example permit.pdf');
  await run(permitRecordPath+'/versions/'+originalVersion.uid,{actor:'admin',method:'POST'});
  const restored = await json(permitRecordPath,{actor:'admin'});
  assert.equal(restored.attached_files[0].uid,permit.uid);
  assert.equal(restored.attached_files[0].file_name,'Example permit.pdf');
  assert.deepEqual(await (await run(permitPath+'/download',{actor:'admin'})).body(),originalBytes);

  // Being able to open a source record cannot reveal the label of a link into
  // a module that the viewer can no longer read.
  const staffGrants = `/mx/v1/admin/accounts/${accounts.staff.uid}/modules`;
  const access = await json(staffGrants,{actor:'admin'});
  const grants = access.modules.map(module=>module.grant);
  const revoke = grants.map(grant=>grant.module_uid === site.uid
    ? {...grant,can_read:false,can_create:false,can_update:false,can_delete:false,
        can_configure:false,can_report:false,can_attachments:false}
    : grant);
  await run(staffGrants,{actor:'admin',method:'PUT',data:{revision:access.revision,grants:revoke}});
  assert.deepEqual(await search('b-14','staff'),[]);
  assert.deepEqual(await records('staff','b-14'),[]);
  const revoked = await json(staffGrants,{actor:'admin'});
  await run(staffGrants,{actor:'admin',method:'PUT',data:{revision:revoked.revision,grants}});
  assert.equal((await api.get('/mx/v1/search?q=Elena')).ok(),false);
  const profilePath=base(people)+'/workspace';
  const existing=await json(profilePath,{actor:'admin'});
  await run(profilePath,{actor:'admin',method:'PUT',data:{revision:existing.revision,layout:{
    default_view:'profiles',views:[{id:'profiles',name:'Record profiles',kind:'profiles',title_field:'name',fields:[],summary_fields:[],description:''}],
    sections:[{name:'Contact and status',fields:['name','note','status','location']}]
  }}});
  const engine=process.env.MX_ORIGIN_LAYOUT_TEST_BROWSER || 'chromium';
  const type={chromium,firefox}[engine];
  assert.ok(type);
  browser=await type.launch({headless:true,executablePath:process.env.MX_ORIGIN_LAYOUT_TEST_EXECUTABLE||type.executablePath()});
  const context=await browser.newContext({ignoreHTTPSErrors:true,viewport:{width:1280,height:900},reducedMotion:'reduce'});
  page=await context.newPage();
  const browserErrors=[];
  page.on('pageerror',error=>browserErrors.push(error.message));
  await page.goto(origin.href,{waitUntil:'commit'});
  await page.getByLabel('Email',{exact:true}).fill(email('admin'));
  await page.getByLabel('Password',{exact:true}).fill(password);
  await page.getByRole('button',{name:'Sign in',exact:true}).click();
  const sidebar=page.getByRole('complementary',{name:'Workspace navigation'});
  await sidebar.waitFor();
  assert.equal(await sidebar.evaluate(node=>node.classList.contains('open')),false,'Desktop navigation starts minimized');
  const dashboard = page.getByRole('navigation',{name:'Dashboard sections',exact:true});
  const overviewTab = dashboard.getByRole('link',{name:'Overview',exact:true});
  const inboxTab = dashboard.getByRole('link',{name:/^My inbox/});
  await page.waitForFunction(()=>{
    const nav=document.querySelector('.dashboard-sections[data-tab-marker]');
    return nav && getComputedStyle(nav,'::before').height === '2px';
  });
  assert.equal(await overviewTab.getAttribute('aria-current'),'page');
  await inboxTab.click();
  await page.getByRole('heading',{name:'My inbox',exact:true}).waitFor();
  assert.equal(await inboxTab.getAttribute('aria-current'),'page');
  await overviewTab.click();
  await page.getByRole('combobox',{name:'Reporting period',exact:true}).waitFor();
  await page.keyboard.press('Control+k');
  const globalSearch=page.getByRole('searchbox',{name:'Search terms',exact:true});
  await page.waitForFunction(()=>document.activeElement?.id==='workspace-search-input');
  const {promise:releaseStale,resolve:allowStale}=Promise.withResolvers();
  const {promise:staleSettled,resolve:markStaleSettled}=Promise.withResolvers();
  await page.route(url=>url.pathname==='/mx/v1/search'&&url.searchParams.get('q')==='stale-response',async route=>{
    await releaseStale;
    await route.fulfill({json:{results:[{uid:'old',label:'Superseded result'}]}}).catch(()=>{});
    markStaleSettled();
  });
  const searchResult=page.getByRole('listitem').filter({hasText:'REFERENCE-778'})
    .getByRole('link',{name:'Elena Sample',exact:true});
  try {
    const staleSeen=page.waitForRequest(request=>new URL(request.url()).searchParams.get('q')==='stale-response');
    await globalSearch.fill('stale-response');
    await globalSearch.press('Enter');
    await staleSeen;
    await globalSearch.fill('reference-778');
    await globalSearch.press('Enter');
    await searchResult.waitFor();
  } finally {
    allowStale();
  }
  await staleSettled;
  assert.equal(await page.getByText('Superseded result').count(),0);
  assert.equal(await searchResult.count(),1);
  await searchResult.focus();
  await page.keyboard.press('Enter');
  await page.waitForURL(url=>url.hash.includes('record='+visible.uid));
  await page.getByRole('dialog',{name:'Elena Sample',exact:true}).waitFor();
  await page.getByRole('button',{name:'Edit people register',exact:true}).click();
  await page.getByRole('button',{name:'Rename Example permit.pdf',exact:true}).click();
  const renameDialog=page.getByRole('dialog',{name:'Rename attachment',exact:true});
  await renameDialog.getByLabel('Filename').fill('Record editor permit.pdf');
  await renameDialog.getByRole('button',{name:'Rename',exact:true}).click();
  await page.getByRole('button',{name:'Rename Record editor permit.pdf',exact:true}).waitFor();
  await page.keyboard.press('Escape');
  await page.goto(origin.href+'#files');
  await page.getByRole('button',{name:'Actions for Record editor permit.pdf',exact:true}).click();
  await page.getByRole('button',{name:'Rename',exact:true}).click();
  await renameDialog.getByLabel('Filename').fill('Example permit.pdf');
  await renameDialog.getByRole('button',{name:'Rename',exact:true}).click();
  await page.getByRole('button',{name:'Actions for Example permit.pdf',exact:true}).waitFor();
  await page.goto(origin.href+`#admin?module=${site.uid}`);
  await page.getByRole('button',{name:'Open Views & layout',exact:true}).click();
  const builder=page.getByRole('region',{name:'Module layout builder'});
  await builder.getByRole('button',{name:/^Find records on a plan/}).click();
  await builder.getByRole('button',{name:'Next: choose what to show',exact:true}).click();
  await builder.getByLabel('Choose a plan file').setInputFiles({name:'Example site plan.pdf',mimeType:'application/pdf',buffer:twoPagePdf()});
  await builder.getByLabel('PDF page (of 2)',{exact:true}).fill('2');
  await builder.getByRole('button',{name:'Upload plan',exact:true}).click();
  const editor=builder.getByRole('group',{name:'Areas and locations',exact:true});
  await editor.getByRole('img',{name:'Site blueprint'}).waitFor();
  assert.equal(await editor.getByRole('img',{name:'Site blueprint'}).evaluate(image=> image.naturalWidth > image.naturalHeight),true);
  async function area(label, location, corners, group='') {
    await editor.getByRole('button',{name:'Draw an area',exact:true}).click();
    const drawing=editor.locator('.draw-surface');
    for (const [x,y] of corners) await drawing.click({position:{x,y}});
    await editor.getByLabel('Area label',{exact:true}).fill(label);
    if(group)await editor.getByRole('textbox',{name:/Block or group/}).fill(group);
    await editor.getByLabel('Location record',{exact:true}).selectOption(location);
    await editor.getByRole('button',{name:'Add area',exact:true}).click();
  }
  await area('Block B · B-14',first.uid,[[20,20],[90,20],[90,80],[20,80]],'Block B');
  await area('Block C · C-02',second.uid,[[110,20],[195,20],[195,78],[110,78]]);
  await builder.getByLabel('Record source',{exact:true}).selectOption(people.uid);
  await builder.getByLabel('Relationship to the location',{exact:true}).selectOption('location');
  await builder.getByLabel('Record title',{exact:true}).selectOption('name');
  await builder.getByLabel('Area status field',{exact:true}).selectOption('status');
  await builder.getByText('Statuses to count as active',{exact:true}).click();
  await builder.getByRole('checkbox',{name:'Active',exact:true}).check();
  await builder.getByText('Status count order',{exact:true}).click();
  const statusList = builder.getByRole('list',{name:'Status count order',exact:true});
  assert.deepEqual(await statusList.locator('li > span').allTextContents(),['Pending','Closed','Active']);
  await statusList.getByRole('button',{name:'Move Active up',exact:true}).click();
  await statusList.getByRole('button',{name:'Move Active up',exact:true}).click();
  assert.deepEqual(await statusList.locator('li > span').allTextContents(),['Active','Pending','Closed']);
  await builder.getByRole('button',{name:'Use Select field order',exact:true}).click();
  assert.deepEqual(await statusList.locator('li > span').allTextContents(),['Pending','Closed','Active']);
  await statusList.getByRole('button',{name:'Move Pending down',exact:true}).click();
  await statusList.getByRole('button',{name:'Move Pending down',exact:true}).click();
  assert.deepEqual(await statusList.locator('li > span').allTextContents(),['Closed','Active','Pending']);
  await builder.getByText('Search fields',{exact:true}).click();
  await builder.getByRole('checkbox',{name:'Reference',exact:true}).check();
  await builder.getByText('Search fields',{exact:true}).click();
  await builder.getByText('Details shown on click',{exact:true}).click();
  await builder.getByRole('checkbox',{name:'Reference',exact:true}).check();
  await builder.getByRole('button',{name:'Next: preview & save',exact:true}).click();
  await builder.getByRole('button',{name:'Save workspace layout',exact:true}).click();
  await builder.getByText('Workspace saved for Location register.',{exact:true}).waitFor();

  const workspace=base(site)+'/workspace';
  const config=await json(workspace,{actor:'admin'});
  const view=config.layout.views[0];
  assert.equal(view.plan.areas.length,2);
  assert.deepEqual(view.plan.status_order,['Closed','Active','Pending']);
  const restrictedLayout=await json(workspace,{actor:'map-only'});
  assert.equal(restrictedLayout.layout.views[0].plan.status_order,undefined);
  assert.deepEqual((await json(workspace,{actor:'staff'})).layout.views[0].plan.status_order,view.plan.status_order);
  const path=workspace+`/plan/${view.id}`;
  const imagePath=path+`/image/${view.plan.image.version_uid}`;
  const file=await run(imagePath,{actor:'map-only'});
  assert.equal(file.headers()['content-type'],'image/png');
  assert.match(file.headers()['content-disposition'],/page%202\.png/);
  const bytes=await file.body();
  assert.ok(bytes.length>100);
  assert.equal((await api.get(imagePath)).ok(),false);
  await run(path+'/records?q=Elena',{actor:'map-only',status:403});
  assert.equal((await json(path+'/records?q=ELENA',{actor:'admin'})).items.length,2);
  const staffResults=await json(path+'/records?q=sample',{actor:'staff'});
  assert.deepEqual(staffResults.items.map(item=>item.record_uid),[visible.uid]);
  assert.ok(!JSON.stringify(staffResults).includes(privateRecord.uid));
  assert.deepEqual((await json(path+'/records?q=CONFIDENTIAL-339',{actor:'admin'})).items,[]);
  const areaPath=path+`/records?area=${first.uid}`;
  const adminArea=await json(areaPath,{actor:'admin'});
  assert.equal(adminArea.items.length,2);
  assert.deepEqual(adminArea.summary,{total:2,active:1,counts:[{status:'Active',count:1},{status:'Pending',count:1}]});
  assert.deepEqual((await json(areaPath,{actor:'staff'})).summary,{total:1,active:1,counts:[{status:'Active',count:1}]});
  const overviewPath=path+'/records?overview=true';
  const wholePlan=await json(overviewPath,{actor:'admin'});
  assert.equal(wholePlan.summary.total,3);
  assert.deepEqual(wholePlan.items,[],'Overview requests do not load a record page');
  assert.deepEqual(wholePlan.overview.map(group=>[group.name,group.summary.total]),[['Block B',2],['Block C',1]]);
  assert.deepEqual(wholePlan.overview[0].summary,adminArea.summary);
  const staffOverview=await json(overviewPath,{actor:'staff'});
  assert.deepEqual(staffOverview.summary,{total:1,active:1,counts:[{status:'Active',count:1}]});
  assert.deepEqual(staffOverview.overview.map(group=>[group.name,group.summary.total]),[['Block B',1],['Block C',0]]);
  assert.equal(staffOverview.overview[1].areas[0].area_uid,second.uid);
  await run(overviewPath,{actor:'map-only',status:403});
  const documentSearch = path+`/records?documents=true&area=${first.uid}&q=example%20PERMIT`;
  const planFiles = await json(documentSearch,{actor:'admin'});
  assert.deepEqual(planFiles.items.flatMap(item=>item.files.map(file=>file.file_name)),['Example permit.pdf']);
  assert.deepEqual((await json(documentSearch,{actor:'staff'})).items,[],'Reading a record does not grant plan document search');
  assert.deepEqual((await json(documentSearch.replace(first.uid,second.uid),{actor:'admin'})).items,[],'Document search stays inside the selected area');
  assert.equal((await json(path+'/records?q=reference-778',{actor:'staff'})).items[0].area_uid,first.uid);
  const archive=await json(`/mx/v1/admin/schema/fields/${reference.uid}/archive-check`,{actor:'admin'});
  assert.equal(archive.can_archive,false);
  assert.ok(archive.blockers.some(blocker=>blocker.module_uid===site.uid && blocker.section==='views'));
  const invalid=structuredClone(config);
  invalid.layout.views[0].plan.detail_fields.push('secret');
  await run(workspace,{actor:'admin',method:'PUT',data:invalid,status:400});
  invalid.layout.views[0].plan.detail_fields=['combined'];
  await run(workspace,{actor:'admin',method:'PUT',data:invalid,status:400});
  const invalidArea=structuredClone(config);
  invalidArea.layout.views[0].plan.areas[0].points[0]=[10001,0];
  await run(workspace,{actor:'admin',method:'PUT',data:invalidArea,status:400});
  const stale=structuredClone(config);
  stale.revision--;
  await run(workspace,{actor:'admin',method:'PUT',data:stale,status:409});
  const fieldOrder = structuredClone(config);
  delete fieldOrder.layout.views[0].plan.status_order;
  const reset = await json(workspace,{actor:'admin',method:'PUT',data:fieldOrder});
  assert.deepEqual((await json(areaPath,{actor:'admin'})).summary.counts.map(entry=>entry.status),['Pending','Active']);
  await run(workspace,{actor:'admin',method:'PUT',data:{...config,revision:reset.revision}});

  // Removing the original Drive copy must leave the published image intact.
  const itemPath=`/mx/v1/drive/items/${view.plan.image.item_uid}`;
  const asset=await json(itemPath,{actor:'admin'});
  await run(itemPath,{actor:'admin',method:'PATCH',data:{action:'trash',base_revision:asset.revision}});
  const purge=await api.delete(itemPath,{headers:{Authorization:'Bearer '+accounts.admin.access_token}});
  assert.ok(purge.ok(),await purge.text());
  assert.deepEqual(await (await run(imagePath,{actor:'staff'})).body(),bytes);
  await page.goto(origin.href+`#module/${site.uid}`);
  const map=page.getByRole('region',{name:'Layout',exact:true});
  const viewport=map.getByRole('region',{name:'Scrollable plan'});
  const blockB=map.getByRole('region',{name:'Block B',exact:true});
  await blockB.getByRole('button',{name:/B-14.*2 linked/}).waitFor();
  await blockB.getByRole('button',{name:/B-14.*2 linked/}).click();
  await map.getByText('Private Sample',{exact:true}).waitFor();
  await map.getByRole('button',{name:'Clear area',exact:true}).click();
  await blockB.waitFor();
  await viewport.getByRole('img',{name:'Site blueprint'}).waitFor();
  await page.waitForFunction(()=>{
    const map=document.querySelector('main .plan-viewport');
    const image=map?.querySelector('img');
    return image?.naturalWidth && map.scrollWidth<=map.clientWidth+1 && map.scrollHeight<=map.clientHeight+1;
  });
  await map.getByRole('searchbox',{name:'Find a record or area'}).fill('reference-778');
  await map.getByText('REFERENCE-778',{exact:true}).waitFor();
  assert.equal(await map.locator('polygon.selected').getAttribute('data-area'),first.uid);
  await map.getByRole('button',{name:'Zoom in',exact:true}).click();
  await map.getByRole('combobox',{name:'Go to an area'}).selectOption(first.uid);
  await map.getByText('Private Sample',{exact:true}).waitFor();
  const adminCounts=map.locator('[aria-label="Area counts"] dt');
  assert.deepEqual(await adminCounts.allTextContents(),['Linked records','Active records','Active','Pending']);
  await map.getByRole('button',{name:'Open record',exact:true}).first().click();
  const dialog=page.getByRole('dialog');
  await dialog.getByRole('region',{name:'Contact and status'}).waitFor();
  assert.equal(await dialog.getByRole('button',{name:'Reset changes',exact:true}).count(),0);
  assert.match(page.url(),new RegExp('/'+people.uid+'\\?record='));
  await dialog.getByRole('button',{name:'Close',exact:true}).click();
  await page.goto(origin.href+`#module/${people.uid}`);
  await page.getByRole('button',{name:'Elena Sample 1 attachment'}).click();
  await page.getByRole('button',{name:'Preview Example permit.pdf',exact:true}).click();
  await page.locator('iframe[title="Preview of Example permit.pdf"]').waitFor();
  await page.getByRole('button',{name:'Close preview',exact:true}).click();
  assert.equal(await page.locator('.profile-body').evaluate(el=>el.clientWidth>el.closest('.profile-grid').clientWidth*.9),true);
  await page.setViewportSize({width:390,height:840});
  await page.getByRole('region',{name:'Contact and status'}).waitFor();
  assert.equal(await page.locator('.profile-body').evaluate(el=>el.scrollWidth <= el.clientWidth+1),true);
  assert.equal(await page.locator('.profile-body').getByText('REFERENCE-778',{exact:true}).count(),1);

  const staff=await browser.newContext({ignoreHTTPSErrors:true,viewport:{width:1100,height:900}});
  const staffPage=await staff.newPage();
  await staffPage.goto(origin.href,{waitUntil:'commit'});
  await staffPage.getByLabel('Email',{exact:true}).fill(email('staff'));
  await staffPage.getByLabel('Password',{exact:true}).fill(password);
  await staffPage.getByRole('button',{name:'Sign in',exact:true}).click();
  await staffPage.locator('.sidebar').waitFor();
  await staffPage.getByText('Live',{exact:true}).waitFor();
  await staffPage.goto(origin.href+`#module/${site.uid}`);
  const staffMap=staffPage.getByRole('region',{name:'Layout',exact:true});
  await staffMap.getByRole('combobox',{name:'Go to an area'}).selectOption(first.uid);
  const counts=staffMap.locator('[aria-label="Area counts"]');
  await counts.getByText('Active records',{exact:true}).waitFor();
  assert.equal(await counts.locator('div').filter({hasText:'Active records'}).locator('dd').textContent(),'1');
  assert.equal(await staffMap.getByText('Private Sample',{exact:true}).count(),0);
  const recordPath=base(people)+`/records/${visible.uid}`;
  const saved=await json(recordPath,{actor:'admin'});
  const changed=await json(recordPath,{actor:'admin',method:'PATCH',data:{base_revision:saved.revision,changes:{status:'Closed'}}});
  await counts.getByText('Closed',{exact:true}).waitFor();
  assert.equal(await counts.locator('div').filter({hasText:'Active records'}).locator('dd').textContent(),'0');
  await run(recordPath,{actor:'admin',method:'PATCH',data:{base_revision:changed.revision,changes:{status:'Closed'}}});
  await staffPage.goto(origin.href+'#dashboard?inbox=1');
  await staffPage.getByText('Record status changed',{exact:true}).first().waitFor();
  const notices=await json('/mx/v1/notifications?category=statuses',{actor:'staff'});
  assert.equal(notices.notifications.length,1);
  assert.match(notices.notifications[0].body,/Closed/);
  assert.equal((await json('/mx/v1/notifications?category=statuses',{actor:'admin'})).notifications.length,0);
  const photo=await field(people,'profile_photo','Profile photo','attachments',{profile_photo:true});
  assert.equal(photo.config.multiple,false);
  assert.equal(photo.config.max_files,1);
  await run(`/mx/v1/admin/modules/${people.uid}/fields`,{
    actor:'admin',method:'POST',status:400,
    data:{key:'second_photo',label:'Second photo',field_type:'attachments',config:{profile_photo:true}},
  });
  const photoPng=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGPwKJ+FFTEMLQkAnzdWQSoNO1wAAAAASUVORK5CYII=','base64');
  const replacementPng=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGPYkOSIFTEMLQkAOXdUwXB4BKEAAAAASUVORK5CYII=','base64');
  const photoPath=`/mx/v1/records/${visible.uid}/attachments/fields/${photo.uid}`;
  const uploadPhoto=(actor,revision,buffer,operation_uid=randomUUID())=>api.post(photoPath,{
    headers:{Authorization:'Bearer '+accounts[actor].access_token},
    multipart:{base_revision:String(revision),operation_uid,files:{
      name:'Profile.png',mimeType:'image/png',buffer
    }},
  });
  const photoBefore=await json(recordPath,{actor:'admin'});
  assert.equal((await uploadPhoto('staff',photoBefore.revision,photoPng)).status(),403);
  assert.equal((await uploadPhoto('admin',photoBefore.revision,Buffer.from('plain text'))).status(),415);

  await page.setViewportSize({width:1280,height:900});
  await page.reload({waitUntil:'commit'});
  const cardWithPhoto=page.locator('[data-record-uid="'+visible.uid+'"]');
  await cardWithPhoto.getByRole('button',{name:'Open record',exact:true}).click();
  const photoDialog=page.getByRole('dialog',{name:'Elena Sample',exact:true});
  await photoDialog.getByRole('button',{name:'Edit people register',exact:true}).click();
  const editPhoto=page.getByRole('dialog',{name:'Edit People register',exact:true});
  await editPhoto.getByLabel('Choose a profile photo',{exact:true}).setInputFiles({
    name:'Profile.png',mimeType:'image/png',buffer:photoPng
  });
  await editPhoto.getByText('Ready — uploads when you save',{exact:true}).waitFor();
  await editPhoto.getByRole('button',{name:'Update People register',exact:true}).click();
  await editPhoto.waitFor({state:'hidden'});
  await cardWithPhoto.locator('.record-photo img').waitFor({state:'visible'});
  await cardWithPhoto.locator('.record-photo img').evaluate(image=>image.decode());

  const published=await json(recordPath,{actor:'admin'});
  const photoFiles=record=>record.attached_files.filter(item=>item.attachment_field_uid===photo.uid);
  assert.equal(photoFiles(published).length,1);
  assert.equal(published.attached_files.length,2,'ordinary supporting attachment remains');
  assert.equal(photoFiles(await json(recordPath,{actor:'staff'})).length,0);
  const originalPhotoUid=photoFiles(published)[0].uid;
  assert.equal((await uploadPhoto('admin',published.revision,Buffer.from('invalid replacement'))).status(),415);
  assert.equal(photoFiles(await json(recordPath,{actor:'admin'}))[0].uid,originalPhotoUid);
  assert.equal((await uploadPhoto('admin',published.revision-1,replacementPng)).status(),409);
  const retained=(await json(recordPath+'/versions',{actor:'admin'})).versions[0];
  assert.ok(retained);
  const replaceOp=randomUUID();
  const replacement=await uploadPhoto('admin',published.revision,replacementPng,replaceOp);
  assert.equal(replacement.status(),201,await replacement.text());
  const replay=await uploadPhoto('admin',published.revision,replacementPng,replaceOp);
  assert.equal(replay.status(),201,await replay.text());
  const currentPhoto=await json(recordPath,{actor:'admin'});
  assert.equal(currentPhoto.revision,published.revision+1);
  assert.deepEqual(photoFiles(currentPhoto).map(item=>item.uid),(await replacement.json()).attachments.map(item=>item.uid));
  assert.notEqual(photoFiles(currentPhoto)[0].uid,originalPhotoUid);
  const retainedDetail=await json(recordPath+'/versions/'+retained.uid,{actor:'admin'});
  assert.ok(retainedDetail.attachments.some(file=>file.uid===originalPhotoUid));

  const wide=await make('Wide information register');
  await field(wide,'name','Full name','text');
  const wideValues={};
  for(let index=1;index<=21;index++) {
    const key='detail_'+index;
    await json(`/mx/v1/admin/modules/${wide.uid}/fields`,{
      actor:'admin',method:'POST',status:201,data:{key,label:'Detail '+index,
        field_type:index===21?'long_text':'text',table_visible:false,config:{}}
    });
    wideValues[key]=index===21?'Last field · '+('Full notes and supporting details. '.repeat(35)):'Detail value '+index;
  }
  const wideAttachment=await field(wide,'documents','Documents','attachments');
  for(let index=1;index<=50;index++) await record(wide,'admin',{name:'Fixture record '+index});
  const wideRecord=await record(wide,'admin',{...wideValues,name:'Wide example'});
  const wideUpload=await api.post(`/mx/v1/records/${wideRecord.uid}/attachments/fields/${wideAttachment.uid}`,{
    headers:{Authorization:'Bearer '+accounts.admin.access_token},
    multipart:{base_revision:String(wideRecord.revision),operation_uid:randomUUID(),files:{
      name:'Wide example attachment.pdf',mimeType:'application/pdf',buffer:twoPagePdf()
    }},
  });
  assert.ok(wideUpload.ok(),await wideUpload.text());
  await record(wide,'admin',{...wideValues,name:'Another example'});
  await page.setViewportSize({width:1280,height:900});
  await page.emulateMedia({reducedMotion:'no-preference'});
  const readUrl=origin.href+`#module/${wide.uid}`;
  await page.goto(readUrl);
  await page.getByRole('table',{name:'Wide information register',exact:true}).getByText('Wide example',{exact:true}).waitFor();
  await page.getByRole('combobox',{name:'Rows',exact:true}).selectOption('25');
  await page.getByText('Showing 1–25',{exact:true}).waitFor();
  await page.getByRole('button',{name:'Reading settings',exact:true}).click();
  const settings=page.getByRole('dialog',{name:'Reading settings',exact:true});
  await settings.getByRole('radio',{name:/Form view/}).check();
  await settings.getByRole('button',{name:'Save my reading settings',exact:true}).click();
  const reader=page.getByRole('region',{name:'Form view',exact:true});
  const entries=reader.locator('.reader-sheet');
  const card=name=>entries.filter({has:page.getByRole('heading',{name,exact:true})});
  const example=card('Wide example');
  await example.getByText(/^Last field/).waitFor();
  assert.equal(await entries.count(),25,'Form view retains the page size selected in the table');
  assert.equal(await card('Another example').locator('.detail-item').count(),22,'all permitted fields are shown');
  assert.equal(await example.locator('.detail-item').count(),22,'the next form is already visible in the same page');
  assert.equal(await page.locator('.records-table').count(),0);
  await example.getByRole('button',{name:'Preview Wide example attachment.pdf',exact:true}).click();
  const filePreview=page.getByRole('dialog',{name:'Wide example attachment.pdf',exact:true});
  await filePreview.locator('iframe').waitFor();
  await filePreview.getByRole('button',{name:'Close preview',exact:true}).click();
  await example.getByRole('button',{name:'Open details',exact:true}).click();
  const recordDialog=page.getByRole('dialog',{name:'Wide example',exact:true});
  await recordDialog.waitFor();
  await page.waitForFunction(()=>{
    const dialog=document.querySelector('.record-dialog');
    if(!dialog)return false;
    const rect=dialog.getBoundingClientRect();
    return Math.abs((rect.top+rect.bottom)/2-innerHeight/2)<2&&Math.abs((rect.left+rect.right)/2-innerWidth/2)<2;
  });
  await page.keyboard.press('Escape');
  await recordDialog.waitFor({state:'hidden'});
  await page.setViewportSize({width:390,height:840});
  await example.getByText(/^Last field/).waitFor();
  assert.ok(await reader.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
  await example.getByRole('button',{name:'Open details',exact:true}).click();
  await recordDialog.waitFor();
  const geometry=await recordDialog.evaluate(el=>{
    const body=el.querySelector('.record-dialog-body');
    const heading=el.querySelector('.dialog-head');
    const before=heading.getBoundingClientRect().top;
    body.scrollTop=body.scrollHeight;
    return {headerFixed:heading.getBoundingClientRect().top===before,vertical:body.scrollHeight>body.clientHeight,horizontal:body.scrollWidth>body.clientWidth+1};
  });
  assert.deepEqual(geometry,{headerFixed:true,vertical:true,horizontal:false});
  await page.keyboard.press('Escape');
  await page.reload({waitUntil:'commit'});
  await example.getByText(/^Last field/).waitFor();
  await page.setViewportSize({width:1280,height:900});
  assert.equal(await page.getByRole('combobox',{name:'Records per page',exact:true}).inputValue(),'25');
  assert.equal(await entries.count(),25,'the page size survives reload');
  const pagination=page.locator('.records-pagination');
  await pagination.getByRole('button',{name:'Next',exact:true}).click();
  await card('Fixture record 27').waitFor();
  assert.equal(await entries.count(),25);
  await pagination.getByRole('button',{name:'Next',exact:true}).click();
  await card('Fixture record 2').waitFor();
  assert.equal(await entries.count(),2);
  await pagination.getByRole('button',{name:'First',exact:true}).click();
  await example.waitFor();
  const navigation=page.getByRole('combobox',{name:'Record navigation',exact:true});
  await navigation.selectOption({label:'Continuous scroll'});
  await page.getByText('25 cached',{exact:true}).waitFor();
  const later=page.waitForResponse(response=>{
    const url=new URL(response.url());
    return url.pathname===base(wide)+'/records'&&url.searchParams.get('window')==='after';
  });
  // Scroll hard to the currently loaded boundary so the normal scroll event
  // requests the next batch while tall forms are being measured.
  await page.waitForFunction(()=>{
    const forms=document.querySelector('.records-reader.continuous-records');
    if(forms) forms.scrollTop=forms.scrollHeight;
    return document.querySelector('.records-result-summary')?.textContent.includes('50 cached');
  },null,{polling:120});
  const laterResponse=await later;
  assert.equal(new URL(laterResponse.url()).searchParams.get('limit'),'25');
  assert.ok(await entries.count()<25,'continuous view keeps the mounted forms bounded');
  assert.ok(await reader.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await navigation.selectOption({label:'Pages'});
  await pagination.getByRole('button',{name:'Last',exact:true}).click();
  await card('Fixture record 2').waitFor();
  const earlier=page.waitForResponse(response=>{
    const url=new URL(response.url());
    return url.pathname===base(wide)+'/records'&&url.searchParams.get('window')==='before';
  });
  await navigation.selectOption({label:'Continuous scroll'});
  await page.waitForFunction(()=>{
    const forms=document.querySelector('.records-reader.continuous-records');
    if(forms) forms.scrollTop=0;
    return document.querySelector('.records-result-summary')?.textContent.includes('27 cached');
  },null,{polling:120});
  assert.equal(new URL((await earlier).url()).searchParams.get('limit'),'25');
  const preferences=await json('/mx/v1/account/preferences',{actor:'admin'});
  assert.equal(preferences.preferences.module_reading[wide.uid].layout,'form');
  assert.equal((await json('/mx/v1/account/preferences',{actor:'staff'})).preferences.module_reading[wide.uid],undefined);
  assert.deepEqual(browserErrors,[]);
  console.log(`${engine}: fitted plan, PDF upload, status counts, creator-only access, ordered status counts, dashboard navigation, live updates, personal notification deduplication, record profiles, attachment preview, profile photo upload and replacement, 22-field forms, page limits, bidirectional scrolling, centered dialogs and permission-scoped keyboard search passed`);
} catch (error) {
  if (page) console.error(await page.locator('main').ariaSnapshot().catch(()=>'Page unavailable'));
  throw error;
} finally {
  await browser?.close();
  await api.dispose();
}
