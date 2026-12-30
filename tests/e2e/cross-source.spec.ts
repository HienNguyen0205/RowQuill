import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

async function selectSources(page: Page) {
  await mountFixture(page, { crossSource: true });
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Alt+j');
  const panel = page.getByRole('dialog', { name: 'Cross-source query' });
  await expect(panel.getByRole('combobox', { name: 'Left source · Connection' })).toBeFocused();
  await panel.getByRole('combobox', { name: 'Left source · Table' }).selectOption('orders');
  await panel.getByRole('combobox', { name: 'Left source · Key column' }).selectOption('customer');
  await panel.getByRole('combobox', { name: 'Right source · Table' }).selectOption('orders');
  await panel.getByRole('combobox', { name: 'Right source · Key column' }).selectOption('customer');
  return panel;
}

test('previews two sources, joins from the keyboard and exports visible columns', async ({ page }) => {
  const panel = await selectSources(page);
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
  await panel.getByRole('button', { name: 'Export results' }).press('Enter');
  await page.keyboard.press('Escape');
  await expect(panel).toBeVisible();
  await expect(panel.getByRole('dialog', { name: 'Export results' })).toHaveCount(0);
  await panel.getByRole('button', { name: 'Export results' }).press('Enter');
  await panel.getByRole('button', { name: 'Choose file…' }).press('Enter');
  await expect.poll(() => page.evaluate(() => {
    const fixture = (window as unknown as { __rowquillFixture: { exports: { columnIds: number[] }[] } }).__rowquillFixture;
    return fixture.exports.at(-1)?.columnIds;
  })).toEqual([1]);
});

test('returns keyboard focus to preview when a saved source is retargeted', async ({ page }) => {
  const panel = await selectSources(page);
  const preview = panel.getByRole('button', { name: 'Preview sources' });
  const run = panel.getByRole('button', { name: 'Run join' });
  await preview.press('Enter');
  await expect(panel.getByText('/fixtures/orders.sqlite')).toBeVisible();
  await expect(run).toBeFocused();
  await page.evaluate(() => {
    (window as unknown as { __rowquillFixture: { retargetJoin(): void } }).__rowquillFixture.retargetJoin();
  });
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect(panel.getByRole('alert')).toContainText('Preview the sources again.');
  await expect(run).toBeDisabled();
  await expect(panel.getByText('/fixtures/orders.sqlite')).toHaveCount(0);
  await expect(preview).toBeFocused();
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect(panel.getByText('/fixtures/replacement.sqlite')).toBeVisible();
  await expect(run).toBeFocused();
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect(panel.getByRole('grid', { name: 'Query result grid' })).toBeVisible();
});
