import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';

import { expect, test } from '../vswitcher.ts';

/** It stands for the computer that sends the stream, and says what restreamer says there. */
class StreamComputer {
  status: object = { app: 'restreamer', event_live: true, obs_streaming: true };
  private readonly server = createServer((_, answer) => {
    answer.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(this.status));
  });

  async start(): Promise<string> {
    await new Promise<void>((resolve) => this.server.listen(0, '127.0.0.1', resolve));
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}/api/status`;
  }

  stop(): void {
    this.server.close();
    this.server.closeAllConnections();
  }
}

test('the picture of the stream over the program says whether we are live', async ({ page, vswitcher, press }) => {
  const computer = new StreamComputer();
  const status = await computer.start();
  await vswitcher.command('sources/stream', { kind: 'ndi', name: 'Von k ľuďom', address: 'STREAM (OBS)' }, 'PUT');
  const { multiview } = (await vswitcher.state()).views;
  multiview.areas.push({ x: 2076, y: 496, width: 384, height: 216, cols: 1, rows: 1, fields: [{ source: 'stream' }] });
  await vswitcher.setView('multiview', multiview);
  const field = (text: string) => page.getByRole('region', { name: 'Multiview' }).getByText(text, { exact: true });
  await expect(field('Von k ľuďom')).toBeVisible();

  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Stream', { exact: true }));
  await page.getByLabel('Zdroj streamu').selectOption('Von k ľuďom');
  await page.getByLabel('Adresa stavu').fill(status);
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  expect((await vswitcher.settings()).stream).toEqual({ source: 'stream', status });

  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await expect(field('LIVE')).toBeVisible();
  // Nobody cuts to it by a click there: it is over the program.
  await press(field('LIVE'));
  await page.waitForTimeout(400);
  expect(await vswitcher.state()).toMatchObject({ program: 'cam1', preview: 'cam2', stream: { live: 'yes' } });
  computer.status = { event_live: true, obs_streaming: false };
  await expect(field('NIE SME LIVE')).toBeVisible();
  computer.stop();
  await expect(field('LIVE?')).toBeVisible({ timeout: 15_000 });

  // Taken away, it is a source like any other.
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Stream', { exact: true }));
  await expect(page.getByLabel('Adresa stavu')).toHaveValue(status);
  await page.getByLabel('Zdroj streamu').selectOption('žiadny');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  expect((await vswitcher.state()).stream).toBeUndefined();
  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await expect(field('Von k ľuďom')).toBeVisible();
});

test('a stream without a source or with a wrong address is not saved', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Stream', { exact: true }));
  const address = page.getByLabel('Adresa stavu');
  await address.fill('stream.example:8910');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('K adrese streamu treba vybrať aj zdroj');
  await page.getByLabel('Zdroj streamu').selectOption('SP-program');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Adresa stavu streamu začína http://');
  await expect(address).toHaveValue('stream.example:8910');
  expect((await vswitcher.settings()).stream).toBeNull();
});
