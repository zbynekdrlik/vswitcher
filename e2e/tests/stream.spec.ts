import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';

import { expect, test as base, type Vswitcher } from '../vswitcher.ts';

const [RED, GREY, ORANGE] = ['rgb(216, 40, 30)', 'rgb(90, 90, 110)', 'rgb(245, 166, 35)'] as const;

/** It stands for the computer that sends the stream, and says what restreamer says there. */
class StreamComputer {
  status: object = { app: 'restreamer', event_live: true, obs_streaming: true };
  address = '';
  private readonly server = createServer((_, answer) => {
    answer.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(this.status));
  });

  async start(): Promise<void> {
    await new Promise<void>((resolve) => this.server.listen(0, '127.0.0.1', resolve));
    this.address = `http://127.0.0.1:${(this.server.address() as AddressInfo).port}/api/status`;
  }

  stop(): void {
    this.server.close();
    this.server.closeAllConnections();
  }
}

const test = base.extend<{ computer: StreamComputer }>({
  computer: async ({}, use) => {
    const computer = new StreamComputer();
    await computer.start();
    await use(computer);
    computer.stop();
  },
});

/** The picture of the stream is seen small, over the program. */
async function show(vswitcher: Vswitcher): Promise<void> {
  await vswitcher.command('sources/stream', { kind: 'ndi', name: 'Von k ľuďom', address: 'STREAM (OBS)' }, 'PUT');
  const { multiview } = (await vswitcher.state()).views;
  multiview.areas.push({ x: 2076, y: 496, width: 384, height: 216, cols: 1, rows: 1, fields: [{ source: 'stream' }] });
  await vswitcher.setView('multiview', multiview);
}

test('the picture of the stream over the program says whether we are live', async ({ page, vswitcher, press, computer }) => {
  await show(vswitcher);
  await vswitcher.setSettings({ ...(await vswitcher.settings()), stream: { source: 'stream', status: computer.address } });
  const field = (text: string) => page.getByRole('region', { name: 'Multiview' }).getByText(text, { exact: true });
  const frame = (text: string) => field(text).locator('..');
  await expect(field('LIVE')).toHaveCSS('background-color', RED);
  await expect(frame('LIVE')).toHaveCSS('box-shadow', `${RED} 0px 0px 0px 3px inset`);
  // Nobody cuts to it by a click there: it is over the program.
  await press(field('LIVE'));
  await page.waitForTimeout(400);
  expect(await vswitcher.state()).toMatchObject({ program: 'cam1', preview: 'cam2' });
  computer.status = { event_live: true, obs_streaming: false };
  await expect(field('VÝSTUP STREAMU')).toHaveCSS('background-color', GREY);
  await expect(frame('VÝSTUP STREAMU')).toHaveCSS('box-shadow', `${GREY} 0px 0px 0px 3px inset`);
  computer.stop();
  await expect(field('VÝSTUP STREAMU · LIVE?')).toHaveCSS('background-color', ORANGE, { timeout: 15_000 });
});

test('which source is the stream is written in the settings, and taken away there', async ({ page, vswitcher, press, computer }) => {
  await show(vswitcher);
  const field = (text: string) => page.getByRole('region', { name: 'Multiview' }).getByText(text, { exact: true });
  await expect(field('Von k ľuďom')).toBeVisible();
  const save = async (source: string, status?: string) => {
    await press(page.getByRole('link', { name: 'Nastavenia' }));
    await press(page.getByText('Stream', { exact: true }));
    await page.getByLabel('Zdroj streamu').selectOption(source);
    if (status) await page.getByLabel('Adresa stavu').fill(status);
    await press(page.getByRole('button', { name: 'Uložiť' }));
    await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  };
  await save('Von k ľuďom', computer.address);
  expect((await vswitcher.settings()).stream).toEqual({ source: 'stream', status: computer.address });
  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await expect(field('LIVE')).toBeVisible();

  // Then it is a source like any other.
  await save('žiadny');
  expect((await vswitcher.settings()).stream).toBeNull();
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
