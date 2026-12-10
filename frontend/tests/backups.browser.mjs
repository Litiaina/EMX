// Populated managed EMX fixture only. The independent worker must be watching
// its queue. This test pauses the fixture to capture a real recovery point.
import assert from 'node:assert/strict';
import { readFile, realpath, stat, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { chromium } from 'playwright';
import { disconnectedBrowserAudio } from './silent-audio.mjs';

assert.equal(process.env.EMX_BACKUP_TEST_CONFIRM, 'isolated-managed-deployment');
const settingsFile = await realpath(process.env.EMX_BACKUP_TEST_SETTINGS);
assert.match(settingsFile, /^\/mnt\/HDD1TB00[12]\/mx-origin-tests\/.+/);
assert.equal((await stat(settingsFile)).mode & 0o077, 0);
const directory = dirname(settingsFile);
const { url, email, password } = JSON.parse(await readFile(settingsFile, 'utf8'));
const origin = new URL(url);
assert.equal(origin.protocol, 'https:');
assert.equal(origin.hostname, '127.0.0.1');
assert.match(email, /@example\.test$/);
const browser = await chromium.launch({
  headless: true,
  executablePath: process.env.EMX_TEST_CHROMIUM || undefined,
  env: disconnectedBrowserAudio(directory),
  args: ['--no-sandbox', '--mute-audio'],
});
try {
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 960, height: 780 } });
  const auth = await context.request.post(new URL('/mx/v1/auth/authenticate', origin).href, {
    data: { email, password },
  });
  assert.equal(auth.status(), 200);
  const tokens = await auth.json();
  const base = new URL('/mx/v1/admin/backups', origin).href;
  const headers = { Authorization: `Bearer ${tokens.access_token}` };
  const before = await context.request.get(base, { headers });
  assert.equal(before.status(), 200);
  const state = await before.json();
  assert.equal(state.configured, true);
  assert.equal(state.busy, false);
  const known = new Set(state.history.map(item => item.uid));

  await context.addInitScript(({ expectedOrigin, session }) => {
    if (location.origin !== expectedOrigin || window !== window.top) return;
    sessionStorage.setItem('mx_origin_access_token', session.access_token);
    sessionStorage.setItem('mx_origin_refresh_token', session.refresh_token);
  }, { expectedOrigin: origin.origin, session: tokens });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(new URL('/#admin?section=backups', origin).href);
  const panel = page.getByRole('region', { name: 'Workspace backups' });
  await panel.getByRole('button', { name: 'Create backup', exact: true }).click();
  const dialog = page.getByRole('alertdialog', { name: 'Create a workspace backup?' });
  await dialog.getByRole('button', { name: 'Create backup', exact: true }).click();
  await panel.getByRole('status').filter({ hasText: 'Backup in progress' }).waitFor({ timeout: 10_000 });
  let point;
  const deadline = Date.now() + 180_000;
  while (Date.now() < deadline && !point) {
    const response = await context.request.get(base, { headers, timeout: 3000 }).catch(() => null);
    if (response?.ok()) {
      const status = await response.json();
      point = status.history.find(item => !known.has(item.uid));
    }
    if (!point) await new Promise(resolve => setTimeout(resolve, 1500));
  }
  assert.equal(point?.phase, 'completed', point?.error || 'No completed recovery point');
  await panel.getByText(`${point.uid}.recovery`, { exact: true }).waitFor();
  await page.reload();
  await panel.getByText(`${point.uid}.recovery`, { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  await page.screenshot({ path: join(directory, 'backup-history.png') });
  await writeFile(join(directory, 'backup-browser.json'), JSON.stringify({ passed: true, operation_uid: point.uid }));
  console.log('Managed backup queued, confirmed by the independent worker, and retained in the browser after reload.');
} finally {
  await browser.close();
}
