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

async function promptFor(page: Page, sql: string, options?: Parameters<typeof mountFixture>[1]) {
  await mountFixture(page, options);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const ask = async (text: string) => {
    await editor.press('ControlOrMeta+a');
    await page.keyboard.insertText(text);
    await page.getByRole('button', { name: /^Run / }).click();
  };
  await ask(sql);
  const dialog = page.getByRole('dialog', { name: 'Query parameters' });
  return { dialog, ask,
    presets: dialog.getByRole('combobox', { name: 'Saved preset' }),
    name: dialog.getByRole('textbox', { name: 'Preset name' }),
    button: (label: string) => dialog.getByRole('button', { name: label, exact: true }),
    input: (label: string) => dialog.getByRole('textbox', { name: label, exact: true }) };
}

test('E05 restores typed values for the same SQL only and runs after a review', async ({ page }) => {
  const sql = 'SELECT :code, :amount, :note;';
  const { dialog, ask, presets, name, button, input } = await promptFor(page, sql);
  const kinds = dialog.locator('.query-parameter-row select');
  await input(':code').fill('007');
  await kinds.nth(0).selectOption('text');
  await input(':amount').fill('7');
  await kinds.nth(1).selectOption('number');
  await kinds.nth(2).selectOption('null');
  await name.fill('March');
  await button('Save preset').click();
  await expect(presets.locator('option:checked')).toHaveText('March');
  await button('Cancel').click();
  await ask(sql);
  await expect(input(':code')).toHaveValue('');
  await presets.selectOption({ label: 'March' });
  await expect(input(':code')).toHaveValue('007');
  expect((await fixture(page)).queryRequests).toEqual([]);
  await button('Continue').click();
  await expect.poll(async () => (await fixture(page)).queryRequests).toMatchObject([
    { sql, parameters: { code: { kind: 'text', value: '007' }, amount: { kind: 'number', value: '7' }, note: { kind: 'null' } } },
  ]);
  await ask('SELECT :amount, :code, :note;');
  await expect(presets.locator('option')).toHaveCount(1);
});

test('E05 duplicates, renames and deletes presets and refuses a taken name', async ({ page }) => {
  const { dialog, presets, name, button, input } = await promptFor(page, 'SELECT :code;');
  await input(':code').fill('1');
  await name.fill('One');
  await button('Save preset').click();
  await name.fill('Copy');
  await button('Duplicate preset').click();
  await expect(presets.locator('option')).toHaveText(['Choose a preset', 'One', 'Copy']);
  await name.fill('one');
  await button('Save preset').click();
  await expect(dialog.getByRole('alert')).toContainText('A preset with that name already exists for this query.');
  await name.fill('Two');
  await button('Rename preset').click();
  await expect(presets.locator('option')).toHaveText(['Choose a preset', 'One', 'Two']);
  await button('Delete preset').click();
  await expect(presets.locator('option')).toHaveText(['Choose a preset', 'One']);
  await expect(presets).toHaveValue('');
});

test('E05 stops at 20 presets and never offers them for sensitive values', async ({ page }) => {
  const { dialog, ask, presets, name, button, input } = await promptFor(page, 'SELECT :code;');
  await input(':code').fill('1');
  for (let index = 1; index <= 20; index++) {
    await name.fill(`Set ${index}`);
    await button('Save preset').click();
    await expect(presets.locator('option')).toHaveCount(index + 1);
  }
  await name.fill('Set 21');
  await expect(button('Save preset')).toBeDisabled();
  await button('Delete preset').click();
  await name.fill('Set 21');
  await expect(button('Save preset')).toBeEnabled();
  await dialog.getByRole('checkbox', { name: 'Mark :code as sensitive' }).check();
  await expect(button('Save preset')).toBeDisabled();
  await expect(dialog.getByRole('checkbox', { name: /Remember values/ })).toBeDisabled();
  await button('Cancel').click();
  await ask('SELECT :access_token;');
  await expect(input(':access_token')).toBeVisible();
  await expect(presets).toHaveCount(0);
});

test('E05 keeps presets on the connection that saved them', async ({ page }) => {
  const { presets, name, button, input, ask } = await promptFor(page, 'SELECT :code;', { extraLocal: true });
  await input(':code').fill('1');
  await name.fill('First connection');
  await button('Save preset').click();
  await expect(presets.locator('option')).toHaveCount(2);
  await button('Cancel').click();
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Second Local / postgres' });
  await ask('SELECT :code;');
  await expect(input(':code')).toHaveValue('');
  await expect(presets.locator('option')).toHaveCount(1);
});
