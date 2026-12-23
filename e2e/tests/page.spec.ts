import { expect, test } from '../vswitcher.ts';

test('without a connection the page says so, and it comes back by itself', async ({ page, context, press }) => {
  // The browser is told that it has no network, which ends no connection that is open, so the page is loaded
  // with one that can be cut.
  let cut = () => {};
  let isCut = false;
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    if (isCut) {
      void socket.close();
      return;
    }
    const server = socket.connectToServer();
    cut = () => {
      isCut = true;
      void socket.close();
      void server.close();
    };
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  cut();
  await expect(page.getByRole('alert')).toContainText('Bez spojenia s vswitcherom');
  await press(page.getByRole('button', { name: 'Cam 5', exact: true }));
  await expect(page.getByRole('status')).toHaveText('vswitcher neodpovedá');
  isCut = false;
  await expect(page.getByRole('alert')).toBeEmpty();
  // What was pressed meanwhile is not done later.
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Cam 2');
  expect(context.pages()).toHaveLength(1);
});

test('a connection that never opens is given up', async ({ page }) => {
  let tries = 0;
  await page.routeWebSocket(/\/api\/v1\/ws$/, async (socket) => {
    tries += 1;
    if (tries === 1) await new Promise(() => {});
    socket.connectToServer();
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1', { timeout: 10_000 });
  expect(tries).toBe(2);
});

test('a page of an older version loads itself again, and only once', async ({ page }) => {
  let loads = 0;
  page.on('load', () => loads++);
  let restart = () => {};
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    const server = socket.connectToServer();
    restart = () => {
      void socket.close();
      void server.close();
    };
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  await expect(page.locator('#version')).not.toBeEmpty();
  expect(loads).toBe(1);
  await page.route('**/api/status', (route) => route.fulfill({ json: { version: '99.0.0' } }));
  restart();
  await expect.poll(() => loads).toBe(2);
  await expect(page.locator('#version')).toHaveText('v99.0.0');
  await page.waitForTimeout(1000);
  expect(loads).toBe(2);
});

test('the page can be installed', async ({ page, vswitcher }) => {
  const link = page.locator('link[rel=manifest]');
  // Behind Cloudflare Access it is given only to somebody who is signed in.
  await expect(link).toHaveAttribute('crossorigin', 'use-credentials');
  const answer = await page.request.get(vswitcher.address + (await link.getAttribute('href')));
  const manifest = await answer.json();
  expect(manifest).toMatchObject({ name: 'vswitcher', start_url: '/', display: 'standalone' });
  for (const { src, sizes } of manifest.icons) {
    const size = await page.evaluate(async (src) => {
      const image = new Image();
      image.src = src;
      await image.decode();
      return `${image.naturalWidth}x${image.naturalHeight}`;
    }, src);
    expect(size).toBe(sizes);
  }
  // The worker that installing needs starts only over https; here it is started by hand.
  const works = await page.evaluate(async () => {
    const worker = await navigator.serviceWorker.register('/sw.js');
    await navigator.serviceWorker.ready;
    return worker.active !== null && (await fetch('/api/status')).ok;
  });
  expect(works).toBe(true);
});
