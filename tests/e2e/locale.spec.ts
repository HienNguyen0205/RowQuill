import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('vietnamese_palette_matches_and_preserves_ime', async ({ page }) => {
  await mountFixture(page);
  await page.locator('summary[aria-label="Settings"]').click();
  await page.getByRole('combobox', { name: 'Interface language' }).selectOption('vi-VN');
  await page.keyboard.press('Escape');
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

test('vietnamese_panels_are_translated', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Shift+F10');
  await page.getByRole('button', { name: 'Open data preview' }).press('Enter');
  await expect(page.getByRole('gridcell', { name: 'Sài Gòn' })).toBeVisible();
  await page.locator('summary[aria-label="Settings"]').click();
  await page.getByRole('combobox', { name: 'Interface language' }).selectOption('vi-VN');
  await page.keyboard.press('Escape');

  await expect(page.getByRole('tree', { name: 'Đối tượng cơ sở dữ liệu' })).toBeVisible();
  await page.getByRole('textbox', { name: 'Lọc cây đang mở' }).fill('missing');
  await expect(page.getByText('Không có mục nào khớp trong cây đang mở.')).toBeVisible();
  await page.getByRole('textbox', { name: 'Lọc cây đang mở' }).clear();
  await expect(page.getByRole('button', { name: 'Đóng Console 1' })).toBeVisible();

  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Shift+h' : 'Control+Alt+h');
  const history = page.getByRole('dialog', { name: 'Lịch sử truy vấn' });
  await expect(history.getByRole('textbox', { name: 'Tìm trong lịch sử' })).toBeVisible();
  await expect(history).toContainText('Câu lệnh có nhắc đến mật khẩu không được lưu. Giữ lại 5.000 câu lệnh mới nhất.');
  await history.getByRole('button', { name: 'Đóng lịch sử' }).click();

  await page.keyboard.press('ControlOrMeta+Shift+p');
  await page.getByRole('dialog', { name: 'Bảng lệnh' }).getByRole('button', { name: /Đoạn SQL mẫu và dấu trang/ }).click();
  const snippets = page.getByRole('dialog', { name: 'Đoạn SQL mẫu và dấu trang' });
  await expect(snippets.getByRole('textbox', { name: 'Tên đoạn SQL mẫu' })).toBeVisible();
  await page.keyboard.press('Escape');

  await page.getByRole('gridcell', { name: 'Sài Gòn' }).click();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('complementary', { name: 'Xem ô dữ liệu' }).getByRole('button', { name: 'Sao chép giá trị ô' })).toBeVisible();
});
