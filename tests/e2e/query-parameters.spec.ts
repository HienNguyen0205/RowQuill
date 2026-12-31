import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

const fixture = (page: Page) => page.evaluate(() => (window as unknown as {
  __rowquillFixture: { invocations: string[]; queryRequests: { sql: string; parameters?: unknown }[] };
}).__rowquillFixture);

test('prompts once for each name, keeps SQL intact and remembers the submitted value', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const sql = 'SELECT :customer_id, :customer_id;';
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText(sql);
  const run = page.getByRole('button', { name: /^Run / });
  const dialog = page.getByRole('dialog', { name: 'Query parameters' });
  const value = dialog.getByRole('textbox', { name: ':customer_id', exact: true });
  await run.click();
  await expect(value).toBeFocused();
  expect((await fixture(page)).invocations).not.toContain('open_session');
  await value.fill('unsubmitted');
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(dialog).toBeHidden();
  await run.click();
  await expect(value).toHaveValue('');
  await value.fill("O'Brien");
  await dialog.getByRole('button', { name: 'Continue' }).click();
  await expect.poll(async () => (await fixture(page)).queryRequests).toMatchObject([
    { sql, parameters: { customer_id: { kind: 'auto', value: "O'Brien" } } },
  ]);
  await expect(editor).toHaveValue(sql);
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.workspace'))).toContain(sql);
  await page.reload();
  await run.click();
  await expect(value).toHaveValue("O'Brien");
});

test('prompts for the selection first and for the whole script on Run entire script', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT :first_id;\nSELECT :second_id;');
  await editor.press('ControlOrMeta+a');
  await editor.press('ArrowLeft');
  await editor.press('Shift+End');
  const dialog = page.getByRole('dialog', { name: 'Query parameters' });
  await editor.press('ControlOrMeta+Enter');
  await expect(dialog.getByRole('textbox', { name: ':first_id', exact: true })).toBeVisible();
  await expect(dialog.getByRole('textbox', { name: ':second_id', exact: true })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect(dialog.getByRole('textbox', { name: ':first_id', exact: true })).toBeVisible();
  await expect(dialog.getByRole('textbox', { name: ':second_id', exact: true })).toBeVisible();
});

test('leaves password values out of storage unless the user asks to remember them', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('textbox', { name: 'SQL editor input' }).press('ControlOrMeta+a');
  await page.keyboard.insertText('ALTER ROLE app PASSWORD :secret_value;');
  await page.getByRole('button', { name: /^Run / }).click();
  const dialog = page.getByRole('dialog', { name: 'Query parameters' });
  await expect(dialog.getByRole('checkbox', { name: /Remember values/ })).not.toBeChecked();
  await dialog.getByRole('textbox', { name: ':secret_value', exact: true }).fill('hunter2');
  await dialog.getByRole('button', { name: 'Continue' }).click();
  await expect.poll(async () => (await fixture(page)).queryRequests.length).toBe(1);
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain('hunter2');
});

test('prompts for each question mark and only reuses its value for the same SQL', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const write = async (sql: string) => {
    await editor.press('ControlOrMeta+a');
    await page.keyboard.insertText(sql);
  };
  const run = page.getByRole('button', { name: /^Run / });
  const dialog = page.getByRole('dialog', { name: 'Query parameters' });
  const first = dialog.getByRole('textbox', { name: '?1', exact: true });
  const second = dialog.getByRole('textbox', { name: '?2', exact: true });
  const sql = 'SELECT * FROM orders WHERE id = ? AND note = ?;';
  await write(sql);
  await run.click();
  await expect(first).toBeFocused();
  await first.fill('7');
  await second.fill('paid');
  await dialog.getByRole('button', { name: 'Continue' }).click();
  await expect.poll(async () => (await fixture(page)).queryRequests).toMatchObject([
    { sql, parameters: { '?1': { kind: 'auto', value: '7' }, '?2': { kind: 'auto', value: 'paid' } } },
  ]);
  await run.click();
  await expect(first).toHaveValue('7');
  await expect(second).toHaveValue('paid');
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  await write('DELETE FROM orders WHERE id = ?;');
  await run.click();
  await expect(first).toHaveValue('');
});
