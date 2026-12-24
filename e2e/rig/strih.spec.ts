import { expect, test } from '../vswitcher.ts';

type Source = { id: string; name: string; kind: string; signal: string };

test('the page cuts the real cameras', async ({ page, vswitcher, press }) => {
  const sources: Source[] = (await vswitcher.state()).sources;
  const cameras = sources.filter((one) => one.kind === 'camera' && one.signal === 'ok');
  expect(cameras.length).toBeGreaterThan(1);
  const strih = page.getByRole('button', { name: 'Strih', exact: true });
  for (const camera of cameras) {
    await press(page.getByRole('button', { name: camera.name, exact: true }));
    await expect(page.getByLabel('Náhľad', { exact: true })).toContainText(camera.name);
    await press(strih);
    await expect(page.getByLabel('Program', { exact: true })).toContainText(camera.name);
    await expect.poll(async () => (await vswitcher.state()).tally.program).toEqual([camera.id]);
  }
});

test('the page fades to Moderatori and lays CG over the program', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('button', { name: 'Moderatori', exact: true }));
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Moderatori');
  await press(page.getByRole('button', { name: 'Prelínačka' }));
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Moderatori');
  const presenter = page.getByRole('button', { name: /CG Presenter/ });
  await press(presenter);
  await expect.poll(async () => (await vswitcher.state()).cg.presenter.state).toBe('on');
  await press(presenter);
  await expect.poll(async () => (await vswitcher.state()).cg.presenter.state).toBe('off');
});
