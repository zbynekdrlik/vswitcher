import type { Locator, Page } from '@playwright/test';
import { expect, pause, slow, test, type Vswitcher } from '../vswitcher.ts';

type Item = { source: string; on: boolean };
type Source = { id: string; name: string; kind: string; address?: string; zoom?: number; transparent?: boolean };

/** What is in a scene, from below. What is off has a minus. */
async function scene(vswitcher: Vswitcher, id: string): Promise<string | undefined> {
  const items: Item[] | undefined = (await vswitcher.state()).scenes[id];
  return items?.map((item) => (item.on ? '' : '-') + item.source).join(' ');
}

async function source(vswitcher: Vswitcher, id: string): Promise<Source | undefined> {
  const { sources }: { sources: Source[] } = await vswitcher.state();
  return sources.find((one) => one.id === id);
}

/** The button of a scene in the list. */
const inList = (page: Page, name: string): Locator =>
  page.getByRole('group', { name: 'Scény' }).getByRole('button', { name: new RegExp(`^${name}( \\d+)?$`) });

/** The sources of the open scene, as they are on the screen from above. */
const lines = (page: Page): Locator => page.locator('.scene li .name b');

test('a scene shows its sources, and they are moved, switched off, taken out and added', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByRole('link', { name: /Scény a zdroje/ }));
  // The scene in program is open.
  await expect(page.getByLabel('Názov scény')).toHaveValue('Cam 1');
  await expect(page.getByText('v programe')).toBeVisible();
  await press(inList(page, 'Moderatori'));
  await expect(page.getByLabel('Názov scény')).toHaveValue('Moderatori');
  await expect(lines(page)).toHaveText(['Moderatori – stránka', 'Cam 3']);

  await press(page.getByRole('switch', { name: 'Moderatori – stránka' }));
  await expect(page.getByRole('switch', { name: 'Moderatori – stránka' })).toHaveText('vypnuté');
  await expect.poll(() => scene(vswitcher, 'moderatori')).toBe('cam3 -moderatori-page');

  await expect(page.getByRole('button', { name: 'Moderatori – stránka: vyššie' })).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Cam 3: nižšie' })).toBeDisabled();
  await press(page.getByRole('button', { name: 'Cam 3: vyššie' }));
  await expect(lines(page)).toHaveText(['Cam 3', 'Moderatori – stránka']);
  await expect.poll(() => scene(vswitcher, 'moderatori')).toBe('-moderatori-page cam3');

  await press(page.getByRole('button', { name: 'Moderatori – stránka: odobrať zo scény' }));
  await expect(lines(page)).toHaveText(['Cam 3']);
  await page.getByLabel('Zdroj, ktorý sa pridá').selectOption('SP-program (NDI zdroj)');
  await press(page.getByRole('button', { name: 'Pridať', exact: true }));
  await expect(lines(page)).toHaveText(['SP-program', 'Cam 3']);
  await expect.poll(() => scene(vswitcher, 'moderatori')).toBe('cam3 sp-program');

  // It is there after the page is opened again.
  await page.reload();
  await press(inList(page, 'Moderatori'));
  await expect(lines(page)).toHaveText(['SP-program', 'Cam 3']);
});

test('a scene is made, named, cut and deleted', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: '+ Nová scéna' }));
  const name = page.getByLabel('Názov scény');
  await expect(name).toHaveValue('Nová scéna');
  await expect(page.getByText('Scéna je prázdna')).toBeVisible();
  await page.getByLabel('Zdroj, ktorý sa pridá').selectOption('Cam 5 (kamera)');
  await press(page.getByRole('button', { name: 'Pridať', exact: true }));
  await expect(lines(page)).toHaveText(['Cam 5']);
  await name.fill('Hostia');
  await name.press('Enter');
  await expect(inList(page, 'Hostia')).toBeVisible();
  await press(page.getByRole('button', { name: 'Kopírovať scénu' }));
  await expect(name).toHaveValue('Hostia – kópia');
  await expect.poll(() => scene(vswitcher, 'scene-2')).toBe('cam5');

  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await press(page.getByRole('button', { name: 'Hostia', exact: true }));
  await press(page.getByRole('button', { name: 'Strih', exact: true }));
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Hostia');
  await expect.poll(async () => (await vswitcher.state()).tally.program).toContain('cam5');

  // What is seen now is not deleted.
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(inList(page, 'Hostia'));
  await expect(page.getByRole('button', { name: 'Zmazať scénu' })).toBeDisabled();
  await press(inList(page, 'Hostia – kópia'));
  await press(page.getByRole('button', { name: 'Zmazať scénu' }));
  // It asks first.
  expect(await scene(vswitcher, 'scene-2')).toBe('cam5');
  await press(page.getByRole('button', { name: 'Naozaj zmazať?' }));
  await expect(inList(page, 'Hostia – kópia')).toHaveCount(0);
  await expect(name).toHaveValue('Hostia');
  expect(await source(vswitcher, 'scene-2')).toBeUndefined();
});

test('a new page is added to CG, gets a button and is deleted again', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(inList(page, 'CG'));
  await page.getByLabel('Zdroj, ktorý sa pridá').selectOption('Nová stránka…');
  await press(page.getByRole('button', { name: 'Pridať', exact: true }));
  await expect(lines(page).first()).toHaveText('Nová stránka');
  // Nothing gets on air by itself.
  await expect(page.getByRole('switch', { name: 'Nová stránka' })).toHaveText('vypnuté');
  expect((await vswitcher.state()).cg['page-1'].state).toBe('off');
  await press(page.getByRole('button', { name: /^Nová stránka stránka/ }));
  await page.getByLabel('Názov', { exact: true }).fill('Odpočet');
  await page.getByLabel('Názov', { exact: true }).press('Enter');
  await page.getByLabel('Adresa stránky').fill('https://odpocet.example/');
  await page.getByLabel('Adresa stránky').press('Enter');
  await expect.poll(() => source(vswitcher, 'page-1')).toMatchObject({ name: 'Odpočet', address: 'https://odpocet.example/' });

  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await press(page.getByRole('button', { name: /CG Odpočet/ }));
  await expect.poll(async () => (await vswitcher.state()).cg['page-1'].state).toBe('on');

  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  const remove = page.getByRole('button', { name: 'Odpočet: Zmazať' });
  await expect(remove).toBeDisabled();
  await expect(page.getByRole('button', { name: /^Odpočet stránka · v scénach: CG/ })).toBeVisible();
  await press(page.getByRole('button', { name: 'Scény', exact: true }));
  await press(inList(page, 'CG'));
  await press(page.getByRole('button', { name: 'Odpočet: odobrať zo scény' }));
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  await press(remove);
  await press(page.getByRole('button', { name: 'Odpočet: Naozaj zmazať?' }));
  await expect(remove).toHaveCount(0);
  expect(await source(vswitcher, 'page-1')).toBeUndefined();
});

test('a source that nobody uses any more is deleted', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  await press(page.getByRole('button', { name: 'Moderatori – NDI: Zmazať' }));
  await press(page.getByRole('button', { name: 'Moderatori – NDI: Naozaj zmazať?' }));
  await expect.poll(() => source(vswitcher, 'moderatori-ndi')).toBeUndefined();
  await expect(page.getByText('Moderatori – NDI')).toHaveCount(0);
  // A camera belongs to the box.
  await expect(page.getByRole('button', { name: 'Cam 1: Zmazať' })).toHaveCount(0);
});

test('an NDI source covers the whole camera when its transparency is off', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  await press(page.getByRole('button', { name: /^SP-program NDI zdroj/ }));
  const turn = page.getByRole('switch', { name: 'Priehľadnosť' });
  await expect(turn).toHaveAttribute('aria-checked', 'true');
  await press(turn);
  await expect(turn).toHaveText('vypnuté');
  expect((await source(vswitcher, 'sp-program'))?.transparent).toBe(false);
  // A page is made to lie over a camera.
  await press(page.getByRole('button', { name: /^SP-program NDI zdroj/ }));
  await press(page.getByRole('button', { name: /^Bible stránka/ }));
  await expect(page.getByLabel('Adresa stránky')).toBeVisible();
  await expect(turn).toHaveCount(0);
});

test('a camera is made larger, and what cannot be is said', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: /^Cam 1 kamera/ }));
  const zoom = page.getByLabel('Zväčšenie v %');
  await expect(zoom).toHaveValue('100');
  await zoom.fill('105');
  await zoom.press('Enter');
  await expect.poll(async () => (await source(vswitcher, 'cam1'))?.zoom).toBe(105);
  await zoom.fill('300');
  await zoom.press('Enter');
  await expect(page.getByRole('status')).toHaveText('Zväčšenie kamery je 100 až 200 %');
  await expect(zoom).toHaveValue('105');
  expect((await source(vswitcher, 'cam1'))?.zoom).toBe(105);
});

test('what is being typed stays when the answer to the one before comes', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await slow(page, () => pause(400));
  await press(page.getByRole('button', { name: /^Cam 1 kamera/ }));
  const zoom = page.getByLabel('Zväčšenie v %');
  await zoom.fill('105');
  await zoom.press('Enter');
  await zoom.fill('110');
  await expect.poll(async () => (await source(vswitcher, 'cam1'))?.zoom).toBe(105);
  // The page learns it so much later.
  await pause(800);
  await expect(zoom).toHaveValue('110');
  await zoom.press('Enter');
  await expect.poll(async () => (await source(vswitcher, 'cam1'))?.zoom).toBe(110);
  await expect(zoom).toHaveValue('110');
  // Typed and taken back, it is as vswitcher has it.
  await zoom.pressSequentially('5');
  await zoom.press('Backspace');
  await vswitcher.command('sources/cam1', { zoom: 120 }, 'PUT');
  await pause(800);
  await expect(zoom).toHaveValue('110');
  await zoom.blur();
  await expect(zoom).toHaveValue('120');
});

test('the keyboard of a phone changes nothing in an address', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  await press(page.getByRole('button', { name: /^Bible stránka/ }));
  const address = page.getByLabel('Adresa stránky');
  await expect(address).toHaveAttribute('autocapitalize', 'none');
  await expect(address).toHaveAttribute('autocorrect', 'off');
  // And who begins it with a capital letter is right too.
  await address.fill('Http://bible.example/');
  await address.press('Enter');
  await expect.poll(async () => (await source(vswitcher, 'bible'))?.address).toBe('Http://bible.example/');
});

test('quick changes of a scene on a slow line are all kept', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await slow(page, () => pause(400));
  await press(inList(page, 'Moderatori'));
  await press(page.getByRole('switch', { name: 'Cam 3' }));
  await press(page.getByRole('button', { name: 'Cam 3: vyššie' }));
  await page.getByLabel('Zdroj, ktorý sa pridá').selectOption('Bible (stránka)');
  await press(page.getByRole('button', { name: 'Pridať', exact: true }));
  // The operator sees it at once, long before vswitcher has it.
  await expect(lines(page)).toHaveText(['Bible', 'Cam 3', 'Moderatori – stránka'], { timeout: 300 });
  await expect.poll(() => scene(vswitcher, 'moderatori')).toBe('moderatori-page -cam3 bible');
});

test('two people change one scene, and nothing of either is lost', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await slow(page, () => pause(600));
  await press(inList(page, 'Moderatori'));
  await page.getByLabel('Zdroj, ktorý sa pridá').selectOption('Bible (stránka)');
  await press(page.getByRole('button', { name: 'Pridať', exact: true }));
  // It is still on the way when somebody else is faster.
  await vswitcher.command('scenes/moderatori/cam3', { on: false });
  expect(await scene(vswitcher, 'moderatori')).toBe('-cam3 moderatori-page');
  await expect.poll(() => scene(vswitcher, 'moderatori')).toBe('-cam3 moderatori-page bible');
  await expect(lines(page)).toHaveText(['Bible', 'Moderatori – stránka', 'Cam 3']);
  await expect(page.getByRole('switch', { name: 'Cam 3' })).toHaveText('vypnuté');
});

test('the open scene stays when somebody cuts', async ({ page, vswitcher }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  const name = page.getByLabel('Názov scény');
  await expect(name).toHaveValue('Cam 1');
  await expect(page.getByText('v programe')).toBeVisible();
  await vswitcher.command('program', { source: 'cam4', kind: 'cut' });
  await expect(page.getByText('v programe')).toHaveCount(0);
  await expect(name).toHaveValue('Cam 1');
});

test('a new page gets a scene of its own and is cut with it', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  await press(page.getByRole('button', { name: '+ Nová stránka' }));
  await press(page.getByRole('button', { name: /^Nová stránka stránka · v žiadnej scéne/ }));
  const make = page.getByRole('button', { name: 'Urobiť z neho aj scénu' });
  await press(make);
  await expect(make).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Nová stránka stránka · len vo svojej scéne/ })).toBeVisible();
  expect(await scene(vswitcher, 'page-1')).toBe('page-1 cg');
  await press(page.getByRole('button', { name: 'Scény', exact: true }));
  await expect(inList(page, 'Nová stránka')).toBeVisible();
});

test('a full scene takes no other page, and nothing of it is left behind', async ({ page, vswitcher, press }) => {
  await vswitcher.command('scenes/cam1/bible', {}, 'PUT');
  await vswitcher.command('scenes/cam1/ableset', {}, 'PUT');
  await vswitcher.command('scenes/cam1/camera-info', {}, 'PUT');
  await page.goto(`${vswitcher.address}/#sceny`);
  const full = page.getByText('Cez seba leží najviac 6 stránok a NDI zdrojov');
  await expect(lines(page)).toHaveCount(5);
  await expect(full).toHaveCount(0);
  const which = page.getByLabel('Zdroj, ktorý sa pridá');
  const add = page.getByRole('button', { name: 'Pridať', exact: true });
  await which.selectOption('Moderatori – stránka (stránka)');
  await press(add);
  await expect(full).toBeVisible();
  await which.selectOption('Nová stránka…');
  await press(add);
  await expect(page.getByRole('status')).toContainText('Viac sa nezmestí');
  await expect.poll(() => source(vswitcher, 'page-1')).toBeUndefined();
  await expect(lines(page)).toHaveCount(6);
});

test('what somebody else changes in a scene is seen at once', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(inList(page, 'Moderatori'));
  await expect(lines(page)).toHaveCount(2);
  await vswitcher.command('scenes/moderatori/cam3', { on: false });
  await expect(page.getByRole('switch', { name: 'Cam 3' })).toHaveText('vypnuté');
  await vswitcher.command('moderatori', { camera: 'cam6' });
  await expect(lines(page)).toHaveText(['Moderatori – stránka', 'Cam 6']);
});
