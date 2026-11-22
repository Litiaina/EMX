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
    const context=await browser.newContext({ignoreHTTPSErrors:true,viewport:{width:1280,height:900}});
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
  await admin.getByRole('heading',{name:'Set up Time off requests',exact:true}).waitFor();
  await admin.screenshot({path:join(artifacts,'setup-guide.png')});
  await admin.getByRole('button',{name:'Open Process & actions',exact:true}).click();
  await admin.getByRole('button',{name:'Leave & time off',exact:true}).click();
  await admin.getByRole('combobox',{name:/^Queue title field/}).selectOption('title');
  await admin.getByLabel('Enable this process for Time off requests').check();
  await admin.getByRole('button',{name:'Save process',exact:true}).click();
  await admin.getByText(/Process saved and enabled/).waitFor();
  const navigation=admin.getByRole('navigation',{name:'Module configuration sections'});
  await navigation.getByRole('button',{name:'Views & layout',exact:true}).click();
  await admin.getByRole('combobox',{name:'Starting layout'}).selectOption('leave');
  await admin.getByRole('button',{name:'Use starting layout',exact:true}).click();
  await admin.getByRole('button',{name:'Save workspace layout',exact:true}).click();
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
  await form.locator(`[data-field-uid="${optionalFile.uid}"] input[type=file]`).setInputFiles({
    name:'queue-persistence.txt',mimeType:'text/plain',buffer:Buffer.from('Synthetic file kept in the unsaved form'),
  });
  const tabs=requester.getByRole('navigation',{name:'Module views'});
  await tabs.getByRole('button',{name:'Approvals',exact:true}).click();
  await requester.getByRole('region',{name:'Approvals',exact:true}).waitFor();
  await tabs.getByRole('button',{name:'New request',exact:true}).click();
  assert.equal(await form.getByRole('textbox',{name:/Request title/}).inputValue(),'Example annual leave');
  await form.getByText('queue-persistence.txt',{exact:false}).waitFor();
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
    await panel.getByText('Action saved to MX with a record snapshot.',{exact:true}).waitFor();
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
  await chooseDecision(manager,'Countersign request','Confirmed by a manager');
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

  assert.deepEqual(errors,[]);
  console.log(`${engine}: guided setup, staff search, conditional form, queued-file retention, three-stage approval, history and create denial passed against PostgreSQL`);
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
