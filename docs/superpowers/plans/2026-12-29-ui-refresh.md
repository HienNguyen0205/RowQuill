# Làm mới giao diện "Dòng mực" Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Đưa hướng "Dòng mực" và logo "Lông hàng" vào Rowquill, gồm màu, chuyển động và các cải tiến cách dùng trong spec.

**Architecture:** Màu và chuyển động nằm trong CSS, điều khiển bằng biến và thuộc tính `data-*`. Chỉ hiệu ứng hàng kết quả dùng Web Animations API, vì nó phải chạy đúng một lần trong grid ảo hóa. Ba component nhỏ được thêm: `Menu`, `InkLine`, `Welcome`.

**Tech Stack:** React 19, TypeScript 7, CSS, Monaco, Tauri 2, vitest, Playwright. Không thêm dependency.

**Spec:** `docs/superpowers/specs/2026-12-29-ui-refresh-design.md`

## Global Constraints

- Không thêm dependency. Không đổi CSP.
- Giữ A10 (p95 trên 20 lần chạy bản release Windows). Mở app ≤ 2.500 ms, hàng đầu tiên ≤ 300 ms, khung cuộn ≤ 25 ms. Báo thêm `firstRowReadable` riêng theo mục 9 của spec.
- Tương phản chữ thường tối thiểu 4,5:1 sau khi áp dụng CSS ở cả hai nền. Trạng thái có chữ hoặc ký hiệu đi kèm màu. Giảm chuyển động tắt cả CSS và Web Animations API, kể cả khi đổi tùy chọn giữa chừng.
- Đường cong chung `--ease: cubic-bezier(.2,.8,.2,1)`.
- Hộp thoại không dùng `scale` khi mở.
- Chuỗi giao diện mới đi qua `t()` hoặc `strings`, có bản dịch trong `src/app/locales/vi-VN.ts`.
- Phím tắt, `id` lệnh và tên lệnh hiện có giữ nguyên.
- Cửa sổ 1024 × 700 vẫn dùng được với tiếng Anh và tiếng Việt.
- Làm trên nhánh `ui-refresh`, không commit vào `main`. Commit message không có dòng `Co-Authored-By`.
- Chỉ `git add` đúng các file của task, vì cây làm việc có thể có thay đổi của người dùng.

## Chạy kiểm thử trên máy này

- **Đơn vị:** chạy trong PowerShell tại `D:\Source\rowquill` với chữ `D` viết hoa. Từ Git Bash, vitest báo "failed to find the current suite".
- **`E2E`** là viết tắt của `$env:ROWQUILL_BROWSER_CHANNEL='msedge'; npx playwright test`.
- **Mốc nền tại `95d651f`:** 24/24 test đơn vị đạt, `tsc` đạt, e2e đạt 35/36. Test `operations.spec.ts:4` hỏng một lần khi chạy song song và đạt cả ba lần khi chạy riêng. Nếu nó hỏng, chạy riêng lại trước khi kết luận.
- Trước mỗi commit: `npm run check`.

## Ghi nhận triển khai

Nhánh `ui-refresh` triển khai các Task 1–10. [Checklist release](../../release/v1-checklist.md) ghi kết quả kiểm thử và các mục xác minh bản đóng gói còn mở. Các thay đổi giao diện dùng chung Shell, CSS và fixture nên được ghi trong cùng commit triển khai.

Vạch tab dùng CSS anchor để định vị và nội suy vị trí của vạch khi đổi tab. Chuyển theme cập nhật màu tức thì. Hai theme giữ màu từ khóa SQL và điều chỉnh màu comment để bảo đảm tương phản khi chọn văn bản.

## Review Focus

1. Timeout có thể trả `cancelled` kèm lỗi. Phiên sau một lần hủy chủ động cũng có thể đóng. Chỉ trường hợp đầu báo lỗi → Task 5.
2. Phiên mất khi không truy vấn vẫn phải đổi nét. Explain và transaction không được làm sóng chạy → Task 5.
3. Phím tắt Run vẫn đủ tương phản khi rê chuột. WebView hiểu `anchor-name` nhưng thiếu hàm định vị vẫn có vạch tab → Task 4.
4. Script trả nhiều tập, mỗi tập nhận một hàng rồi nhiều đợt. Ô bên phải dùng được ngay, không lặp vệt khi quay lại → Task 7.
5. Commit thành công rồi tải lại lỗi, đổi khóa chính hoặc bật giảm chuyển động. Xác nhận số thay đổi đúng và không đánh dấu nhầm ô → Task 8.

## Bảng đối chiếu

| Task | Mục trong spec |
|---|---|
| 1 Logo | 5.1, chuyển động 8, U1 |
| 2 Màu và chuyển động nền | 5.2, chuyển động 5, U5 |
| 3 Menu và thanh trên | 7.1, U6 |
| 4 Màu môi trường, nút hủy, vạch tab | 5.3, 7.2, chuyển động 4, U2, U10 |
| 5 Dòng mực | chuyển động 1 và 3, U3, U5 |
| 6 Bảng lệnh và đổi ngôn ngữ | 7.3, U5, U6 |
| 7 Hàng kết quả | chuyển động 2, U4, U5, U8 |
| 8 Ô đã lưu | chuyển động 7, U5, U7 |
| 9 Explorer | chuyển động 6 |
| 10 Trạng thái chờ và trống | 7.4 |
| 11 Nghiệm thu | U9 (toàn bộ kiểm thử), U1 và U8 (release), kiểm tra lại U2–U7 và U10 |

Thứ tự bắt buộc: 1 → 2 → 3 → 4 → 5. Task 6 cần menu của Task 3. Task 7–10 cần Task 2. Làm lần lượt Task 7 và 8 vì cùng sửa `ResultGrid.tsx`. Task 11 làm cuối.

---

### Task 1: Logo và bộ icon

**Files:**
- Create: `src/app/logo.svg`
- Modify: `src/app/Shell.tsx`, `src/app/theme.css` (`.brand-mark`), `src-tauri/icons/{icon.ico,icon.icns,128x128.png,128x128@2x.png}`
- Test: `src/app/Shell.test.tsx`

**Interfaces:**
- Produces: `src/app/logo.svg`, import mặc định cho ra URL ảnh.

- [ ] **Step 1: Viết test** `shows the Rowquill logo as decoration` trong `Shell.test.tsx`:

```tsx
it('shows the Rowquill logo as decoration', () => {
  const { container } = render(<WorkspaceShell activeTabId="one" actions={new ActionRegistry()} explorer={null} editor={null} results={null} />);
  const logo = container.querySelector('.brand img');
  expect(logo?.getAttribute('src')).toContain('svg');
  expect(logo?.getAttribute('alt')).toBe('');
});
```

- [ ] **Step 2: Chạy** `npx vitest run src/app/Shell.test.tsx`. Kỳ vọng: test mới FAIL.

- [ ] **Step 3: Tạo `src/app/logo.svg`** đúng nội dung sau. Bản này đã thử với `tauri icon` và hiển thị đúng ở 16–48 px:

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="1024" height="1024">
  <style>
    .r { transform-origin: 12px 0; animation: write 260ms cubic-bezier(.2,.8,.2,1) backwards }
    .r:nth-child(1) { animation-delay: 280ms } .r:nth-child(2) { animation-delay: 210ms }
    .r:nth-child(3) { animation-delay: 140ms } .r:nth-child(4) { animation-delay: 70ms }
    @keyframes write { from { transform: scaleX(0) } }
    @media (prefers-reduced-motion: reduce) { .r { animation: none } }
  </style>
  <defs>
    <clipPath id="leaf"><path d="M17 47C11 26 27 9 54 8c1 24-10 42-37 39z"/></clipPath>
    <mask id="spine"><rect width="64" height="64" fill="#fff"/><path d="M14 52L43 20" stroke="#000" stroke-width="3.4"/></mask>
  </defs>
  <rect width="64" height="64" rx="14" fill="#5ee0ca"/>
  <g clip-path="url(#leaf)"><g mask="url(#spine)" fill="#07211d">
    <rect class="r" x="8" y="8" width="50" height="7.5"/>
    <rect class="r" x="8" y="18.5" width="50" height="7.5"/>
    <rect class="r" x="8" y="29" width="50" height="7.5"/>
    <rect class="r" x="8" y="39.5" width="50" height="7.5"/>
  </g></g>
  <path d="M10 56L19 46" stroke="#07211d" stroke-width="4.6" stroke-linecap="round"/>
</svg>
```

- [ ] **Step 4: Dùng logo trong `Shell.tsx`.** Thay `<span className="brand-mark"><Feather/></span>` bằng `<img className="brand-mark" src={logo} alt="" width={28} height={28} />`. Bỏ nền, màu và bo góc khỏi `.brand-mark`, vì SVG đã có.

- [ ] **Step 5: Tạo icon** ra thư mục tạm, rồi chép đúng bốn file. Lệnh `tauri icon` còn sinh icon Android và iOS mà repo không dùng:

```powershell
$out = Join-Path $env:TEMP 'rowquill-icons'
npx tauri icon src/app/logo.svg -o $out
'icon.ico','icon.icns','128x128.png','128x128@2x.png' | ForEach-Object { Copy-Item -LiteralPath (Join-Path $out $_) -Destination src-tauri/icons }
```

- [ ] **Step 6: Kiểm tra** `git status --short src-tauri/icons` chỉ có đúng bốn file đổi. Mở `icon.ico`: có đủ 16, 24, 32, 48, 64 và 256 px.

- [ ] **Step 7: Chạy** `npm run check` và `npm run build`. Kỳ vọng: PASS.

- [ ] **Step 8: Commit** `Add the Rowquill row-feather logo and app icons`

---

### Task 2: Màu, bo góc và chuyển động nền

**Files:**
- Modify: `src/app/theme.css`, `src/features/editor/SqlEditor.tsx:15-25`, `index.html` (`theme-color`), `docs/superpowers/specs/2026-12-26-rowquill-product-spec.md` (bảng "Hệ thiết kế")
- Create: `tests/e2e/appearance.spec.ts`

**Interfaces:**
- Produces: biến CSS `--info`, `--ink`, `--on-ink`, `--ease`, `--radius`; keyframes `rise` và `fade`.

- [ ] **Step 1: Viết e2e** trong `appearance.spec.ts`:

```ts
import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('stops every animation when the system asks for reduced motion', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  await expect(page.getByText('Waiting for rows…')).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Shift+p');
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeVisible();
  expect(await page.evaluate(() => document.getAnimations().filter(item => item.playState === 'running').length)).toBe(0);
});

test('opens dialogs with a short entrance', async ({ page }) => {
  await mountFixture(page);
  await page.keyboard.press('ControlOrMeta+Shift+p');
  const palette = page.getByRole('dialog', { name: 'Command palette' });
  await expect(palette).toHaveCSS('animation-name', 'rise');
  await expect(palette).toHaveCSS('animation-duration', '0.17s');
});
```

- [ ] **Step 2: Chạy** `E2E appearance.spec.ts`. Kỳ vọng: test thứ hai FAIL. Test thứ nhất có thể đã đạt; nó giữ quy tắc giảm chuyển động cho các task sau.

- [ ] **Step 3: Đổi biến màu** trong hai khối `:root` theo đúng bảng 5.2 của spec. Thêm vào `:root`:

```css
--ink: var(--accent); --on-ink: var(--on-accent);
--radius: 7px; --ease: cubic-bezier(.2,.8,.2,1);
```

Đặt `.runbar .primary-button kbd { opacity: 1; color: inherit; }`. Thay `filter: brightness(1.1)` khi hover nút chính bằng viền trong `box-shadow: inset 0 0 0 1px currentColor` để giữ cặp màu chữ và nền. Task 4 đo lại sau khi có màu mực từng môi trường.

`.connection-dot.development` dùng `var(--info)`. Nút (`.icon-button`, `.quiet-button`, `.primary-button`), `.sql-tools-menu summary`, các ô nhập và `select` dùng `border-radius: var(--radius)`.

- [ ] **Step 4: Thêm chuyển động nền** vào `theme.css`:

```css
@keyframes rise { from { opacity: 0; transform: translateY(-8px); } }
@keyframes fade { from { opacity: 0; } }
dialog.palette[open], dialog.connection-dialog[open] { animation: rise 170ms var(--ease); }
dialog::backdrop, .modal-backdrop { animation: fade 120ms; }
.sql-tools-menu[open] > .sql-tools-popover, .tree-popup, .grid-columns { animation: rise 110ms var(--ease); }
button:not(.primary-button), summary { transition: background-color 110ms, color 110ms, border-color 110ms; }
```

Thay quy tắc giảm chuyển động của riêng `.spin` bằng quy tắc chung, đặt ở cuối file:

```css
@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after, ::backdrop { animation: none !important; transition: none !important; }
}
```

- [ ] **Step 5: Đổi theme Monaco.** Màu từ khóa giữ nguyên, vì `sql-ide.spec.ts:45` kiểm tra `rgb(127, 207, 234)`.

| Khóa | Tối | Sáng |
|---|---|---|
| `editor.background` | `#0e171b` | `#ffffff` |
| `editor.foreground` | `#e6f0f0` | `#132227` |
| `editor.lineHighlightBackground` | `#16232a` | `#edf3f3` |
| `editor.selectionBackground` | `#1f4a4d` | `#c8ece8` |

- [ ] **Step 6: Cập nhật tài liệu và `index.html`.** `theme-color` là `#0b1216`. Trong product spec, sửa ba dòng "Phong cách", "Theme tối", "Theme sáng" theo giá trị mới và trỏ tới spec này.

- [ ] **Step 7: Chạy** `npm run check` và `E2E`. Kỳ vọng: PASS.

- [ ] **Step 8: Commit** `Refresh theme colors and add shared motion`

---

### Task 3: Menu dùng chung và thanh trên gọn

**Files:**
- Create: `src/app/Menu.tsx`, `src/app/Menu.test.tsx`
- Modify: `src/app/App.tsx:515-526,543-549`, `src/app/Shell.tsx`, `src/app/theme.css`, `src/features/editor/TransactionControls.tsx`, `src/app/strings.ts`, `src/app/locales/vi-VN.ts`, `README.md:56,60`
- Test: `tests/e2e/{locale,workspace,schema-tools,appearance}.spec.ts`

**Interfaces:**
- Produces: `Menu({ label, title, className, children }: { label: ReactNode; title?: string; className?: string; children: ReactNode })`. `title` là `aria-label` của `summary` khi `label` chỉ là biểu tượng.

- [ ] **Step 1: Viết test đơn vị** trong `Menu.test.tsx`:

```tsx
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { Menu } from './Menu';

function open(run = vi.fn()) {
  const view = render(<><Menu label="Tools"><button onClick={run}>Git workspace</button></Menu><p>Outside</p></>);
  const menu = view.container.querySelector('details')!;
  menu.open = true;
  return { menu, run, summary: menu.querySelector('summary')! };
}

it('closes after a command and returns focus to its button', () => {
  const { menu, run, summary } = open();
  fireEvent.click(screen.getByText('Git workspace'));
  expect(run).toHaveBeenCalledOnce();
  expect(menu.open).toBe(false);
  expect(document.activeElement).toBe(summary);
});

it('closes on Escape without running a command', () => {
  const { menu, run, summary } = open();
  fireEvent.keyDown(screen.getByText('Git workspace'), { key: 'Escape' });
  expect(menu.open).toBe(false);
  expect(run).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(summary);
});

it('closes when the pointer goes down elsewhere', () => {
  const { menu } = open();
  fireEvent.pointerDown(screen.getByText('Outside'));
  expect(menu.open).toBe(false);
});
```

- [ ] **Step 2: Chạy** `npx vitest run src/app/Menu.test.tsx`. Kỳ vọng: FAIL vì chưa có `./Menu`.

- [ ] **Step 3: Viết `Menu`** bằng `<details className="sql-tools-menu">` và `.sql-tools-popover`. Nghe `pointerdown` ngoài menu trên `document`. Khi nhấn Escape hoặc chọn lệnh, đóng và trả focus về `summary` trước khi lệnh mở hộp thoại. Không giành lại focus từ hộp thoại hoặc khi bấm ngoài. Giữ menu mở khi dùng `select`, kể cả khi đổi ngôn ngữ. Task 6 sẽ mở menu qua `select.closest('details')`.

- [ ] **Step 4: Chạy lại test.** Kỳ vọng: PASS.

- [ ] **Step 5: Sửa e2e theo vị trí mới.** Mở menu trước, rồi giữ nguyên bước cũ:

| Test | Thêm trước bước cũ |
|---|---|
| `locale.spec.ts:6,26` | `await page.locator('summary[aria-label="Settings"]').click();` |
| `workspace.spec.ts:10` | như trên |
| `schema-tools.spec.ts:6` | `await page.locator('summary[aria-label="Tools"]').click();` |

Thêm vào `appearance.spec.ts`:

```ts
for (const locale of ['en-US', 'vi-VN']) test(`fits the top bar at the minimum window size in ${locale}`, async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await mountFixture(page);
  await page.locator('summary[aria-label="Settings"]').click();
  await page.getByRole('combobox', { name: 'Interface language' }).selectOption(locale);
  await page.keyboard.press('Escape');
  const overflow = await page.locator('.topbar').evaluate(bar => [...bar.children].some(item => item.scrollWidth > item.clientWidth + 1));
  expect(overflow).toBe(false);
});
```

- [ ] **Step 6: Chạy** `E2E locale workspace schema-tools appearance`. Kỳ vọng: các test vừa sửa FAIL.

- [ ] **Step 7: Sắp lại thanh trên** theo spec 7.1.
  - **Công cụ** lấy từ registry theo `id`: `git-workspace`, `server-activity`, `cross-source`, `schema-tools`, `compare-schemas`. Mỗi mục có tên, phím tắt và trạng thái tắt.
  - **Cài đặt** gồm `select` "Interface language", rồi `theme`, `keymap`, `help` lấy từ registry.
  - Xóa các nút lẻ tương ứng, nhãn workspace và khóa `workspace` trong hai file chuỗi.
  - `SQL tools` và `TransactionControls` chuyển sang `Menu`. Xóa các đoạn tự đóng `details`.
  - `.workspace-shell` dùng hàng đầu 46 px. Thanh trạng thái giữ 28 px, vì `Shell.tsx` tính chiều cao kết quả theo số này.
  - Chuỗi mới: `Tools` → `Công cụ`, `Settings` → `Cài đặt`. Xóa `Operations` nếu không còn nơi dùng.

- [ ] **Step 8: Sửa `README.md`.** Dòng 56 dùng "**Tools**" thay "**Operations**". Dòng 60 ghi "Select **Tiếng Việt** in **Settings**…".

- [ ] **Step 9: Chạy** `npm run check` và `E2E`. Kỳ vọng: PASS.

- [ ] **Step 10: Commit** `Group top bar commands into Tools and Settings menus`

---

### Task 4: Màu môi trường, nút hủy và vạch tab

**Files:**
- Modify: `src/app/Shell.tsx`, `src/app/App.tsx` (props của shell, thanh tab, nút hủy), `src/app/theme.css`, `tests/e2e/mvpFixture.ts`
- Test: `tests/e2e/appearance.spec.ts`

**Interfaces:**
- Consumes: `--ink`, `--on-ink`, `--info` (Task 2).
- Produces: prop `environment?: Environment` của `WorkspaceShell`, ghi ra `data-env` trên `.workspace-shell`. Fixture `environment?: Environment` mặc định `'local'` cho "Local PostgreSQL". Khi `extraLocal?: boolean` bật, trả thêm profile "Second Local" có id riêng và `environment: 'local'` để thử đổi tab.

- [ ] **Step 1: Thêm tùy chọn fixture `environment` và `extraLocal`, rồi viết e2e:**

```ts
test('carries the production color to the console and drops it without a connection', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  const shell = page.locator('.workspace-shell');
  const run = page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await expect(shell).toHaveAttribute('data-env', 'production');
  await expect(run).toHaveCSS('background-color', 'rgb(248, 162, 165)');
  await expect(page.locator('.context-label')).toHaveText('Production');
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption('');
  await expect(shell).not.toHaveAttribute('data-env');
  await expect(run).toHaveCSS('background-color', 'rgb(94, 224, 202)');
});

test('moves the tab line to the active tab', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('button', { name: 'New console' }).click();
  await page.getByRole('tab', { name: /Console 1/ }).click();
  const supported = await page.evaluate(() => CSS.supports('anchor-name', '--active-tab')
    && CSS.supports('left', 'anchor(--active-tab left)') && CSS.supports('width', 'anchor-size(--active-tab width)'));
  if (!supported) {
    await expect(page.locator('.tab-ink')).toBeHidden();
    await expect(page.locator('.tab-container.active')).not.toHaveCSS('box-shadow', 'none');
    return;
  }
  const left = (selector: string) => page.locator(selector).evaluate(item => Math.round(item.getBoundingClientRect().left));
  await expect.poll(async () => await left('.tab-ink') - await left('.tab-container.active')).toBe(0);
});

test('labels the cancel button and keeps it in place while a query runs', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const cancel = page.getByRole('button', { name: 'Cancel query' });
  await expect(cancel).toHaveText('Cancel');
  const before = await cancel.boundingBox();
  await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
  await expect(cancel).toBeEnabled();
  expect(await cancel.boundingBox()).toEqual(before);
});
```

Thêm vào `appearance.spec.ts` các kiểm tra sau.

- `keeps Run and its shortcut legible` chạy với `local`, `development`, `staging`, `production` × tối/sáng × thường/hover. Dùng fixture có SQL, chọn kết nối, xác nhận Run enabled. Đổi theme qua Settings. Đọc `getComputedStyle` của Run và `kbd` trên nút. Cả hai phải có `opacity: 1`, `filter: none`, màu chữ đặc và nền nút đặc. Kiểm tra cả opacity và filter của tổ tiên. Trên nền nút thực tế, tính tỷ lệ riêng cho nhãn và phím tắt, kiểm tra `expect(contrast(foreground, background)).toBeGreaterThanOrEqual(4.5)` trước khi làm tròn.
- `tracks environment across tabs` mở hai console dùng hai profile Production và Local trong fixture, chuyển qua lại rồi bỏ chọn kết nối. Kiểm tra nhãn, nền Run, vạch đang thấy và sau Task 5 cả nét SVG. Khi bỏ chọn, nhãn dùng `--muted`, ba vị trí còn lại dùng `--accent`.
- `keeps a static indicator without full anchor support` dùng bản CSS test đã thay điều kiện `@supports` ở Step 4 bằng điều kiện luôn sai, lần lượt cho từng biểu thức. Vạch động bị ẩn, chỉ tab active có viền dưới đúng màu. Test vị trí hiện có chỉ đo `.tab-ink` khi cả ba biểu thức được hỗ trợ. Kiểm tra thêm trên WebView thật ở Task 11.

```ts
// Dùng cho màu rgb đặc của getComputedStyle, sau khi kiểm tra alpha.
function luminance([r, g, b]: number[]) {
  const linear = (n: number) => {
    const c = n / 255;
    return c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4;
  };
  return .2126 * linear(r) + .7152 * linear(g) + .0722 * linear(b);
}
function contrast(a: number[], b: number[]) {
  const x = luminance(a), y = luminance(b);
  return (Math.max(x, y) + .05) / (Math.min(x, y) + .05);
}
```

- [ ] **Step 2: Chạy** `E2E appearance.spec.ts`. Kỳ vọng các test về màu môi trường, fallback và nút hủy FAIL trước khi triển khai.

- [ ] **Step 3: Thêm màu mực.** `App` truyền `environment={profile?.environment}`. Trong CSS, từng selector riêng cho `.workspace-shell[data-env='development']`, `staging` và `production` đặt `--ink` và `--on-ink` theo bảng 5.3. Nền sáng dùng `--on-ink: #fff`. `.runbar .primary-button` dùng hai biến này. `.context-label` dùng `color: var(--ink)` và viền `color-mix(in srgb, var(--ink) 45%, transparent)` khi có kết nối; khi không có thì giữ `--muted`.

- [ ] **Step 4: Thêm vạch tab** `<span className="tab-ink" aria-hidden="true" />` ở cuối `.console-tabs`. Mặc định dùng vạch tĩnh, chỉ kích hoạt trượt khi đủ ba tính năng.

```css
.console-tabs { position: relative; }
.tab-container { border-top: 0; }
.tab-container.active { box-shadow: inset 0 -2px var(--ink); }
.tab-ink { display: none; }
@supports (anchor-name: --active-tab) and (left: anchor(--active-tab left)) and (width: anchor-size(--active-tab width)) {
  .tab-container.active { anchor-name: --active-tab; box-shadow: none; }
  .tab-ink { display: block; position: absolute; bottom: 0; height: 2px; pointer-events: none; background: var(--ink);
    left: anchor(--active-tab left); width: anchor-size(--active-tab width);
    transition: left 220ms var(--ease), width 220ms var(--ease); }
}
```

- [ ] **Step 5: Sửa nút hủy** thành `quiet-button stop-button` với biểu tượng `Square` và chữ `t('Cancel')`, giữ `aria-label={strings.stop}`. Khi dùng được: viền và chữ `var(--text)`, đậm 600. Đặt chiều rộng tối thiểu để chữ đậm không đẩy các nút bên phải.

- [ ] **Step 6: Chạy** `npm run check` và `E2E`. Kỳ vọng: PASS.

- [ ] **Step 7: Commit** `Color the console by connection environment`

---

### Task 5: Dòng mực

**Files:**
- Create: `src/app/InkLine.tsx`, `src/app/InkLine.test.tsx`
- Modify: `src/app/Shell.tsx` (thanh chia ngang), `src/app/App.tsx`, `src/app/theme.css`, `src/app/workspaceModel.ts`, `src/app/useConsoleSessions.ts`, `src/features/results/ResultsPreview.tsx`, `src/app/locales/vi-VN.ts`, `tests/e2e/mvpFixture.ts`
- Test: `tests/e2e/appearance.spec.ts`, `src/features/results/ResultsPreview.test.tsx`

**Interfaces:**
- Consumes: `--ink` theo `data-env` (Task 4), `ConsoleTab` và `QueryEvent` hiện có.
- Produces: `type InkState = 'idle' | 'running' | 'failed'`, `inkState(tab: ConsoleTab): InkState`, `InkLine({ state }: { state: InkState })`. Prop `ink?: InkState` của `WorkspaceShell` mặc định `'idle'`. `ConsoleTab.closedByCancel?: boolean` chỉ dùng lúc chạy, không lưu vào bản nháp.

- [ ] **Step 1: Viết e2e:**

```ts
test('shows the query state on the ink line', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  const finish = (status: string) => page.evaluate(value => (window as unknown as { __rowquillFixture: { finishQuery(status: string): void } }).__rowquillFixture.finishQuery(value), status);
  const run = page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ });
  const ink = page.locator('.ink-line');
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await expect(ink).toHaveAttribute('data-state', 'idle');
  for (const [status, state] of [['succeeded', 'idle'], ['failed', 'failed'], ['cancelled', 'idle'], ['disconnected', 'failed']]) {
    await run.click();
    await expect(ink).toHaveAttribute('data-state', 'running');
    await expect(page.getByText('Waiting for rows…')).toBeVisible(); // The fixture can finish the query from here on.
    await finish(status);
    await expect(ink).toHaveAttribute('data-state', state);
  }
  await page.getByRole('button', { name: 'New console' }).click();
  await expect(ink).toHaveAttribute('data-state', 'idle');
});
```

Bổ sung các ca sau trước khi triển khai.

- `InkLine.test.tsx` dùng `it.each` theo bảng trạng thái mục 6 của spec. Thử chạy lại khi phiên cũ vừa mất, chuyển `running → cancelling`, hủy không lỗi với phiên mở hoặc đóng, lỗi `timeout` với cả hai mã kết thúc, mất phiên sau thành công, và `runningTool: true` khi kết quả cuối thành công.
- Trong fixture, giữ `finishQuery(status)` tương thích và thêm đối số tùy chọn `{ error?: AppError; sessionClosed?: boolean; sessionStatus?: SessionStatus }` cho sự kiện `finished`. Thêm `disconnectSession()` khiến lần `session_alive` kế tiếp trả false. `open_session` mới khôi phục trạng thái sống. Thử hủy thật qua nút Cancel và thử `cancelled` có `sessionClosed: true`, `sessionStatus: 'disconnected'` cả khi không lỗi (nghỉ) và khi có `error.code: 'timeout'` (nét đứt).
- `detects an idle disconnect` chạy xong thành công, gọi `disconnectSession()`, chờ tối đa 6 giây cho vòng kiểm tra 4 giây. Mong đợi nét đứt, chữ mất kết nối và kết quả cũ còn nguyên. Chạy lại phải trở về running rồi idle. Lặp lại sau một lần hủy và mở phiên mới để phát hiện cờ hủy còn sót.
- `keeps tools separate` dùng fixture giữ Explain hoặc transaction đang chạy. Đường nghỉ vẫn phẳng. Khi công cụ báo mất phiên, đường chuyển nét đứt.
- `does not flash for fast runs` kiểm tra độ trễ 120 ms trên transition của `path`. Tạm dừng transition bằng Web Animations API và đặt `currentTime` ở 119 ms, 120 ms và sau mốc đó. Xác nhận nét còn phẳng trong thời gian chờ, phồng lên sau đó và không bắt đầu lại khi chuyển sang hủy. Thử hoàn tất khi còn trong thời gian chờ, xác nhận không có khung hình gợn sóng. Mở rộng test màu Task 4 kiểm tra `stroke` theo từng tab. Với reduced motion, kiểm tra sóng tĩnh và chữ chạy/hủy kể cả khi grid đã có hàng.
- `ResultsPreview.test.tsx` kiểm tra timeout kèm `cancelled` hiện lỗi cụ thể, không hiện “Query cancelled”, cả khi có cột và khi chưa có cột.

- [ ] **Step 2: Chạy** `npx vitest run src/app/InkLine.test.tsx src/features/results/ResultsPreview.test.tsx` và `E2E appearance.spec.ts`. Kỳ vọng FAIL do thiếu hàm, nét mực và cách phân biệt timeout.

- [ ] **Step 3: Viết `InkLine`.** `<div className="ink-line" data-state={state} aria-hidden="true">` chứa `<svg viewBox="0 0 4800 14" preserveAspectRatio="none">` với một `path`. Đường `d` tính một lần ở cấp module: `'M0 7' + ' q12 -9 24 0 t24 0'.repeat(100)`.

- [ ] **Step 4: Đặt vào giữa thanh chia ngang** trong `Shell.tsx`, và thêm CSS:

```css
.splitter.horizontal { position: relative; }
.ink-line { position: absolute; inset: -5px 0 auto; height: 14px; overflow: hidden; pointer-events: none; color: var(--ink); }
.ink-line svg { display: block; width: 4800px; height: 14px; animation: ink-flow 900ms linear infinite paused; }
.ink-line path { fill: none; stroke: currentColor; stroke-width: 2; vector-effect: non-scaling-stroke; transform-origin: 0 7px;
  transform: scaleY(.01); opacity: .55; transition: transform 260ms var(--ease), opacity 260ms; }
.ink-line[data-state='running'] svg { animation-play-state: running; }
.ink-line[data-state='running'] path { transform: scaleY(1); opacity: 1; transition-delay: 120ms; }
.ink-line[data-state='failed'] { color: var(--danger); }
.ink-line[data-state='failed'] path { opacity: 1; stroke-dasharray: 10 7; }
@keyframes ink-flow { to { transform: translateX(-48px); } }
```

Dùng `scaleY(.01)`, không dùng `scaleY(0)`: với 0, Chromium không vẽ nét. Tạm dừng thay vì gỡ animation để sóng không giật pha khi dừng.

- [ ] **Step 5: Xác định trạng thái của tab.** Trong `useConsoleSessions.ts`, khi nhận `finished`, chỉ đặt `closedByCancel` nếu `event.status === 'cancelled' && !event.error && event.sessionClosed`. Xóa cờ lúc chạy mới, mở hoặc quên phiên, đổi kết nối, khi heartbeat hay công cụ phát hiện mất phiên. Không đổi trạng thái phiên thật để làm giao diện trông như còn kết nối.

```ts
export function inkState(tab: ConsoleTab): InkState {
  const { result, status, closedByCancel } = tab;
  if (result.status === 'running' || result.status === 'cancelling') return 'running';
  if (result.error || result.status === 'failed' || result.status === 'disconnected') return 'failed';
  if (status === 'disconnected' && !closedByCancel) return 'failed';
  return 'idle';
}
```

- [ ] **Step 6: Nối UI.** Truyền `ink={inkState(tab)}` ở App. Giữ `busy` cho khóa thao tác. Chuyển sang hủy không dựng lại SVG hay khởi động lại độ trễ. Trong `ResultsPreview`, ưu tiên thông báo lỗi hơn thông báo hủy, kể cả khi có hàng. Nếu kết quả `failed` hoặc `disconnected` thiếu `error`, vẫn hiện cảnh báo có biểu tượng và chữ “Query failed” hoặc “Session disconnected” bên cạnh grid. Với phiên mất ngoài ý muốn mà kết quả không có lỗi, hiện biểu tượng cảnh báo cạnh chữ Disconnected / Đã ngắt kết nối ở thanh trạng thái. Trong lúc chạy hoặc hủy, bảo đảm có chữ `Running query` / `Cancelling query` trong vùng trạng thái cả khi đã hiện grid. Dùng bản dịch hiện có hoặc bổ sung vào `vi-VN.ts`. Khi giảm chuyển động, CSS Task 2 giữ nguyên hình sóng tĩnh cho trạng thái chạy.

- [ ] **Step 7: Chạy** `npm run check` và `E2E appearance.spec.ts`. Kỳ vọng PASS, gồm cả test giảm chuyển động của Task 2.

- [ ] **Step 8: Commit** `Show query and session state on the ink line`

---

### Task 6: Bảng lệnh có nhóm và lệnh sẽ chạy

**Files:**
- Modify: `src/app/actions.ts`, `src/app/CommandPalette.tsx`, `src/app/App.tsx`, `src/app/theme.css`, `src/app/strings.ts`, `src/app/locales/vi-VN.ts`
- Test: `src/app/Shell.test.tsx`, `tests/e2e/locale.spec.ts`, `tests/e2e/appearance.spec.ts`

**Interfaces:**
- Produces: `actionGroups = ['query', 'workspace', 'sql', 'tools', 'settings', 'snippets', 'history'] as const`; `type ActionGroup`; `Action.group?: ActionGroup`, mặc định `'workspace'`.

- [ ] **Step 1: Viết test:**

```tsx
it('groups commands and marks the one Enter runs', () => {
  const ran: string[] = [];
  const actions = new ActionRegistry();
  actions.register({ id: 'theme', labelKey: 'toggleTheme', group: 'settings', isEnabled: () => true, run: () => { ran.push('theme'); } });
  actions.register({ id: 'run', labelKey: 'run', group: 'query', isEnabled: () => false, run: () => { ran.push('run'); } });
  actions.register({ id: 'explain', labelKey: 'explain', group: 'query', isEnabled: () => true, run: () => { ran.push('explain'); } });
  render(<WorkspaceShell activeTabId="one" actions={actions} explorer={null} editor={null} results={null} />);
  fireEvent.click(screen.getByRole('button', { name: /Search commands/ }));
  expect(screen.getAllByRole('group').map(item => item.getAttribute('aria-label'))).toEqual(['Query', 'Settings']);
  const next = screen.getByRole('button', { name: 'Explain statement' });
  const search = screen.getByRole('textbox', { name: 'Search commands' });
  expect(next.classList.contains('palette-next')).toBe(true);
  expect(next.id).not.toBe('');
  expect(search.getAttribute('aria-describedby')).toBe(next.id);
  expect(next.querySelector('[aria-hidden="true"].palette-enter')?.textContent).toBe('↵');
  fireEvent.keyDown(search, { key: 'Enter' });
  expect(ran).toEqual(['explain']);
});
```

Thêm test lọc khi ô tìm vẫn focus, tất cả lệnh bị vô hiệu hóa, đổi từ lệnh khả dụng sang vô hiệu hóa và trả focus từ nút bằng Shift+Tab. Kiểm tra chỉ có một dấu ↵ ở đúng đích, vùng live cập nhật tên, không có đích thì bỏ `aria-describedby`, không chạy lệnh và giữ bảng mở. Với danh sách dài, cuộn xuống cuối rồi lọc, kiểm tra đích mới nằm trong vùng cuộn. Giữ test IME của `locale.spec.ts`.

```ts
test('changes language from the palette using the keyboard', async ({ page }) => {
  await mountFixture(page);
  for (const [query, name, key, locale] of [
    ['Change interface language', 'Interface language', 'End', 'vi-VN'],
    ['doi ngon ngu giao dien', 'Ngôn ngữ giao diện', 'Home', 'en-US'],
  ]) {
    await page.keyboard.press('ControlOrMeta+Shift+p');
    await page.locator('.palette-search input').fill(query);
    await page.keyboard.press('Enter');
    const picker = page.getByRole('combobox', { name });
    await expect(picker).toBeFocused();
    await expect(picker).not.toHaveValue(locale);
    await page.keyboard.press(key);
    await expect(page.locator('html')).toHaveAttribute('lang', locale);
    await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.productivity'))).toContain(locale);
    await page.keyboard.press('Escape');
    await expect(picker).toBeHidden();
  }
});
```

- [ ] **Step 2: Chạy** `npx vitest run src/app/Shell.test.tsx` và `E2E locale appearance`. Kỳ vọng FAIL vì thiếu nhóm, dấu ↵ và lệnh ngôn ngữ.

- [ ] **Step 3: Chia nhóm trong `CommandPalette`.** Xếp theo `actionGroups`, giữ thứ tự đăng ký trong nhóm, bỏ nhóm trống. Mỗi nhóm có `role="group"`, `aria-label`, tiêu đề và biểu tượng. Tính một đích duy nhất từ lệnh khả dụng đầu tiên của danh sách đã lọc và sắp nhóm. Dùng chung đích cho Enter, dấu ↵ (`aria-hidden="true"`), nền và `aria-describedby` trỏ tới id ổn định của nút. Khi focus ở ô tìm, cập nhật vùng `aria-live="polite"` với tên lệnh khi đích đổi và gọi `scrollIntoView({ block: 'nearest' })` khi cần. Ẩn dấu khi rời ô tìm. Nếu hết đích, xóa mô tả và nội dung live. Giữ điều kiện bỏ qua Enter đang nhập IME.

```css
.palette-enter { visibility: hidden; }
.palette:has(.palette-search input:focus) .palette-next { background: var(--accent-soft); }
.palette:has(.palette-search input:focus) .palette-next .palette-enter { visibility: visible; }
```

- [ ] **Step 4: Gán `group` khi đăng ký trong `App.tsx`:**

| Nhóm | `id` | Tiêu đề (en → vi) |
|---|---|---|
| `query` | `run`, `run-script`, `explain`, `analyze`, `stop` | Query → Truy vấn |
| `workspace` | `console`, `connection`, `open`, `save`, `split`, `explorer`, `find-object` | Workspace → Workspace |
| `sql` | `format`, `inspect-sql`, `rename-sql`, `usages`, `jump-object`, `bookmark`, `snippets` | SQL editing → Soạn SQL |
| `tools` | `schema-tools`, `compare-schemas`, `git-workspace`, `server-activity`, `cross-source` | Tools → Công cụ |
| `settings` | `language`, `theme`, `keymap`, `help` | Settings → Cài đặt |
| `snippets` | `snippet-*` | Snippets → Đoạn SQL mẫu |
| `history` | `history`, `history-*` | History → Lịch sử |

- [ ] **Step 5: Đăng ký lệnh ngôn ngữ.** Thêm `changeLanguage` vào `strings` và `viStrings` với “Change interface language” và “Đổi ngôn ngữ giao diện”. Trong App, đặt `ref` cho `select.locale-picker` ở Task 3. Đăng ký `id: 'language'`, `labelKey: 'changeLanguage'`, `group: 'settings'`, luôn khả dụng, không gán phím tắt mặc định. Sau khi đóng bảng lệnh, mở `details` bao quanh bộ chọn bằng `open = true` rồi focus vào `select`. Tái sử dụng `onChange` và cơ chế lưu hiện tại. Menu Cài đặt chỉ có một bộ chọn ngôn ngữ.

- [ ] **Step 6: Chạy** `npm run check` và `E2E locale appearance workspace`. Kỳ vọng PASS, gồm điều hướng phím, IME và lưu ngôn ngữ cả hai chiều.

- [ ] **Step 7: Commit** `Show the Enter target and expose language settings in the command palette`

---

### Task 7: Vệt mực dưới từng hàng kết quả

**Files:**
- Modify: `src/features/results/ResultGrid.tsx`, `src/features/results/grid.css`, `src/app/App.tsx`, `src/features/results/ResultsPreview.tsx`, `scripts/bench-windows.mjs`
- Test: `src/features/results/ResultGrid.test.tsx`, `tests/e2e/results.spec.ts`, `tests/e2e/mvpFixture.ts`

**Interfaces:**
- Consumes: `runId`, `resultIndex`, `rows`, `table`, `firstBatchSentAt`. Grid ảo dựng theo `rowIds`, trong đó giá trị là chỉ số hàng gốc.
- Produces: `entrances?: Map<string, number>` truyền từ App qua ResultsPreview vào ResultGrid. Khóa `${runId}:${resultIndex}`, giá trị là số hàng đầu đã xử lý, tối đa 12. Mốc hiệu năng `rowquill.firstRowReadable` có `detail: { runId, elapsedMs }`.

- [ ] **Step 1: Viết test đơn vị.** Trong jsdom, mock `Element.prototype.animate` trả đối tượng có `cancel` và `finished`. Mock khung 800 × 600, dùng chung `entrances` qua các lần mount và khôi phục mock sau mỗi test. Kiểm tra mọi lời gọi đều trên `.row-ink`. Các mốc sau là tổng số lần gọi trong một test.

| Thao tác | Tổng |
| --- | ---: |
| Run A, tập 0, nhận 1 hàng | 1 |
| Tập 0 tăng lên 257 rồi 513 hàng | 12 |
| Run A, mở tập 1 lần đầu với 20 hàng | 24 |
| Quay lại tập 0, unmount rồi mount lại cùng run và tập | 24 |
| Run B cùng SQL, tập 0 có 12 hàng | 36 |
| Tab dữ liệu, hoặc tập mới khi giảm chuyển động, rồi bật lại chuyển động và mở lại tập vừa xem | 36 |

Thử thêm trường hợp bộ lọc hoặc sắp xếp thay thứ tự khi nhận đợt mới. Mỗi chỉ số gốc dưới 12 có nhiều nhất một vệt. Hàng chưa dựng khi nhận đợt không chạy bù khi cuộn. Khi bật giảm chuyển động giữa đợt, gọi `cancel()` trên mọi vệt còn chạy.

- [ ] **Step 2: Viết e2e** `can interact with the first row during its entrance`. Thêm tùy chọn fixture `multipleResults?: boolean` phát hai tập kết quả có `resultIndex` 0 và 1, mỗi tập có hai cột và 30 hàng. Đặt `emittedAtMs: Date.now()` trên sự kiện `rows` và tăng `batchSeq` xuyên suốt cả hai tập. Dùng `page.addInitScript` bọc `Element.prototype.animate` để tạm dừng riêng animation trên `.row-ink` ở thời điểm 0 và đếm theo hàng. Thực hiện các kiểm tra sau.

  - Khi đang tạm dừng, chữ hai ô đầu đã hiện, hàng và ô có `clip-path: none`, opacity 1. Kiểm tra `elementFromPoint` cạnh phải ô thứ hai trả đúng ô, click thật ở đó và nhấn ArrowLeft. Xác nhận `aria-activedescendant` lần lượt trỏ ô thứ hai rồi ô đầu.
  - Lớp vệt có `pointer-events: none`. Ảnh chụp phần chữ trong ô ở thời điểm 0 và sau khi kết thúc giống nhau với cùng lựa chọn. Chỉ cắt phần vệt ở mép dưới khi so ảnh.
  - Mở tập 2, quay về tập 1, đổi Messages, đổi tab, cuộn, lọc và sắp xếp. Đếm theo cặp run/tập, không có vệt lặp. Mở lại đúng tập 2 sau khi quay về tab. Bật giảm chuyển động trong khi vệt chạy và xác nhận không còn animation hoạt động.

- [ ] **Step 3: Chạy** `npx vitest run src/features/results/ResultGrid.test.tsx` và `E2E results`. Kỳ vọng FAIL do chưa có lớp vệt và theo dõi từng tập.

- [ ] **Step 4: Xác định hàng đủ điều kiện.** Tạo map bằng `useRef` trong App để giữ qua đổi tab. Khi đóng tab hoặc thay kết quả, xóa khóa của run không còn trong danh sách `tabs[].resultId`. Chỉ áp dụng cho kết quả console có `entrances` và `runId`, bỏ qua `serverMode`. Trong `useLayoutEffect`, lấy `from = entrances.get(key) ?? 0` và `to = Math.min(rows.length, 12)`. Nếu `to > from`, ghi `to` trước khi xét giảm chuyển động. Duyệt các hàng đã dựng có `rowIds[item.index]` thuộc `[from, to)`. Dùng thuộc tính `data-source-row` trên hàng để tìm đúng lớp trang trí. Không suy từ `aria-rowindex` sau khi lọc hoặc sắp xếp.

- [ ] **Step 5: Chỉ di chuyển lớp trang trí.** Trong các hàng đủ điều kiện, đặt `<span className="row-ink" aria-hidden="true" />`. Không animate hàng, ô, chữ hoặc vùng chọn. Dùng CSS sau và Web Animations API trên span.

```css
.row-ink { position: absolute; inset: auto 0 0; height: 2px; pointer-events: none;
  background: var(--ink); opacity: 0; transform-origin: left; }
```

```ts
const animation = layer.animate(
  [{ transform: 'scaleX(0)', opacity: .55 }, { transform: 'scaleX(1)', opacity: 0 }],
  { duration: 190, delay: (sourceIndex - from) * 8, easing: 'cubic-bezier(.2,.8,.2,1)' },
);
```

Theo dõi các animation đang chạy trong ref của grid. Xóa từng animation khi hoàn tất hoặc hủy. Lắng nghe thay đổi `matchMedia('(prefers-reduced-motion: reduce)')`, hủy các vệt khi bật và khi unmount, gỡ listener khi unmount. Không hủy đợt trước chỉ vì nhận thêm hàng. Tối đa 278 ms mỗi đợt.

- [ ] **Step 6: Đo hàng đầu đọc được.** Giữ nguyên `rowquill.firstRowPaint` và ngưỡng A10. Trong `ResultGrid`, đo độc lập cho tập 0 khi có `runId` và `firstBatchSentAt`. Ở khung đầu có hàng 0, kiểm tra các ô ứng với cột giao vùng nhìn thấy đã dựng đủ, có kích thước, chữ hiển thị, không bị cắt bởi hiệu ứng hoặc giảm opacity ở hàng và ô. Nếu chưa đủ, xét lại ở khung tiếp theo. Dùng `requestAnimationFrame` tiếp theo để xác nhận đã qua một lần vẽ, ghi `elapsedMs = performance.timeOrigin + performance.now() - firstBatchSentAt` một lần cho run. Dừng khi đổi run, unmount hoặc sau 1 giây nếu vẫn chưa đủ điều kiện. Khi hết hạn, không ghi số đo giả. Không khởi động lại vòng đo lúc cuộn hay lọc. Đây là phép ước lượng bằng DOM, đối chiếu phần chữ bằng e2e ở Step 2.

Trong `scripts/bench-windows.mjs`, xóa cả hai mốc trước Run, giữ bước chờ và đọc `firstRowPaint` hiện có. Sau khi lấy mẫu cuộn, đọc `firstRowReadable` của cùng `runId` để không thay đổi trình tự A10. Lưu `firstRowReadable` trong từng mẫu và `p95Ms.firstRowReadable` trong JSON. Thiếu mốc phải báo phép đo chưa hoàn tất. Giữ nguyên `thresholdsMs` và cách chấm A10. Thêm test e2e kiểm tra mốc mới có số đo hữu hạn ngay khi vệt còn tạm dừng.

- [ ] **Step 7: Chạy** `npm run check`, `node --check scripts/bench-windows.mjs` và `E2E results mvp cross-source`. Kỳ vọng PASS. Đo bản release ở Task 11.

- [ ] **Step 8: Commit** `Decorate each result set once without delaying access to rows`

---

### Task 8: Xác nhận lưu và đánh dấu ô đã cập nhật

**Files:**
- Modify: `src/features/table/TableTab.tsx` (`display`, `apply`, tải lại), `src/features/results/ResultGrid.tsx` (kiểu `marks`, `pending`, dấu ✓), `src/features/table/table.css`, `src/app/locales/vi-VN.ts`
- Test: `src/features/table/TableTab.test.tsx`, `tests/e2e/table.spec.ts`

**Interfaces:**
- Produces: `marks` nhận thêm `kind: 'saved'`. Chỉ ô trong `columns` có `data-edit="saved"` và ✓. `TableTab` có vùng `role="status"` cho số thao tác đã commit.

- [ ] **Step 1: Viết test.** Tách fixture hiện có thành hằng dùng chung, thêm cột text `customer` và giá trị tương ứng. Dùng ArrowRight rồi F2 để sửa cột này, giữ bài test sửa khóa chính cũ.

| Test | Kỳ vọng |
| --- | --- |
| `marks only the saved cell after the page reloads` | `committed`, hàng 23 chuyển xuống vị trí thứ hai với `rowVersion: '3'`. Chỉ ô customer của hàng 23 có ✓, không có ●. Sau 900 ms hết dấu, vẫn đọc được “Saved 1 change”. |
| `keeps the receipt when reload fails` | Lần `browseTable` thứ hai reject. Theo dõi bằng MutationObserver từ trước Apply, không lúc nào có dấu saved trên dữ liệu cũ. Vẫn có xác nhận đã lưu và cảnh báo lỗi tải lại riêng. |
| `skips changed keys and missing rows` | Cập nhật một phần khóa ghép, sau đó hàng khác có khóa cũ, hoặc hàng ra khỏi trang. Không ô nào bị đánh dấu nhầm. Thêm và xóa chỉ được tính vào tổng. |
| `reports committed operations only` | Hai cột cập nhật cùng hàng và một insert tính là hai thao tác. Với `conflict`, `failed`, `unknown` hoặc IPC reject, không có xác nhận thành công hay ✓. |
| `keeps feedback with reduced motion` | E2E bật giảm chuyển động trước Apply. Ở tiếng Việt, thấy “Đã lưu 1 thay đổi” và ✓ tĩnh, không có animation. Dùng đồng hồ Playwright kiểm tra mốc 899 và 900 ms sau khi trang mới hiển thị. |

- [ ] **Step 2: Chạy** `npx vitest run src/features/table/TableTab.test.tsx` và `E2E table`. Kỳ vọng FAIL do thiếu xác nhận và dấu ✓.

- [ ] **Step 3: Xác nhận giao dịch.** Trong `apply`, nếu `committed`, lưu riêng `changes.length` trước `discard()`. Hiện `Saved 1 change` / `Saved {count} changes` → `Đã lưu 1 thay đổi` / `Đã lưu {count} thay đổi` qua `t()` trong vùng `role="status"` có sẵn. Giữ thông báo đến lần sửa hoặc áp dụng tiếp theo. Xóa thông báo cũ khi bắt đầu lượt mới. Lỗi tải lại dùng `role="alert"` riêng. Không suy kết quả commit từ việc tải lại trang.

- [ ] **Step 4: Đánh dấu trên trang mới.** Trước `discard()`, chỉ giữ `update` có `Object.keys(operation.values)` không chứa cột nào trong `page.table.primaryKey`. Lưu `{ pk: JSON.stringify(operation.identity.originalPk), columns: Object.keys(operation.values) }` cho lần reload của revision kế tiếp. Đặt loading và tăng revision cùng lượt. Chỉ chuyển các dấu sang `display` khi đúng yêu cầu tải lại đó thành công. Dùng `JSON.stringify(row.identity.originalPk)` của hàng mới có identity để đối chiếu. Bỏ dấu khi tải lỗi, đổi trang, phát sinh chỉnh sửa hoặc thay revision. Bắt đầu đếm 900 ms khi trang mới đã hiển thị, hủy timer cũ khi đổi lượt hoặc unmount.

- [ ] **Step 5: Hiển thị phản hồi.** Trong ResultGrid, lọc cột cho `saved` giống `update`, bỏ dấu ● của hàng đã lưu. Dùng ✓ tĩnh `aria-hidden="true"` riêng với nội dung ô, giữ giá trị sao chép và viền focus. Chỉ làm sáng mép ô bằng một lớp trang trí `pointer-events: none` trong 900 ms, giữ nguyên độ tương phản của chữ. Khi giảm chuyển động, bỏ hiệu ứng và giữ ✓ cùng thông báo. Dùng thời điểm hết hạn chung để cuộn hoặc quay lại tab không phát lại từ đầu.

- [ ] **Step 6: Chạy** `npm run check` và `E2E table`. Kỳ vọng PASS cả hai chế độ chuyển động.

- [ ] **Step 7: Commit** `Confirm committed table changes and mark refreshed cells accessibly`

---

### Task 9: Chuyển động trong explorer

**Files:**
- Modify: `src/features/explorer/Explorer.tsx`, `src/app/theme.css`
- Test: `tests/e2e/appearance.spec.ts`

- [ ] **Step 1: Viết e2e:**

```ts
test('fades in opened branches but not filtered rows', async ({ page }) => {
  await mountFixture(page);
  const source = page.getByRole('treeitem', { name: 'Local PostgreSQL' });
  await source.press('ArrowRight');
  const schema = page.locator('.tree-node').filter({ has: page.getByRole('treeitem', { name: 'public' }) });
  await expect(schema).toHaveClass(/tree-enter/);
  await expect(source.locator('.tree-chevron svg')).toHaveCSS('transform', 'matrix(0, 1, -1, 0, 0, 0)');
  await page.getByRole('textbox', { name: 'Filter expanded tree' }).fill('pub');
  await expect(schema).not.toHaveClass(/tree-enter/);
});
```

- [ ] **Step 2: Chạy** `E2E appearance.spec.ts`. Kỳ vọng: FAIL.

- [ ] **Step 3: Sửa `Explorer`.** Chỉ dùng `ChevronRight`, bỏ import `ChevronDown` nếu không còn dùng. `.tree-node` nhận `tree-enter` khi ô lọc trống, hàng có `parent` và `nodes[row.parent]?.page?.objects.length <= 50`.

```css
.tree-chevron svg { transition: transform 180ms var(--ease); }
.tree-item[aria-expanded='true'] .tree-chevron svg { transform: rotate(90deg); }
.tree-enter { animation: tree-enter 140ms var(--ease); }
@keyframes tree-enter { from { opacity: 0; transform: translateY(-4px); } }
```

- [ ] **Step 4: Chạy** `npm run check` và `E2E`. Kỳ vọng: PASS.

- [ ] **Step 5: Commit** `Animate opened explorer branches`

---

### Task 10: Khung chờ editor và màn hình chào

**Files:**
- Create: `src/features/connections/Welcome.tsx`
- Modify: `src/app/App.tsx` (`:49`, `:170`, state `form`, fallback của editor), `src/features/connections/ConnectionDialog.tsx`, `src/features/results/ResultsPreview.tsx`, `src/app/theme.css`, `src/app/locales/vi-VN.ts`, `tests/e2e/mvpFixture.ts`
- Test: `tests/e2e/appearance.spec.ts`

**Interfaces:**
- Produces: `Welcome({ onPick }: { onPick: (engine: Engine) => void })`; `ConnectionDialog` nhận `initialEngine?: Engine`, dùng cho `newConnection(initialEngine)` khi `profile` là `null`; `ResultsPreview` nhận `welcome?: ReactNode`, thay nội dung ở trạng thái `idle`; tùy chọn fixture `holdProfiles?: boolean` cùng hàm `__rowquillFixture.releaseProfiles()`.

- [ ] **Step 1: Viết e2e:**

```ts
test('offers an engine when there is no connection', async ({ page }) => {
  await mountFixture(page, { empty: true });
  const results = page.getByRole('region', { name: 'Query results' });
  await expect(results.getByText('Connect your first database')).toBeVisible();
  await results.getByRole('button', { name: 'MySQL' }).click();
  await expect(page.getByRole('dialog', { name: 'New connection' }).getByLabel('Database engine')).toHaveValue('mysql');
});

test('waits for saved connections before offering an engine', async ({ page }) => {
  await mountFixture(page, { holdProfiles: true });
  await expect(page.getByText('Query results appear here')).toBeVisible();
  await expect(page.getByText('Connect your first database')).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { releaseProfiles(): void } }).__rowquillFixture.releaseProfiles());
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toBeVisible();
  await expect(page.getByText('Connect your first database')).toHaveCount(0);
});
```

- [ ] **Step 2: Chạy** `E2E appearance.spec.ts`. Kỳ vọng: test đầu FAIL.

- [ ] **Step 3: Thêm màn hình chào.** `App` giữ `profilesLoaded`, chỉ bật khi `listProfiles` thành công. Truyền `welcome` khi `profilesLoaded && !profiles.length`. State `form` có thêm `engine?: Engine`. Ba nút lấy tên từ `engineNames`. Chuỗi mới: `Connect your first database` → `Kết nối cơ sở dữ liệu đầu tiên`; `Choose an engine to start.` → `Chọn một hệ quản trị để bắt đầu.`

- [ ] **Step 4: Thêm khung chờ editor.** `.editor-loading` có `role="status"`, `aria-label={t('Loading SQL editor…')}` và ba `<i aria-hidden="true" />`. Lề trên 14 px, lề trái 67 px, mỗi thanh cao 12 px trong dòng 23 px, rộng 40%, 55% và 30%, nền `var(--hover)`. Bản dịch: `Đang tải trình soạn SQL…`.

- [ ] **Step 5: Chạy** `npm run check` và `E2E`. Kỳ vọng: PASS. `engines.spec.ts:32` tìm nút theo tên "New connection", nên ba nút mới không được chứa cụm này.

- [ ] **Step 6: Commit** `Add a first connection screen and an editor placeholder`

---

### Task 11: Nghiệm thu

**Files:**
- Modify: `docs/release/v1-checklist.md`, `docs/superpowers/specs/2026-12-29-ui-refresh-design.md` (trạng thái và kết quả đo)

- [ ] **Step 1: Chạy toàn bộ** `npm run check`, `npm run build` và `E2E`. Kỳ vọng: PASS.

- [ ] **Step 2: Đối chiếu U2–U7 và U10.** Chụp màn hình ở 1024 × 700 và 1360 × 900, hai theme và hai ngôn ngữ khi nghỉ, đang chạy, lỗi, Production, mở bảng lệnh và chưa có kết nối. Kiểm tra chữ bị cắt hoặc chồng, focus bàn phím, đổi ngôn ngữ hai chiều, thử trình đọc màn hình với đích Enter và xác nhận lưu. Bật giảm chuyển động trước và giữa hiệu ứng. Đính kèm kết quả đo nhãn và phím tắt Run cho 16 tổ hợp Task 4, kiểm tra thêm chữ thường ở editor, menu và grid. Tỷ lệ nhỏ nhất phải ≥ 4,5:1.

- [ ] **Step 3: Build bản release Windows** trên máy có MSVC, hoặc lấy artifact CI sau khi người dùng đồng ý đẩy nhánh. Kiểm tra U1 ở tỉ lệ 100%, 125% và 150%.

- [ ] **Step 4: Đo A10** trên máy thử Windows 11 riêng (4 lõi vật lý, RAM 16 GB, SSD, PostgreSQL cục bộ), bản release, fixture 100.000 hàng × 12 cột ngắn. Theo `docs/release/mvp-checklist.md`, chạy `scripts/bench-windows.ps1` với `-Executable`, `-FixtureUrl`, `-FixtureCa`, `-DisposableWorkspace` và `-Iterations 20`. Ghi cấu hình, phiên bản WebView2, JSON 20 mẫu và p95 cho startup, firstRow, scrolling và firstRowReadable. Giữ ba ngưỡng A10 ở Global Constraints. Nếu thiếu mốc bổ sung hoặc U4 thất bại, chưa kết luận U8 đạt. Pilot cũ 898,1 / 37,9 / 17,0 ms chỉ để tham khảo. Nếu vượt ngưỡng A10, ghi nhận và báo người dùng.

- [ ] **Step 5: Kiểm tra vạch tab** trên artifact macOS 15 và Ubuntu 24.04. Ghi riêng kết quả hỗ trợ `anchor-name`, `anchor()`, `anchor-size()` và ảnh vạch thực tế khi chuyển tab. Chỉ cập nhật nhãn [Unverified] trong spec cho nền tảng đã kiểm tra.

- [ ] **Step 6: Ghi kết quả** từng mục U1–U10 vào checklist, gồm cả mục chưa kiểm chứng và lý do. Commit `Record UI refresh verification`.
