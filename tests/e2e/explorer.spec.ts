import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

async function openLargeSchema(page: Page) {
  await mountFixture(page, { tableCount: 1000 });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await expect(page.getByRole('treeitem', { name: 'table_1', exact: true })).toBeVisible();
}

test('draws only the visible part of a large schema and keeps the keyboard working', async ({ page }) => {
  await openLargeSchema(page);
  const items = page.getByRole('treeitem');
  expect(await items.count()).toBeLessThan(100);
  await page.getByRole('treeitem', { name: 'public' }).press('End');
  const last = page.getByRole('treeitem', { name: 'table_1000', exact: true });
  await expect(last).toBeFocused();
  await expect(last).toBeInViewport();
  await expect(last).toHaveAttribute('aria-posinset', '1000');
  await expect(last).toHaveAttribute('aria-setsize', '1000');
  await page.keyboard.press('ArrowUp');
  await expect(page.getByRole('treeitem', { name: 'table_999', exact: true })).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  const schema = page.getByRole('treeitem', { name: 'public' });
  await expect(schema).toBeFocused();
  await expect(schema).toBeInViewport();
  const heading = (await page.locator('.explorer-heading').boundingBox())!;
  expect((await schema.boundingBox())!.y).toBeGreaterThanOrEqual(heading.y + heading.height);
});

test('keeps the focused explorer row when the tree scrolls away from it', async ({ page }) => {
  await openLargeSchema(page);
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  const first = page.getByRole('treeitem', { name: 'table_1', exact: true });
  await expect(first).toBeFocused();
  await page.locator('.explorer-panel').evaluate(panel => { panel.scrollTop = 15000; });
  await expect(page.getByRole('treeitem', { name: 'table_520', exact: true })).toBeVisible();
  await expect(first).toBeFocused();
  await page.keyboard.press('ArrowDown');
  const second = page.getByRole('treeitem', { name: 'table_2', exact: true });
  await expect(second).toBeFocused();
  await expect(second).toBeInViewport();
});

test('opens the menu of a row deep in a large schema', async ({ page }) => {
  await openLargeSchema(page);
  await page.getByRole('treeitem', { name: 'public' }).press('End');
  const last = page.getByRole('treeitem', { name: 'table_1000', exact: true });
  await last.press('Shift+F10');
  await page.getByRole('button', { name: 'Open data preview' }).press('Enter');
  await expect(page.getByRole('tab', { name: /table_1000/ })).toBeVisible();
});
