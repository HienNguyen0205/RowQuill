import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('restores draft, pane size and theme after a reload', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 42 -- restored draft');
  await page.getByRole('button', { name: 'Toggle light / dark theme' }).click();
  const splitter = page.getByRole('separator', { name: 'Connections width' });
  await splitter.press('ArrowRight');
  await expect(splitter).toHaveAttribute('aria-valuenow', '272');
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.workspace'))).toContain('SELECT 42 -- restored draft');
  await page.reload();
  await expect(page.getByRole('tab', { name: /Console 1/ })).toBeVisible();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('restored draft');
  await expect(splitter).toHaveAttribute('aria-valuenow', '272');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await expect(page.getByText(/No active session/)).toBeVisible();
});
