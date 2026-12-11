import assert from 'node:assert/strict';
import { mkdtemp, readFile, realpath, stat } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { request } from 'playwright';

export async function connectEmxPreview() {
  assert.equal(process.env.EMX_UI_TEST_CONFIRM, 'disposable-preview');
  const settingsPath = await realpath(process.env.EMX_UI_TEST_SETTINGS);
  const scratch = await realpath(process.env.TMPDIR);
  const testDisk = /^\/mnt\/(?:HDD1TB00[12]\/mx-origin-tests|PROJECT-DISK-1TB)\//;
  assert.match(settingsPath, testDisk);
  assert.match(scratch + '/', testDisk);
  const metadata = await stat(settingsPath);
  assert.ok(metadata.isFile() && metadata.uid === process.getuid() && (metadata.mode & 0o077) === 0);
  const { url, signup_key: signupKey } = JSON.parse(await readFile(settingsPath, 'utf8'));
  const origin = new URL(url);
  assert.equal(origin.href, `https://127.0.0.1:${origin.port}/`);
  assert.match(signupKey, /^[a-f0-9-]{36}$/);

  const directory = await mkdtemp(join(dirname(settingsPath), 'emx-browser-'));
  const api = await request.newContext({ baseURL: origin.href, ignoreHTTPSErrors: true });
  try {
    const response = await api.get('/mx/v1/system/update-health');
    assert.equal(response.status(), 200);
    const health = await response.json();
    assert.equal(health.ready, true);
    assert.equal(health.managed, false);
    assert.equal(health.configured, false);
  } catch (error) {
    await api.dispose();
    throw error;
  }

  return {
    directory, signupKey, port: origin.port,
    async call(path, token, method = 'GET', data, expected = [200]) {
      const reply = await api.fetch(path, {
        method, data, headers: token ? { Authorization: `Bearer ${token}` } : {},
      });
      assert.ok(expected.includes(reply.status()), `${method} ${path} returned ${reply.status()}`);
      return { body: await reply.json() };
    },
    close: () => api.dispose(),
  };
}
