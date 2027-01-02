import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('S04 keeps a projected cell distinct in the grid, inspector, clipboard and pin', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text: string) => {
      Object.assign(window, { copiedResult: text });
    } } });
  });
  await mountFixture(page, { maskedResult: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  const masked = grid.getByRole('gridcell', { name: 'Masked value •••• 1234' });
  await expect(masked).toBeVisible();
  await expect(masked).toHaveAttribute('aria-readonly', 'true');
  await expect(grid.getByRole('gridcell', { name: '44', exact: true })).toBeVisible();
  await masked.dblclick();
  const inspector = page.getByRole('complementary', { name: 'Cell inspector' });
  await expect(inspector).toContainText('•••• 1234');
  await expect(inspector.getByRole('button', { name: 'View JSON tree' })).toHaveCount(0);
  await inspector.getByRole('button', { name: 'Copy cell value' }).click();
  expect(await page.evaluate(() => Reflect.get(window, 'copiedResult'))).toBe('•••• 1234');
  await inspector.getByRole('button', { name: 'Close inspector' }).click();
  await page.getByRole('button', { name: 'Pin result' }).click();
  await page.getByRole('button', { name: /^Pinned/ }).click();
  await expect(masked).toBeVisible();
  await page.evaluate(() => Reflect.get(window, '__rowquillFixture').changeMasking());
  await expect(page.getByRole('button', { name: /^Pinned/ })).toHaveCount(0);
  await expect(masked).toHaveCount(0);
  await expect(page.locator('.workspace-notice')).toContainText('Data masking changed.');
});

test('S04 keeps drafts hidden after a masking change until they are reviewed', async ({ page }) => {
  page.on('dialog', dialog => void dialog.accept());
  await mountFixture(page);
  const call = (name: string) => page.evaluate(name => Reflect.get(window, '__rowquillFixture')[name](), name);
  const editor = page.getByRole('region', { name: 'SQL editor' });
  const openSafety = async () => {
    await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
    await page.getByText('Settings', { exact: true }).click();
    await page.getByRole('button', { name: 'Connection safety' }).click();
    return page.getByRole('dialog', { name: 'Connection safety' });
  };
  for (const choice of ['Show hidden SQL', 'Delete hidden SQL']) {
    await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
    await page.getByRole('textbox', { name: 'SQL editor input' }).press('ControlOrMeta+a');
    await page.keyboard.insertText("SELECT 'secret42'");
    await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.workspace'))).toContain('secret42');
    await call('hideDraftsOnRestart');
    await page.reload();
    await expect(page.getByRole('alert').filter({ hasText: 'A data masking change hid some drafts.' })).toBeVisible();
    await expect(editor).not.toContainText('secret42');
    const safety = await openSafety();
    await safety.getByRole('button', { name: choice }).click();
    await expect(safety.getByRole('region', { name: 'Hidden SQL' })).toHaveCount(0);
    await safety.getByRole('button', { name: 'Close', exact: true }).last().click();
    const restored = page.getByRole('tab').filter({ has: page.getByLabel('Restored tab') });
    await expect(restored).toHaveCount(choice === 'Show hidden SQL' ? 1 : 0);
    if (choice === 'Show hidden SQL') {
      await restored.click();
      await expect(editor).toContainText('secret42');
    }
  }
});

test('pins a result across runs, compares the loaded rows and unpins', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const run = page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ });
  await run.click();
  await page.getByRole('button', { name: 'Pin result' }).click();
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT * FROM changed_orders');
  await run.click();
  await expect(page.getByRole('gridcell', { name: 'New city' })).toBeVisible();
  await page.getByRole('button', { name: 'Compare', exact: true }).click();
  for (const label of ['1 Added', '1 Removed', '1 Changed']) await expect(page.getByText(label, { exact: true })).toBeVisible();
  const pinned = page.getByRole('button', { name: /^Pinned/ });
  await pinned.click();
  await expect(page.getByRole('button', { name: 'Export results' })).toBeDisabled();
  await page.getByRole('button', { name: 'Unpin result' }).click();
  await expect(pinned).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Compare', exact: true })).toHaveCount(0);
});

test('copies the selection and exports visible results in the chosen format', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text: string) => {
      Object.assign(window, { copiedResult: text });
    } } });
  });
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  await expect(grid.getByRole('gridcell', { name: 'Sài Gòn' })).toBeVisible();
  await grid.getByRole('gridcell', { name: 'Sài Gòn' }).click();
  await page.locator('summary[aria-label="Copy as"]').click();
  await page.getByRole('button', { name: 'JSON', exact: true }).click();
  const clipboard = await page.evaluate(() => (window as unknown as { copiedResult: string }).copiedResult);
  expect(JSON.parse(clipboard)).toEqual([{ customer: 'Sài Gòn' }]);
  await page.getByRole('button', { name: 'Export results' }).click();
  await page.getByRole('combobox', { name: 'Format' }).selectOption('insert');
  const dialog = page.getByRole('dialog', { name: 'Export results' });
  await dialog.getByRole('textbox', { name: 'Destination table' }).fill('order.lines');
  await dialog.getByRole('textbox', { name: 'Destination schema' }).fill('sales');
  await dialog.getByRole('button', { name: 'Choose file…' }).click();
  await expect(page.getByText('2 rows exported')).toBeVisible();
  const saved = await page.evaluate(() => (window as unknown as { __rowquillFixture: {
    textExports: { format: string; text: string }[];
  } }).__rowquillFixture.textExports[0]);
  expect(saved.format).toBe('insert');
  expect(saved.text).toContain('INSERT INTO "sales"."order.lines"');
  expect(saved.text).toContain('Sài Gòn');

  await page.locator('summary[aria-label="Copy as"]').click();
  await page.getByRole('button', { name: 'SQL INSERT', exact: true }).click();
  const copyDialog = page.getByRole('dialog', { name: 'Copy as SQL INSERT' });
  await copyDialog.getByRole('textbox', { name: 'Destination table' }).fill('orders');
  await copyDialog.getByRole('button', { name: 'Copy SQL' }).click();
  await expect(copyDialog).toHaveCount(0);
  const copiedSql = await page.evaluate(() => (window as unknown as { copiedResult: string }).copiedResult);
  expect(copiedSql).toBe(`INSERT INTO "orders" ("customer") VALUES\n('Sài Gòn');\n`);

  await page.getByRole('button', { name: 'Export results' }).click();
  await dialog.getByRole('combobox', { name: 'Format' }).selectOption('markdown');
  await dialog.getByRole('button', { name: 'Choose file…' }).click();
  await expect(dialog).toHaveCount(0);
  const markdown = await page.evaluate(() => (window as unknown as { __rowquillFixture: {
    textExports: { format: string; text: string }[];
  } }).__rowquillFixture.textExports.at(-1));
  expect(markdown?.format).toBe('markdown');
  expect(markdown?.text).toContain('| n | customer |\n| --- | --- |');
  expect(markdown?.text).toContain('Sài Gòn');
});

test('large results stay virtualized and export exactly the visible rows and columns', async ({ page }) => {
  await mountFixture(page, { large: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  await expect(grid).toBeVisible();
  await expect(grid.getByRole('gridcell', { name: '9223372036854775807' })).toBeVisible();
  await expect(page.getByText('10,000 shown · 10,000 loaded · Truncated')).toBeVisible();
  expect(await grid.getByRole('row').count()).toBeLessThan(100);
  await grid.press('Control+End');
  await expect(grid.getByRole('rowheader', { name: '10000', exact: true })).toBeVisible();
  await page.getByRole('textbox', { name: 'Filter loaded rows' }).fill('Sài Gòn');
  await expect(page.getByText('1 shown · 10,000 loaded · Truncated')).toBeVisible();
  await page.getByRole('button', { name: 'Visible columns' }).click();
  await page.getByRole('checkbox', { name: 'customer 2', exact: true }).uncheck();
  // Filtering uses the currently visible columns. Clearing it returns the original snapshot.
  await page.getByRole('textbox', { name: 'Filter loaded rows' }).fill('9223372036854775807');
  await expect(page.getByText('1 shown · 10,000 loaded · Truncated')).toBeVisible();
  await page.getByRole('button', { name: 'Export results' }).click();
  await expect(page.getByRole('dialog', { name: 'Export results' })).toContainText('1 row shown · 11 columns');
  await page.getByRole('button', { name: 'Choose file…' }).click();
  await expect(page.getByText('1 row exported')).toBeVisible();
  type Spec = { rowIds: number[]; columnIds: number[]; utf8Bom: boolean };
  const exported = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { exports: Spec[] } }).__rowquillFixture.exports);
  const [spec] = await exported();
  expect(spec.utf8Bom).toBe(false);
  await page.getByRole('button', { name: 'Export results' }).click();
  await page.getByRole('checkbox', { name: 'Add a UTF-8 byte order mark for Excel' }).check();
  await page.getByRole('button', { name: 'Choose file…' }).click();
  await expect.poll(async () => (await exported()).map(item => item.utf8Bom)).toEqual([false, true]);
  expect(spec.rowIds).toEqual([0]);
  expect(spec.columnIds).toHaveLength(11);
  expect(spec.columnIds).not.toContain(1);
});

test('the grid stays in place when the query finishes', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  const progress = page.getByRole('status').filter({ hasText: 'Running query' });
  await expect(progress).toBeVisible();
  const header = page.getByRole('grid', { name: 'Query result grid' }).getByRole('columnheader', { name: 'n', exact: true });
  const before = await header.boundingBox();
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { finishQuery(status: string): void } }).__rowquillFixture.finishQuery('succeeded'));
  await expect(progress).toHaveCount(0);
  expect(await header.boundingBox()).toEqual(before);
});

for (const locale of ['en-US', 'vi-VN']) test(`the results bar keeps its height beside a pinned result in the smallest window (${locale})`, async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await mountFixture(page, { multipleResults: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  if (locale === 'vi-VN') {
    await page.locator('summary[aria-label="Settings"]').click();
    await page.getByRole('combobox', { name: 'Interface language' }).selectOption(locale);
    await page.keyboard.press('Escape');
  }
  const run = page.locator('.runbar .primary-button');
  await run.click();
  await expect(page.getByText('25 ms')).toBeVisible();
  await page.getByRole('button', { name: /^(Pin result|Ghim kết quả)$/ }).click();
  await page.evaluate(() => {
    const states = new Set<string>();
    Object.assign(window, { states });
    const sample = () => {
      const bar = document.querySelector('.results-bar')!;
      states.add(`${!!document.querySelector('.query-progress')} ${bar.getBoundingClientRect().height} ${document.querySelector('.result-grid')?.getBoundingClientRect().top}`);
      requestAnimationFrame(sample);
    };
    sample();
    (window as unknown as { __rowquillFixture: { holdNextResult(): void } }).__rowquillFixture.holdNextResult();
  });
  await run.click();
  await expect(page.locator('.query-progress')).toBeVisible();
  await expect.poll(() => page.evaluate(() => [...(window as unknown as { states: Set<string> }).states]
    .some(state => state.startsWith('true') && !state.endsWith('undefined')))).toBe(true);
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { releaseResult(): void } }).__rowquillFixture.releaseResult());
  await expect(page.getByText('25 ms')).toBeVisible();
  const states = await page.evaluate(() => [...(window as unknown as { states: Set<string> }).states]);
  const shown = states.map(state => state.split(' ')).filter(([, , top]) => top !== 'undefined');
  expect(shown.map(([progress]) => progress)).toContain('true');
  expect(new Set(shown.map(([, height, top]) => `${height} ${top}`)).size, states.join('; ')).toBe(1);
});

test('keeps comparing with the pinned result after every run', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const run = page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ });
  await run.click();
  await page.getByRole('button', { name: 'Pin result' }).click();
  const compare = page.getByRole('button', { name: 'Compare', exact: true });
  await compare.click();
  await expect(page.getByText('2 Equal', { exact: true })).toBeVisible();
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT * FROM changed_orders');
  await run.click();
  await expect(page.getByText('1 Changed', { exact: true })).toBeVisible();
  await expect(compare).toHaveAttribute('aria-pressed', 'true');
  // Choosing another view is remembered too.
  await page.getByRole('button', { name: 'Results', exact: true }).click();
  await run.click();
  await expect(page.getByRole('gridcell', { name: 'New city' })).toBeVisible();
  await expect(compare).toHaveAttribute('aria-pressed', 'false');
});

test('keeps rows interactive and only animates the first 12 rows of each result set', async ({ page }) => {
  await page.addInitScript(() => {
    const native = Element.prototype.animate;
    const animatedRows: string[] = [];
    Object.assign(window, { animatedRows });
    Element.prototype.animate = function (keyframes, options) {
      const animation = native.call(this, keyframes, options);
      if (this.matches('.row-ink')) {
        animatedRows.push(this.parentElement!.dataset.sourceRow!);
        animation.pause();
        animation.currentTime = 0;
      }
      return animation;
    };
  });
  await mountFixture(page, { multipleResults: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  const cell = grid.getByRole('gridcell', { name: 'Customer 1' }).first();
  await expect(cell).toBeVisible();
  await expect(cell.locator('..')).toHaveCSS('clip-path', 'none');
  await expect(cell.locator('..').locator('.row-ink')).toHaveCSS('pointer-events', 'none');
  const box = (await cell.boundingBox())!;
  await page.mouse.click(box.x + box.width - 5, box.y + box.height - 1);
  await expect(grid).toHaveAttribute('aria-activedescendant', (await cell.getAttribute('id'))!);
  await grid.press('ArrowLeft');
  await expect(grid).toHaveAttribute('aria-activedescendant', (await grid.getByRole('gridcell', { name: '1', exact: true }).getAttribute('id'))!);
  await page.waitForFunction(() => performance.getEntriesByName('rowquill.firstRowReadable').length > 0);
  const readAnimations = () => page.evaluate(() => (window as unknown as { animatedRows: string[] }).animatedRows);
  const firstTwelve = Array.from({ length: 12 }, (_, i) => String(i));
  await expect.poll(readAnimations).toEqual(firstTwelve);
  const picker = page.getByRole('combobox', { name: 'Statement result' });
  await picker.selectOption('1');
  await expect(grid.getByRole('gridcell', { name: 'Customer 2' }).first()).toBeVisible();
  await expect.poll(readAnimations).toEqual([...firstTwelve, ...firstTwelve]);
  const activeInk = () => page.evaluate(() => document.getAnimations().filter(a =>
    a.effect instanceof KeyframeEffect && a.effect.target?.classList.contains('row-ink')).length);
  expect(await activeInk()).toBeGreaterThan(0);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect.poll(activeInk).toBe(0);
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await picker.selectOption('0');
  await page.getByRole('button', { name: 'Messages' }).click();
  await page.getByRole('button', { name: 'Results', exact: true }).click();
  await grid.press('Control+End');
  const filter = page.getByRole('textbox', { name: 'Filter loaded rows' });
  await filter.fill('no match');
  await expect(grid.getByText('No loaded rows match this filter.')).toBeVisible();
  await filter.clear();
  await expect(grid.getByRole('columnheader', { name: 'n', exact: true })).toBeVisible();
  await grid.getByRole('columnheader', { name: 'n', exact: true }).click();
  expect(await readAnimations()).toHaveLength(24);
});
