// Invoked only by the opt-in native PostgreSQL test with synthetic identities.
// Node's real WebSocket implementation; no request interception or browser mocks.
import assert from 'node:assert/strict';
const fixture=JSON.parse(process.env.MX_ORIGIN_LIVE_FIXTURE??'null');
assert.equal(process.env.MX_ORIGIN_WORKSPACE_TEST_CONFIRM,'isolated-http-identities');
assert.ok(fixture&&fixture.a.startsWith('http://127.0.0.1:')&&fixture.b.startsWith('http://127.0.0.1:'));
const {a,b,admin,module:moduleUid,users}=fixture;
async function request(base,token,path,method='GET',body,expected=200) {
  const response=await fetch(base+path,{method,headers:{Authorization:`Bearer ${token}`,...(body===undefined?{}:{'Content-Type':'application/json'})},body:body===undefined?undefined:JSON.stringify(body)});
  const text=await response.text();assert.equal(response.status,expected,`${method} ${path}: ${text}`);
  return text?JSON.parse(text):null;
}
function socket(base,ticket,after) {
  const connection=new WebSocket(base.replace('http:','ws:')+`/mx/v1/live?ticket=${encodeURIComponent(ticket)}`+(after===undefined?'':`&after=${after}`));
  const messages=[];let closed=false;
  connection.addEventListener('message',e=>messages.push(JSON.parse(String(e.data))));
  connection.addEventListener('close',()=>{closed=true;});
  const opened=new Promise(resolve=>{connection.addEventListener('open',()=>resolve(true),{once:true});connection.addEventListener('error',()=>resolve(false),{once:true});});
  return {connection,messages,opened,get closed(){return closed;}};
}
async function wait(check,label,timeout=15000) {
  const end=Date.now()+timeout;
  while(Date.now()<end){const value=check();if(value)return value;await new Promise(resolve=>setTimeout(resolve,20));}
  throw new Error(`Timed out waiting for ${label}`);
}
async function connect(base,token,after) {
  const ticket=await request(base,token,'/mx/v1/live/ticket','POST',undefined,201);
  const client=socket(base,ticket.ticket,after);
  assert.equal(await client.opened,true,'authenticated cross-instance WebSocket upgrade');
  await wait(()=>client.messages.find(m=>m.type==='live.ready'),'live.ready');
  return client;
}
const clients=[];
try {
  const root=await connect(a,admin);clients.push(root);
  // One-time tickets are database-owned even if upgrades reach different servers.
  const ticket=await request(a,admin,'/mx/v1/live/ticket','POST',undefined,201);
  const first=socket(a,ticket.ticket),second=socket(b,ticket.ticket);clients.push(first,second);
  const outcomes=await Promise.all([first.opened,second.opened]);assert.equal(outcomes.filter(Boolean).length,1);
  for(const client of [first,second]){if(client.connection.readyState===WebSocket.OPEN)client.connection.close();}
  const started=Date.now();
  const group=await Promise.all(users.map((u,i)=>connect(i%2?a:b,u.token)));
  clients.push(...group);
  const presence=await request(b,admin,'/mx/v1/presence');assert.equal(presence.online,101);assert.equal(new Set(presence.accounts.map(u=>u.uid)).size,101);
  const records=await Promise.all(users.map((u,i)=>request(i%2?b:a,u.token,`/mx/v1/modules/${moduleUid}/records`,'POST',{values:{}},201)));
  await Promise.all(records.map((r,i)=>wait(()=>group[i].messages.find(m=>m.type==='record.created'&&m.payload.record_uid===r.uid),`own record ${i}`)));
  for(let i=0;i<group.length;i++){
    const leaked=group[i].messages.filter(m=>m.type==='record.created'&&m.payload.record_uid&&m.payload.record_uid!==records[i].uid);
    assert.equal(leaked.length,0,'creator-only records are filtered before shared delivery');
  }
  await Promise.all(records.map((r,i)=>request(i%2?b:a,admin,`/mx/v1/modules/${moduleUid}/records/${r.uid}`,'PATCH',{base_revision:1,changes:{status:'Reviewed'}})));
  await Promise.all(records.map((r,i)=>wait(()=>group[i].messages.find(m=>m.type==='record.updated'&&m.payload.record_uid===r.uid),`silent update ${i}`)));
  assert.ok(group.every(client=>client.messages.every(m=>m.type!=='notification.created')),'ordinary updates only refresh records');
  await Promise.all(records.map((r,i)=>request(i%2?b:a,admin,`/mx/v1/modules/${moduleUid}/records/${r.uid}/discussion`,'POST',{operation_uid:crypto.randomUUID(),body:'Reviewed request'})));
  const notices=await Promise.all(records.map((r,i)=>wait(()=>group[i].messages.find(m=>m.type==='notification.created'&&m.payload.target_uid===r.uid&&m.payload.kind==='record.reply'),`hydrated private reply ${i}`)));
  for(let i=0;i<group.length;i++){
    assert.ok(notices[i].payload.uid&&notices[i].payload.title&&notices[i].payload.data.reply_uid,'native notice has the full existing UI/OS envelope');
    assert.equal(group[i].messages.filter(m=>m.type==='notification.created'&&m.payload.uid===notices[i].payload.uid).length,1,'no duplicate delivery across publishers');
    assert.ok(group[i].messages.filter(m=>m.type==='notification.created').every(m=>m.payload.target_uid===records[i].uid),'private notices never cross accounts');
  }
  await request(a,users[0].token,`/mx/v1/notifications/${notices[0].payload.uid}/read`,'POST',undefined,204);
  await wait(()=>group[0].messages.some(m=>m.type==='notification.read'&&m.payload.uid===notices[0].payload.uid),'cross-instance read receipt');
  const burst = Array.from({length:24}, (_, i) => i + 1);
  const cursors = burst.map(i => Math.max(...group[i].messages.map(m => m.sequence ?? 0)));
  for (const i of burst) group[i].connection.close();
  await Promise.all(burst.map(i => wait(() => group[i].closed, 'reconnect wave close')));
  await Promise.all(burst.map(i => request(i % 2 ? a : b, admin,
    `/mx/v1/modules/${moduleUid}/records/${records[i].uid}`,
    'PATCH', {base_revision:2,changes:{status:'Changed while disconnected'}})));
  const resumed = await Promise.all(burst.map((i, index) => connect(i % 2 ? b : a, users[i].token, cursors[index])));
  clients.push(...resumed);
  await Promise.all(resumed.map((client, index) => wait(() => client.messages.some(
    m => m.type === 'record.updated' && m.sequence > cursors[index] && m.payload.record_uid === records[burst[index]].uid),
    'cross-instance replay during reconnect wave')));
  const after=Math.max(...group[0].messages.map(m=>m.sequence??0));group[0].connection.close();await wait(()=>group[0].closed,'clean disconnect');
  await request(b,admin,`/mx/v1/modules/${moduleUid}/records/${records[0].uid}`,'PATCH',{base_revision:2,changes:{status:'Replayed'}});
  const reconnected=await connect(b,users[0].token,after);clients.push(reconnected);
  await wait(()=>reconnected.messages.some(m=>m.type==='record.updated'&&m.payload.record_uid===records[0].uid),'durable reconnect replay');
  await request(a,admin,`/mx/v1/admin/accounts/${users[0].uid}/password-reset`,'POST',{new_password:'Origin live rotated test password 2026',admin_password:'Origin live fixture password 2026'});
  await wait(()=>reconnected.closed,'revoked credentials close the existing socket',5000);
  console.log(JSON.stringify({distinct_users:100,http_instances:2,real_websockets:true,one_time_cross_instance_tickets:true,creator_isolation:true,hydrated_private_notices:true,duplicate_prevention:true,read_receipts:true,reconnect_replay:true,reconnect_wave:burst.length,credential_revocation:true,elapsed_ms:Date.now()-started}));
} finally {
  for(const client of clients){if(client.connection.readyState===WebSocket.OPEN||client.connection.readyState===WebSocket.CONNECTING)client.connection.close();}
  await new Promise(resolve=>setTimeout(resolve,100));
}
