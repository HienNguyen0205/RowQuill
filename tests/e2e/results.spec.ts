import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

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
  await page.getByRole('button', { name: 'Export CSV' }).click();
  await expect(page.getByRole('dialog', { name: 'Export CSV' })).toContainText('1 row shown · 11 columns');
  await page.getByRole('button', { name: 'Choose file…' }).click();
  await expect(page.getByText('1 row exported')).toBeVisible();
  const spec = await page.evaluate(() => (window as unknown as { __rowquillFixture: { exports: { rowIds: number[]; columnIds: number[] }[] } }).__rowquillFixture.exports[0]);
  expect(spec.rowIds).toEqual([0]);
  expect(spec.columnIds).toHaveLength(11);
  expect(spec.columnIds).not.toContain(1);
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
