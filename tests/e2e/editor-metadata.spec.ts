import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

async function consoleEditor(page: Page, text: string, extraLocal = false) {
  await mountFixture(page, { extraLocal });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText(text);
  return editor;
}

interface Fixture {
  holdJoin(): void;
  releaseJoin(): void;
  revokeMetadata(): void;
  invocations: string[];
  queryRequests: unknown[];
}
declare global { interface Window { __rowquillFixture: Fixture } }

test('E01 offers both constraints, inserts a composite ON in one undo step, and leaves the draft unrun', async ({ page }) => {
  const draft = "SELECT '💡' FROM orders o JOIN customers c";
  const editor = await consoleEditor(page, draft);
  await page.keyboard.type(' ');
  const options = page.locator('.suggest-widget.visible');
  await expect(options).toContainText('billing_fk · o → c');
  await expect(options).toContainText('shipping_fk · o → c');
  const panel = page.getByRole('region', { name: 'SQL editor' });
  await expect(panel.locator('.view-lines')).not.toContainText(' AND ');
  await options.getByText('shipping_fk · o → c', { exact: true }).click();
  await expect(panel).toContainText('ON "c"."id" = "o"."shipping_id" AND "c"."region" = "o"."region"');
  await editor.press('ControlOrMeta+z');
  await expect(panel).not.toContainText('shipping_id');
  await expect(panel).toContainText(draft);
  expect(await page.evaluate(() => window.__rowquillFixture.queryRequests)).toEqual([]);
});

test('E01 drops completion from the previous profile', async ({ page }) => {
  await consoleEditor(page, 'SELECT * FROM orders o JOIN customers c', true);
  await page.evaluate(() => window.__rowquillFixture.holdJoin());
  await page.keyboard.type(' ');
  await expect.poll(() => page.evaluate(() => window.__rowquillFixture.invocations.includes('complete_sql'))).toBe(true);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Second Local / postgres' });
  await page.evaluate(() => window.__rowquillFixture.releaseJoin());
  await expect(page.locator('.suggest-widget.visible')).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'SQL editor' })).not.toContainText('shipping_id');
});

test('E07 looks up each alias and displays comments as plain text with refreshed permissions', async ({ page }) => {
  const editor = await consoleEditor(page, 'SELECT o.id, c.id FROM orders o JOIN customers c ON c.id = o.id');
  const hover = page.locator('.monaco-hover');
  const show = async (steps: number) => {
    await editor.press('Home');
    for (let i = 0; i < steps; i++) await page.keyboard.press('ArrowRight');
    await editor.press('ControlOrMeta+k');
    await editor.press('ControlOrMeta+i');
  };
  await show(10);
  await expect(hover).toContainText('public.orders.id');
  await expect(hover).toContainText('Type: bigint');
  await expect(hover).toContainText('<img src="x"');
  await expect(hover.locator('img')).toHaveCount(0);
  await editor.press('Escape');
  await show(16);
  await expect(hover).toContainText('public.customers.id');
  await expect(hover).toContainText('Type: text');
  await editor.press('Escape');
  await page.evaluate(() => window.__rowquillFixture.revokeMetadata());
  await show(16);
  await expect(hover).toContainText('Metadata is unavailable');
  await expect(hover).not.toContainText('Type: text');
  expect(await page.evaluate(() => document.body.dataset.hoverExecuted)).toBeUndefined();
});
