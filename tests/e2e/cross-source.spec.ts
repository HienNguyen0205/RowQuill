import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('previews two sources, joins from the keyboard and exports visible columns', async ({ page }) => {
  await mountFixture(page, { crossSource: true });
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Alt+j');
  const panel = page.getByRole('dialog', { name: 'Cross-source query' });
  await expect(panel.getByRole('combobox', { name: 'Left source · Connection' })).toBeFocused();
  await panel.getByRole('combobox', { name: 'Left source · Table' }).selectOption('orders');
  await panel.getByRole('combobox', { name: 'Left source · Key column' }).selectOption('customer');
  await panel.getByRole('combobox', { name: 'Right source · Table' }).selectOption('orders');
  await panel.getByRole('combobox', { name: 'Right source · Key column' }).selectOption('customer');
  const preview = panel.getByRole('button', { name: 'Preview sources' });
  await preview.press('Enter');
  await expect(panel.getByText('3 rows available', { exact: true })).toBeVisible();
  await expect(panel.getByText('2 rows available', { exact: true })).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Enter');
  const grid = panel.getByRole('grid', { name: 'Query result grid' });
  await expect(grid.getByRole('gridcell', { name: 'Sài Gòn', exact: true })).toHaveCount(2);
  await grid.press('ArrowRight');
  await expect(grid).toHaveAttribute('aria-activedescendant', /-0-1$/);
  await panel.getByRole('button', { name: 'Visible columns' }).press('Enter');
  await panel.getByRole('checkbox', { name: 'Left · customer 1' }).press('Space');
  await panel.getByRole('button', { name: 'Export CSV' }).press('Enter');
  await page.keyboard.press('Escape');
  await expect(panel).toBeVisible();
  await expect(panel.getByRole('dialog', { name: 'Export CSV' })).toHaveCount(0);
  await panel.getByRole('button', { name: 'Export CSV' }).press('Enter');
  await panel.getByRole('button', { name: 'Choose file…' }).press('Enter');
  await expect.poll(() => page.evaluate(() => {
    const fixture = (window as unknown as { __rowquillFixture: { exports: { columnIds: number[] }[] } }).__rowquillFixture;
    return fixture.exports.at(-1)?.columnIds;
  })).toEqual([1]);
});
