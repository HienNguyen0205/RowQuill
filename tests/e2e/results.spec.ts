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
