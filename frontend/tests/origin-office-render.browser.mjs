// Use a local Origin preview with the built Office assets. Serve synthetic files
// through intercepted API requests, while running the bundled editor normally.
import assert from 'node:assert/strict';
import { mkdtemp } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';
import { chromium, firefox } from 'playwright';
import { officeFixture } from './office-fixtures.mjs';
import { disconnectedBrowserAudio } from './silent-audio.mjs';

const origin = new URL(process.env.MX_ORIGIN_OFFICE_TEST_URL || 'https://localhost:21011').origin;
assert.match(new URL(origin).hostname, /^(localhost|127\.0\.0\.1)$/);
for (const key of ['TMPDIR', 'MX_ORIGIN_BROWSER_ARTIFACTS']) {
  assert.ok(isAbsolute(process.env[key] || ''), `Set ${key} on the test disk`);
}
const directory = await mkdtemp(join(process.env.MX_ORIGIN_BROWSER_ARTIFACTS, 'office-render-'));
const useFirefox = process.argv[2] === 'firefox';
const browser = await (useFirefox ? firefox : chromium).launch({
  executablePath: useFirefox ? process.env.MX_ORIGIN_FIREFOX_EXECUTABLE : process.env.MX_ORIGIN_CHROMIUM_EXECUTABLE,
  args: useFirefox ? [] : ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'],
  env: disconnectedBrowserAudio(directory),
});

async function waitForRenderedDocument(page, canvas) {
  await page.waitForFunction(() => {
    const canvas = document.getElementById('qtcanvas');
    const viewport = canvas.parentElement;
    return canvas.clientWidth === Math.max(960, viewport.clientWidth)
      && Math.abs(canvas.width - canvas.clientWidth * devicePixelRatio) < 2
      && Math.abs(canvas.height - canvas.clientHeight * devicePixelRatio) < 2;
  }, null, { timeout: 12_000 });

  // Use the composited view so the check includes the visible document,
  // including browsers that clear the finished WebGL drawing buffer.
  for (let attempt = 0; attempt < 8; attempt++) {
    const screenshot = await page.screenshot({ scale: 'css' });
    const painted = await canvas.evaluate(async (canvas, base64) => {
      const shot = new Image();
      shot.src = 'data:image/png;base64,' + base64;
      await shot.decode();
      const sample = document.createElement('canvas');
      sample.width = 24;
      sample.height = 24;
      const context = sample.getContext('2d');
      const bounds = canvas.getBoundingClientRect();
      context.drawImage(shot, 0, bounds.top + bounds.height * .3,
        canvas.parentElement.clientWidth, bounds.height * .5, 0, 0, 24, 24);
      const pixels = context.getImageData(0, 0, 24, 24).data;
      for (let index = 0; index < pixels.length; index += 4) {
        if (pixels[index] > 240 && pixels[index + 1] > 240 && pixels[index + 2] > 240) return true;
      }
      return false;
    }, screenshot.toString('base64'));
    if (painted) return;
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  assert.fail('Expected painted document pixels in the visible canvas');
}

try {
  for (const [extension, path, editor] of [
    ['.xlsx', 'index.html#file=fixture', true],
    ['.docx', 'attachment.html#record=fixture&attachment=fixture', false],
    ['.pptx', 'attachment.html#message_file=fixture', false],
  ]) {
    const file = officeFixture(extension);
    const name = 'Office viewport fixture' + extension;
    const context = await browser.newContext({
      viewport: { width: 360, height: 780 },
      deviceScaleFactor: 1.5,
      ignoreHTTPSErrors: true,
      serviceWorkers: 'block',
    });
    const unexpected = [];
    await context.addInitScript(() => sessionStorage.setItem('mx_origin_access_token', 'test-fixture'));
    await context.route('**/mx/v1/**', route => {
      const { pathname } = new URL(route.request().url());
      if (pathname === '/mx/v1/auth/session') return route.fulfill({ json: { uid: 'fixture-account' } });
      if (pathname === '/mx/v1/system/update-health') return route.fulfill({ json: { ready: true, configured: false } });
      if (pathname === '/mx/v1/account/preferences') return route.fulfill({ json: { preferences: { theme: 'dark', font_size_px: 32 } } });
      if (pathname === '/mx/v1/deployment/config') return route.fulfill({ json: { config: null } });
      if (pathname === '/mx/v1/drive/items/fixture/office') return route.fulfill({ json: {
        item: { uid: 'fixture', name, size: file.length, revision: 1, permission: 'editor' },
        version_uid: 'fixture-version',
      } });
      if (pathname.endsWith('/preview-ticket')) return route.fulfill({ json: { url: '/mx/v1/test/download', file_name: name } });
      if (pathname.endsWith('/download')) return route.fulfill({ body: file, contentType: 'application/octet-stream' });
      unexpected.push(pathname);
      return route.fulfill({ status: 404 });
    });

    const page = await context.newPage();
    try {
      await page.goto(origin + '/office/' + path);
      const canvas = page.locator('#qtcanvas');
      await canvas.waitFor({ state: 'visible', timeout: 90_000 });
      await page.locator('.office-loading').waitFor({ state: 'hidden' });
      for (const width of [360, 1100, 1560]) {
        if (width !== page.viewportSize().width) await page.setViewportSize({ width, height: 780 });
        try {
          await waitForRenderedDocument(page, canvas);
        } catch (cause) {
          throw new Error(`${name} did not render at ${width}px`, { cause });
        }
        if (width === 360) {
          const region = page.locator('.office-scrollport');
          await region.focus();
          await page.keyboard.press('ArrowRight');
          await page.waitForFunction(() => document.querySelector('.office-scrollport').scrollLeft > 0);
          if (!editor) await page.getByRole('button', { name: 'Download original', exact: true }).waitFor();
        }
      }
      if (editor) {
        await canvas.focus();
        await page.locator('#qtcanvas[data-native-focused=true]').waitFor();
        await page.keyboard.press('ArrowRight');
        await page.locator('[aria-label="Selected cell"]').filter({ hasText: 'B1' }).waitFor({ state: 'attached' });
      }
      assert.deepEqual(unexpected, []);
      console.log(`Rendered ${name} at phone and desktop widths`);
    } catch (error) {
      await page.screenshot({ path: join(directory, `failure${extension}.png`), timeout: 10_000 }).catch(() => {});
      throw error;
    } finally {
      await context.close();
    }
  }
} finally {
  await browser.close();
}
