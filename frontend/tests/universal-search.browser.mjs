// Run against a fresh loopback EMX preview with native storage and OCR helpers.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { chromium, firefox, request } from 'playwright';
import { officeFixture } from './office-fixtures.mjs';

assert.equal(process.env.EMX_SEARCH_TEST_CONFIRM, 'disposable-preview');
const origin = new URL(process.env.EMX_SEARCH_TEST_URL);
assert.equal(origin.protocol, 'https:');
assert.equal(origin.hostname, '127.0.0.1');
const directory = process.env.EMX_SEARCH_TEST_ARTIFACTS;
const env = await readFile(join(directory, 'mx-origin.env'), 'utf8');
const setup = env.match(/^AUTH_KEYS=(\S+)$/m)?.[1];
assert.ok(setup);
const api = await request.newContext({baseURL: origin.href, ignoreHTTPSErrors: true});
const password = randomUUID() + ' search fixture!';
const accounts = {};
const email = (who) => `${who}@search.test.invalid`;
const call = async (path, actor, options = {}, status = 200) => {
  const token = accounts[actor]?.access_token ?? actor;
  const response = await api.fetch(path, { ...options, headers: {
    ...(token ? { Authorization: 'Bearer ' + token } : {}), ...options.headers
  } });
  assert.equal(response.status(), status, `${options.method ?? 'GET'} ${path}: ${await response.text()}`);
  return status === 204 ? undefined : response.json();
};
const post = (path, actor, data, status = 201) => call(path, actor, {method: 'POST', data}, status);
const search = (q, actor, scope = 'all', offset = 0, limit = 21) =>
  call('/mx/v1/search?' + new URLSearchParams({q, scope, offset, limit}), actor);
async function waitForFile(terms, actor, expectedName) {
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline) {
    const result = await search(terms, actor, 'files');
    const hit = result.files.find(f => f.file_name === expectedName);
    if (hit) return hit;
    await new Promise(resolve => setTimeout(resolve, 750));
  }
  assert.fail(`No content hit for ${terms} in ${expectedName}`);
}
function pdf(jpeg) {
  const body = Buffer.from(jpeg ? 'q 600 0 0 150 0 0 cm /Im0 Do Q' : 'BT /F1 28 Tf 25 60 Td (Typed PDF Forecast) Tj ET');
  const stream = (bytes, dictionary = '') => Buffer.concat([
    Buffer.from(`<< ${dictionary} /Length ${bytes.length} >>\nstream\n`), bytes, Buffer.from('\nendstream'),
  ]);
  const references = jpeg ? '/XObject << /Im0 5 0 R >>' : '/Font << /F1 5 0 R >>';
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 150] /Resources << ${references} >> /Contents 4 0 R >>`,
    stream(body),
    jpeg ? stream(jpeg, '/Type /XObject /Subtype /Image /Width 1200 /Height 300 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode')
         : '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ];
  let bytes = Buffer.from('%PDF-1.4\n');
  const offsets = objects.map((object, index) => {
    const offset = bytes.length;
    bytes = Buffer.concat([bytes, Buffer.from(`${index + 1} 0 obj\n`), Buffer.from(object), Buffer.from('\nendobj\n')]);
    return offset;
  });
  return Buffer.concat([bytes, Buffer.from(`xref\n0 6\n0000000000 65535 f \n${offsets.map(offset =>
    `${String(offset).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${bytes.length}\n%%EOF\n`)]);
}
async function putInDrive(fileName, mime, bytes, parent_uid) {
  const uid = randomUUID();
  const root = '/mx/v1/drive/uploads';
  await post(root, 'admin', {operation_uid: uid, file_name: fileName, mime_type: mime, size: bytes.length, last_modified: 1, parent_uid}, 200);
  const part = await api.put(`${root}/${uid}/parts/0`, {
    headers: {Authorization: 'Bearer ' + accounts.admin.access_token, 'Content-Type': 'application/octet-stream'}, data: bytes,
  });
  assert.ok(part.ok(), await part.text());
  return post(`${root}/${uid}/finish`, 'admin', undefined, 200);
}

let browser;
try {
  assert.equal((await call('/mx/v1/auth/bootstrap/status')).setup_required, true);
  for (const [who, access_level] of [['admin', 0], ['staff', 2], ['outsider', 2]]) {
    await post(who === 'admin' ? '/mx/v1/auth/create' : '/mx/v1/user/create', who === 'admin' ? setup : 'admin', {
      access_level, email: email(who), name: who, password,
    });
    accounts[who] = await post('/mx/v1/auth/authenticate', undefined, {email: email(who), password}, 200);
  }
  const capabilities = (await search('test', 'admin')).content_search;
  assert.deepEqual(capabilities, {pdf: true, image_ocr: true, pdf_ocr: true});
  const engines = {chromium, firefox};
  browser = await chromium.launch({executablePath: process.env.EMX_SEARCH_CHROMIUM});
  const scanPage = await browser.newPage();
  const {png, jpeg} = await scanPage.evaluate(() => {
    const image = document.createElement('canvas');
    image.width = 1200; image.height = 300;
    const ctx = image.getContext('2d');
    ctx.fillStyle = 'white'; ctx.fillRect(0, 0, 1200, 300);
    ctx.font = 'bold 84px sans-serif'; ctx.fillStyle = 'black'; ctx.fillText('DATA 201 LEDGER', 70, 170);
    return {png: image.toDataURL('image/png').split(',')[1], jpeg: image.toDataURL('image/jpeg', 0.96).split(',')[1]};
  });
  await scanPage.close();

  const {module} = await post('/mx/v1/admin/modules', 'admin', {name: 'Físcal register', singular_name: 'Fiscal entry', config: {}});
  const field = (key, type, config = {}) => post(`/mx/v1/admin/modules/${module.uid}/fields`, 'admin', {
    key, label: key, field_type: type, searchable: true, config,
  });
  await field('title', 'text');
  await field('private_note', 'text', {access_scope: 'creator'});
  const attachment = await field('private_file', 'attachments', {access_scope: 'creator'});
  const grantPath = `/mx/v1/admin/accounts/${accounts.staff.uid}/modules`;
  const {revision} = await call(grantPath, 'admin');
  await call(grantPath, 'admin', {method:'PUT', data:{revision, grants:[{
    module_uid: module.uid, can_read: true, can_attachments: true, can_create: false, can_update: false,
    can_delete: false, can_configure: false, can_report: false,
  }]}});
  const record = await post(`/mx/v1/modules/${module.uid}/records`, 'admin', {
    values: {title: 'Físcal checklist', private_note: 'Retraité confidential'}, operation_uid: randomUUID(),
  });
  const uploaded = await call(`/mx/v1/records/${record.uid}/attachments/fields/${attachment.uid}`, 'admin', {
    method: 'POST', multipart: {
      base_revision: String(record.revision), operation_uid: randomUUID(),
      files: {name: 'audit.pdf', mimeType: 'application/pdf', buffer: pdf(Buffer.from(jpeg, 'base64'))},
    },
  }, 201);
  assert.equal(uploaded.attachments.length, 1);

  const folder = await post('/mx/v1/drive/folders', 'admin', {
    name: 'Shared search fixtures', operation_uid: randomUUID(),
  }, 200);
  const image = await putInDrive('snap.png', 'image/png', Buffer.from(png, 'base64'), folder.uid);
  await post(`/mx/v1/drive/items/${folder.uid}/sharing`, 'admin', {user_uid: accounts.staff.uid, role: 'viewer'}, 200);
  await putInDrive('analysis.pdf', 'application/pdf', pdf());
  await putInDrive('correspondence.docx', 'application/vnd.openxmlformats-officedocument.wordprocessingml.document', officeFixture('.docx'));
  await putInDrive('worksheet.xlsx', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet', officeFixture('.xlsx'));
  await putInDrive('Renée workbook 50%_.txt', 'text/plain', Buffer.from('Uploaded report'));

  const channel = await post('/mx/v1/collaboration/channels', 'admin', {name: 'Finance discussion', member_uids: [accounts.staff.uid]});
  const {message} = await post(`/mx/v1/collaboration/channels/${channel.uid}/messages`, 'admin', {
    body: 'Please review Data 201 Ledger. The résumé has been approved.', operation_uid: randomUUID(),
  });
  await call(`/mx/v1/collaboration/messages/${message.uid}/files`, 'admin', {
    method: 'POST', multipart: {
      operation_uid: randomUUID(), file: {name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('Reconcile data 201 ledger using the signed schedule. Approved résumé.')},
    },
  }, 201);

  const audit = await waitForFile('data 201', 'admin', 'audit.pdf');
  assert.equal(audit.section, 'Page 1');
  assert.equal(audit.file_uid, uploaded.attachments[0].uid);
  assert.equal((await waitForFile('data 201', 'staff', 'snap.png')).section, 'Image text');
  assert.equal((await waitForFile('typed forecast', 'admin', 'analysis.pdf')).section, 'Page 1');
  assert.equal((await waitForFile('original document', 'admin', 'correspondence.docx')).section, 'Document');
  assert.equal((await waitForFile('original sheet', 'admin', 'worksheet.xlsx')).section, 'Sheet Budget · Row 1');
  assert.equal((await waitForFile('data 201', 'staff', 'notes.txt')).message_uid, message.uid);
  const all = await search('data 201', 'staff');
  assert.deepEqual(all.files.map(f => f.file_name).sort(), ['notes.txt','snap.png']);
  assert.deepEqual(all.messages.map(m => m.uid), [message.uid]);
  assert.deepEqual((await search('data 201', 'outsider')).files, []);
  assert.deepEqual((await search('data 201', 'outsider')).messages, []);
  assert.deepEqual((await search('audit.pdf', 'staff', 'files')).files, []);
  const first = (await search('data 201', 'staff', 'files', 0, 1)).files[0];
  const second = (await search('data 201', 'staff', 'files', 1, 1)).files[0];
  assert.notEqual(first.uid, second.uid);
  assert.equal((await search('FISCAL', 'staff')).modules[0].uid, module.uid);
  assert.equal((await search('FISCAL', 'staff')).results[0].uid, record.uid);
  assert.deepEqual((await search('FISCAL', 'outsider')).results, []);
  assert.equal((await search('register   fiscal', 'staff')).modules[0].uid, module.uid);
  assert.equal((await search('checklist fiscal fiscal', 'staff')).results[0].uid, record.uid);
  assert.deepEqual((await search('retraite', 'staff', 'records')).results, []);
  assert.equal((await search('retraite', 'admin', 'records')).results[0].uid, record.uid);
  const filename = 'Renée workbook 50%_.txt';
  assert.deepEqual((await search('workbook renee 50%_', 'admin', 'files')).files.map(f => f.file_name), [filename]);
  assert.deepEqual((await search('workbook renee', 'staff', 'files')).files, []);
  assert.deepEqual((await search('50%_', 'admin', 'files')).files.map(f => f.file_name), [filename]);
  assert.equal((await search('approved resume', 'staff', 'messages')).messages[0].uid, message.uid);
  assert.deepEqual((await search('approved resume', 'outsider', 'messages')).messages, []);
  const partialContent = await waitForFile('approved resu', 'staff', 'notes.txt');
  assert.match(partialContent.context, /Approved résumé/);
  assert.deepEqual((await search('approved resu', 'outsider', 'files')).files, []);
  assert.deepEqual((await search('fiscal', 'staff')).unavailable, []);
  const numberedRecord = await post(`/mx/v1/modules/${module.uid}/records`, 'admin', {
    values: {title: 'Checklist for 050527'}, operation_uid: randomUUID(),
  });
  await post(`/mx/v1/modules/${module.uid}/records`, 'admin', {
    values: {title: 'Checklist with hash a050527b'}, operation_uid: randomUUID(),
  });
  assert.equal((await search('checklist 050527', 'staff', 'records')).results[0].uid, numberedRecord.uid);
  const inModule = await call(`/mx/v1/modules/${module.uid}/records?q=checklist%20050527`, 'staff');
  assert.ok(inModule.data.some(row => row.uid === numberedRecord.uid));

  for (const [engine, type] of Object.entries(engines)) {
    if (engine !== 'chromium' && !process.env.EMX_SEARCH_FIREFOX) continue;
    const instance = engine === 'chromium' ? browser : await type.launch({executablePath: process.env.EMX_SEARCH_FIREFOX});
    try {
      const page = await instance.newPage({ignoreHTTPSErrors: true, viewport: {width: 1365, height: 900}});
      const errors = [];
      page.on('pageerror', error => errors.push(error.message));
      await page.goto(origin.href + '#search?q=prior%20search');
      await page.getByLabel('Email', {exact: true}).fill(email('staff'));
      await page.getByLabel('Password', {exact: true}).fill(password);
      await page.getByRole('button', {name: 'Sign in', exact: true}).click();
      await page.waitForURL(url => url.hash === '#dashboard');
      const mainNav = page.getByRole('navigation', {name: 'Main navigation'});
      assert.equal(await mainNav.getByRole('button').first().getAttribute('aria-current'), 'page');
      await mainNav.getByRole('button', {name: 'Search workspace'}).click();
      const input = page.getByRole('searchbox', {name: 'Search terms'});
      await input.fill('data 201');
      await input.press('Enter');
      const scanResult = page.getByRole('button', {name: 'Open snap.png', exact: true});
      await scanResult.waitFor();
      await page.reload();
      await scanResult.waitFor();
      assert.equal(await input.inputValue(), 'data 201');
      await page.screenshot({path: join(directory, `results-${engine}.png`)});
      await page.getByRole('navigation', {name: 'Search categories'}).getByRole('link', {name: 'Files', exact: true}).click();
      await scanResult.waitFor();
      const resultsUrl = page.url();
      const imagePreview = page.getByRole('dialog', {name: 'snap.png', exact: true});
      await scanResult.press('Enter');
      await imagePreview.getByRole('img', {name: 'snap.png'}).waitFor();
      await imagePreview.getByRole('img', {name: 'snap.png'}).evaluate(img => img.decode());
      assert.equal(page.url(), resultsUrl);
      await page.keyboard.press('Escape');
      await imagePreview.waitFor({state: 'hidden'});
      assert.equal(await scanResult.evaluate(el => el === document.activeElement), true);
      assert.equal(page.url(), resultsUrl);
      assert.equal(await input.inputValue(), 'data 201');

      const chatPreview = page.getByRole('dialog', {name: 'notes.txt', exact: true});
      await page.getByRole('button', {name: 'Open notes.txt', exact: true}).click();
      await chatPreview.getByText('Reconcile data 201 ledger using the signed schedule.').waitFor();
      assert.equal(page.url(), resultsUrl);
      await chatPreview.getByRole('link', {name: 'Go to location', exact: true}).click();
      await page.locator(`[data-message-uid="${message.uid}"]`).waitFor();
      await page.goBack();
      await scanResult.waitFor();

      await page.getByRole('link', {name: 'Go to location of snap.png', exact: true}).click();
      await page.getByRole('button', {name: 'Shared search fixtures', exact: true}).waitFor();
      await page.locator(`[data-drive-uid="${image.uid}"][aria-selected="true"]`).waitFor();
      assert.equal(await imagePreview.count(), 0);
      await page.goBack();
      await scanResult.waitFor();
      assert.equal(page.url(), resultsUrl);
      await page.getByRole('navigation', {name: 'Search categories'}).getByRole('link', {name: 'Messages', exact: true}).click();
      const messageResult = page.getByRole('region', {name: 'Messages', exact: true})
        .getByRole('listitem').filter({hasText: 'Please review Data 201 Ledger'})
        .getByRole('link', {name: 'admin', exact: true});
      await messageResult.click();
      await page.locator(`[data-message-uid="${message.uid}"]`).waitFor();
      await page.goBack();
      await messageResult.waitFor();
      await page.setViewportSize({width: 360, height: 800});
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
      assert.deepEqual(errors, []);
      await page.close();

      const adminPage = await instance.newPage({ignoreHTTPSErrors: true, viewport: {width: 1365, height: 900}});
      await adminPage.goto(origin.href);
      await adminPage.getByLabel('Email', {exact: true}).fill(email('admin'));
      await adminPage.getByLabel('Password', {exact: true}).fill(password);
      await adminPage.getByRole('button', {name: 'Sign in', exact: true}).click();
      await adminPage.getByRole('button', {name: 'Search workspace'}).click();
      const adminInput = adminPage.getByRole('searchbox', {name: 'Search terms'});
      await adminInput.fill('audit.pdf');
      await adminInput.press('Enter');
      await adminPage.getByRole('button', {name: 'Open audit.pdf', exact: true}).click();
      const pdfPreview = adminPage.getByRole('dialog', {name: 'audit.pdf', exact: true});
      await pdfPreview.getByTitle('Preview of audit.pdf').waitFor();
      assert.match(new URL(adminPage.url()).hash, /^#search\?/);
      await pdfPreview.getByRole('button', {name: 'Close preview', exact: true}).click();
      await adminInput.fill('correspondence.docx');
      await adminInput.press('Enter');
      await adminPage.getByRole('button', {name: 'Open correspondence.docx', exact: true}).click();
      const officePreview = adminPage.getByRole('dialog', {name: 'correspondence.docx', exact: true});
      await officePreview.getByRole('button', {name: 'Open in EMX Office', exact: true}).waitFor();
      assert.match(new URL(adminPage.url()).hash, /^#search\?/);
      await adminPage.close();
    } finally {
      if (engine !== 'chromium') await instance.close();
    }
  }
  await call(`/mx/v1/collaboration/channels/${channel.uid}/members/${accounts.staff.uid}`, 'admin', {method:'DELETE'}, 204);
  assert.deepEqual((await search('data 201', 'staff')).messages, []);
  assert.deepEqual((await search('data 201', 'staff', 'files')).files.map(f => f.file_name), ['snap.png']);
  console.log('Passed native file index, OCR, permission changes, universal search navigation and responsive browser checks.');
} finally {
  await browser?.close();
  await api.dispose();
}
