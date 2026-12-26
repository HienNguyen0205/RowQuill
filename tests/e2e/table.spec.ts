import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('opens table data and reviews a staged cell edit using the keyboard', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  const grid = page.getByRole('grid', { name: 'Table data grid' });
  await expect(grid.getByRole('gridcell', { name: 'Sài Gòn' })).toBeVisible();
  await grid.press('ArrowRight');
  await grid.press('F2');
  await page.getByRole('textbox', { name: 'Value', exact: true }).fill('Hà Nội');
  await page.getByRole('button', { name: 'Stage change' }).press('Enter');
  await page.getByRole('button', { name: 'Review 1 change' }).press('Enter');
  const diff = page.getByRole('dialog', { name: 'Review table changes' });
  await expect(diff.getByText('Sài Gòn')).toBeVisible();
  await expect(diff.getByText('Hà Nội')).toBeVisible();
  await diff.getByRole('button', { name: 'Apply transaction' }).press('Enter');
  await expect(diff).toBeHidden();
  await expect(grid.getByRole('gridcell', { name: 'Hà Nội' })).toBeVisible();
});
