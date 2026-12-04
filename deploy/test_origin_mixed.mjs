// Real HTTPS and WebSockets through two isolated EMX processes. Use a fresh
// PostgreSQL preview and disposable N1 storage. This scenario writes test data.
import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import { readFile, realpath, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';

assert.equal(process.env.EMX_MIX_CONFIRM, 'empty-local-preview');
const directory = await realpath(process.env.EMX_MIX_DIRECTORY);
assert.match(directory, /^\/mnt\/HDD1TB00[12]\/mx-origin-tests\/.+/);
const urls = JSON.parse(await readFile(join(directory, 'urls.json'), 'utf8')).map(value => new URL(value));
assert.equal(urls.length, 2);
assert.notEqual(urls[0].port, urls[1].port);
for (const url of urls) {
  assert.ok(url.protocol === 'https:' && url.hostname === '127.0.0.1' && url.pathname === '/');
  assert.ok(url.port && !url.username && !url.password && !url.search && !url.hash);
}
const { key } = JSON.parse(await readFile(join(directory, 'fixture-keys.json'), 'utf8'));
assert.ok(key);
assert.ok(!process.env.NODE_TLS_REJECT_UNAUTHORIZED || process.env.NODE_TLS_REJECT_UNAUTHORIZED === '1');
const password = `Test only! ${randomUUID()}`;
const requests = [];
const sockets = [];
const requestedUsers = 100;
const waveCount = envInteger('EMX_MIX_WAVES', 1, 1, 60);
const gapMs = envInteger('EMX_MIX_GAP_MS', 0, 0, 30_000);
const payloadBytes = envInteger('EMX_MIX_PAYLOAD_BYTES', 16_384, 1024, 4 * 1024 ** 2);
const waves = [];
let phase = 'setup';
let elapsed = 0;
let results = [];
let processIds = [];

function envInteger(name, fallback, min, max) {
  const configured = process.env[name];
  if (configured === undefined) return fallback;
  const value = Number(configured);
  assert.ok(/^\d+$/.test(configured) && Number.isInteger(value) && value >= min && value <= max,
    `${name} must be an integer between ${min} and ${max}`);
  return value;
}

async function request(server, label, path, {token, method = 'GET', body, expected = 200, bytes = false} = {}) {
  const headers = token ? { Authorization: `Bearer ${token}` } : {};
  if (Buffer.isBuffer(body)) headers['Content-Type'] = 'application/octet-stream';
  else if (body !== undefined && !(body instanceof FormData)) {
    headers['Content-Type'] = 'application/json';
    body = JSON.stringify(body);
  }
  const entry = {server, label, phase, status: 0, duration_ms: 0};
  const started = performance.now();
  try {
    const response = await fetch(new URL(`/mx/v1${path}`, urls[server]), {
      method, headers, body, signal: AbortSignal.timeout(30_000), redirect: 'error',
    });
    entry.status = response.status;
    const data = Buffer.from(await response.arrayBuffer());
    if (response.status !== expected) {
      let error = '';
      try { error = JSON.parse(data).response || ''; } catch { /* The status remains useful. */ }
      throw new Error(`${label} received HTTP ${response.status}: ${String(error).slice(0, 160)}`);
    }
    return bytes ? data : data.length ? JSON.parse(data) : undefined;
  } finally {
    entry.duration_ms = Math.round(performance.now() - started);
    requests.push(entry);
  }
}

const get = (server,label,path,token) => request(server,label,path,{token});
const post = (server,label,path,token,body,expected = 200) => request(server,label,path,{token,method:'POST',body,expected});
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const payload = i => Buffer.concat([Buffer.from(`EMX synthetic file ${i}\n`),Buffer.alloc(payloadBytes,i)]);

async function connect(user, server) {
  const { ticket } = await post(server,'live-ticket','/live/ticket',user.access_token,undefined,201);
  const endpoint = new URL(`/mx/v1/live?ticket=${encodeURIComponent(ticket)}`, urls[server]);
  endpoint.protocol = 'wss:';
  const socket = new WebSocket(endpoint);
  sockets.push(socket);
  await new Promise((resolve,reject) => {
    const timer = setTimeout(() => finish(new Error('Live readiness timed out')), 30_000);
    function finish(error) {
      clearTimeout(timer);
      socket.removeEventListener('message', message);
      socket.removeEventListener('close', closed);
      socket.removeEventListener('error', closed);
      if (error) reject(error); else resolve();
    }
    function closed() { finish(new Error('Live connection closed before readiness')); }
    function message(event) { if (JSON.parse(String(event.data)).type === 'live.ready') finish(); }
    socket.addEventListener('message',message);
    socket.addEventListener('error',closed);
    socket.addEventListener('close',closed);
  });
  return socket;
}

const profiles = ['record-edit','drive-upload','search','record-attachment','chat'];
async function work(user, index, admin, modulePath, attachmentField, witness) {
  const server = index % 2;
  const peer = 1 - server;
  const token = user.access_token;
  const profile = profiles[index % profiles.length];
  const title = `Mixed record ${index}`;
  if (profile === 'record-edit' || profile === 'record-attachment') {
    const record = await post(server,'record-create',`${modulePath}/records`,token,
      {operation_uid:randomUUID(),values:{title}},201);
    const recordPath = `${modulePath}/records/${record.uid}`;
    if (profile === 'record-edit') {
      await request(peer,'record-edit',recordPath,{token,method:'PATCH',body:{base_revision:record.revision,changes:{title:`${title} edited`}}});
      const saved = await get(server,'record-readback',recordPath,token);
      assert.equal(saved.values.title,`${title} edited`);
    } else {
      const data = payload(index);
      const form = new FormData();
      form.set('base_revision',String(record.revision));
      form.set('operation_uid',randomUUID());
      form.set('files',new Blob([data],{type:'application/octet-stream'}),`Mixed-${index}.bin`);
      const saved = await post(peer,'attachment-upload',`/records/${record.uid}/attachments/fields/${attachmentField}`,token,form,201);
      const [{uid}] = saved.attachments;
      const downloaded = await request(server,'attachment-download',`/records/${record.uid}/attachments/${uid}/download`,{token,bytes:true});
      assert.equal(digest(downloaded),digest(data));
      const query = index < requestedUsers ? '' : `&q=Mixed-${index}.bin`;
      const files = await get(peer,'files-list',`/files?flat=true&limit=50${query}`,token);
      assert.ok(files.entries.some(entry=>entry.file?.file_name===`Mixed-${index}.bin`),'Published attachment is discoverable');
    }
  } else if (profile === 'drive-upload') {
    const data = payload(index);
    const operation = randomUUID();
    await post(server,'drive-init','/drive/uploads',token,
      {operation_uid:operation,file_name:`Drive-${index}.bin`,mime_type:'application/octet-stream',size:data.length});
    await request(peer,'drive-part',`/drive/uploads/${operation}/parts/0`,{token,method:'PUT',body:data});
    const file = await post(server,'drive-finish',`/drive/uploads/${operation}/finish`,token);
    const downloaded = await request(peer,'drive-download',`/drive/items/${file.uid}/download`,{token,bytes:true});
    assert.equal(digest(downloaded),digest(data));
  } else if (profile === 'search') {
    const page = await get(server,'record-list',`${modulePath}/records?limit=50`,token);
    assert.ok(Array.isArray(page.data));
    const found = await get(peer,'workspace-search','/search?q=Qualification%20witness&scope=records',token);
    assert.ok(JSON.stringify(found).includes(witness),'Search returns the seeded witness');
  } else {
    const conversation = await post(server,'chat-direct','/collaboration/direct',token,
      {user_uid:admin.uid},index < requestedUsers ? 201 : 200);
    const path = `/collaboration/channels/${conversation.uid}/messages`;
    const body = `Mixed workload message ${index}`;
    const saved = await post(peer,'chat-send',path,token,{operation_uid:randomUUID(),body},201);
    const {messages} = await get(server,'chat-readback',path,token);
    assert.ok(messages.some(message=>message.uid===saved.uid&&message.body===body));
  }
  return {user:index,profile};
}

try {
  const health = await Promise.all(urls.map((_,i)=>get(i,'health','/system/update-health')));
  assert.ok(health.every(status=>status.ready && status.production_qualified===false));
  processIds = health.map(status=>status.pid);
  assert.equal(new Set(processIds).size,2,'This test requires separate application processes');
  const starting = await Promise.all(urls.map((_,i)=>get(i,'bootstrap-status','/auth/bootstrap/status')));
  assert.ok(starting.every(status=>status.setup_required===true),'Refusing a populated workspace');
  const email = 'admin@emx-mixed.test.invalid';
  await post(0,'create-admin','/auth/create',key,{email,name:'Mixed test administrator',password},201);
  assert.equal((await get(1,'bootstrap-status','/auth/bootstrap/status')).setup_required,false,'Both instances see the same account store');
  const admin = await post(1,'login-admin','/auth/authenticate',undefined,{email,password});
  const {module} = await post(0,'create-module','/admin/modules',admin.access_token,{name:'Qualification records',singular_name:'Qualification record'},201);
  const modulePath = `/modules/${module.uid}`;
  const fieldPath = `/admin${modulePath}/fields`;
  await post(0,'create-title',fieldPath,admin.access_token,{key:'title',label:'Title',field_type:'text',searchable:true,table_visible:true},201);
  const fieldResult = await post(0,'create-attachment-field',fieldPath,admin.access_token,{key:'files',label:'Supporting files',field_type:'attachments'},201);
  const field = fieldResult.field ?? fieldResult;
  assert.ok(field.uid);
  const witness = await post(1,'create-witness',`${modulePath}/records`,admin.access_token,{operation_uid:randomUUID(),values:{title:'Qualification witness'}},201);
  const counted = await get(0,'workflow-admin',`${modulePath}/workflow`,admin.access_token);
  const lightweight = await get(1,'workflow-view',`${modulePath}/workflow?include_existing_records=false`,admin.access_token);
  assert.equal(counted.existing_records,1);
  assert.equal(lightweight.existing_records,null);
  assert.deepEqual(lightweight.definition,counted.definition);
  const {policy} = await get(0,'files-policy','/files/policy',admin.access_token);
  await request(1,'enable-files','/files/policy',{token:admin.access_token,method:'PUT',body:{...policy,enabled:true,browse_levels:[2]}});
  const users = [];
  for (let first = 0; first < requestedUsers; first += 8) {
    const batch = Array.from({length:Math.min(8,requestedUsers-first)},(_,offset)=>first+offset);
    users.push(...await Promise.all(batch.map(async index=>{
      const email = `user-${index}@emx-mixed.test.invalid`;
      await post(index%2,'create-user','/user/create',admin.access_token,{email,name:`Mixed user ${index}`,password,access_level:2},201);
      const user = await post(1-index%2,'login-user','/auth/authenticate',undefined,{email,password});
      assert.ok(user.uid);
      await request(index%2,'grant-module',`/admin/accounts/${user.uid}/modules`,{
        token:admin.access_token,method:'PUT',body:{revision:0,grants:[{module_uid:module.uid,
          can_read:true,can_create:true,can_update:true,can_delete:false,can_configure:false,can_report:false,can_attachments:true}]},
      });
      return user;
    })));
  }
  assert.equal(new Set(users.map(user=>user.uid)).size,requestedUsers);
  phase = 'connect';
  const connected = await Promise.allSettled(users.map((user,index)=>connect(user,index%2)));
  const denied = connected.flatMap((value,index)=>value.status==='rejected'?[{user:index,profile:'live',error:String(value.reason)}]:[]);
  results = denied;
  assert.equal(denied.length,0,'Every user must open a real live socket before mixed work');
  const presence = await get(1,'presence','/presence',admin.access_token);
  assert.equal(presence.online,requestedUsers);
  phase = 'mixed';
  const started = performance.now();
  for (let wave = 1; wave <= waveCount; wave++) {
    if (wave > 1 && gapMs) await wait(gapMs);
    const first = (wave - 1) * requestedUsers;
    const waveStarted = performance.now();
    const settled = await Promise.allSettled(users.map((user,index)=>
      work(user,first+index,admin,modulePath,field.uid,witness.uid)));
    elapsed = Math.round(performance.now()-started);
    const outcomes = settled.map((value,index)=>value.status==='fulfilled'?value.value:
      {user:first+index,profile:profiles[index%profiles.length],error:String(value.reason).slice(0,300)});
    results.push(...outcomes);
    const failures = outcomes.filter(result=>result.error).length;
    const connected = sockets.filter(socket=>socket.readyState===WebSocket.OPEN).length;
    waves.push({wave,duration_ms:Math.round(performance.now()-waveStarted),failures,live_sockets:connected});
    assert.equal(connected,requestedUsers,`Every live socket must stay open through wave ${wave}`);
    assert.equal(failures,0,`Every operation and read-back must complete in wave ${wave}`);
  }
} catch (error) {
  results.push({phase,error:String(error).slice(0,300)});
  process.exitCode = 1;
} finally {
  for (const socket of sockets) socket.close();
  const mixed = requests.filter(request=>request.phase==='mixed');
  const sorted = mixed.map(request=>request.duration_ms).sort((a,b)=>a-b);
  const status = {passed:!process.exitCode,process_ids:processIds,requested_users:requestedUsers,
    live_sockets:sockets.length,mixed_ms:elapsed,mixed_requests:mixed.length,
    mixed_p95_ms:sorted.length?sorted[Math.ceil(.95*sorted.length)-1]:null,
    mixed_max_ms:sorted.at(-1)??null,failure_count:results.filter(result=>result.error).length};
  await writeFile(join(directory,'artifacts','mixed-results.json'),JSON.stringify({
    ...status,requested_waves:waveCount,wave_gap_ms:gapMs,payload_bytes:payloadBytes,waves,results,requests,
  },null,2),{flag:'wx'});
  console.log(JSON.stringify(status));
}
