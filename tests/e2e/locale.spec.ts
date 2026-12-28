import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('vietnamese_palette_matches_and_preserves_ime', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Interface language' }).selectOption('vi-VN');
  await expect(page.locator('html')).toHaveAttribute('lang', 'vi-VN');
  await page.keyboard.press('ControlOrMeta+Shift+p');
  const palette = page.getByRole('dialog', { name: 'Bảng lệnh' });
  const search = palette.getByRole('textbox', { name: 'Tìm lệnh' });
  await search.fill('chay toan bo');
  await expect(palette.getByRole('button', { name: /Chạy toàn bộ tập lệnh/ })).toBeVisible();
  await search.evaluate(element => element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true })));
  await expect(palette).toBeVisible();
  await page.keyboard.press('Escape');
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.productivity'))).toContain('vi-VN');
});
