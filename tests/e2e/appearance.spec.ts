import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('A02 persists a gradient and retains the cell marker across themes', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  const grid = page.getByRole('grid', { name: 'Table data grid' });
  await page.getByRole('button', { name: 'Conditional formatting' }).click();
  const panel = page.getByRole('dialog', { name: 'Conditional formatting' });
  await panel.getByRole('combobox', { name: 'Formatting column' }).selectOption({ label: 'n' });
  await panel.getByRole('combobox', { name: 'Style type' }).selectOption('gradient');
  await panel.getByRole('button', { name: 'Add gradient' }).click();
  await panel.getByRole('button', { name: 'Save formatting rules' }).click();
  const amount = grid.getByRole('gridcell').filter({ hasText: '9223372036854775807' });
  await expect(amount).toHaveAttribute('data-format-tone', 'gradient-2');
  await expect(amount.locator('.grid-format-mark')).toHaveCount(1);
  await page.getByText('Settings', { exact: true }).click();
  await page.getByRole('button', { name: 'Toggle light / dark theme' }).click();
  await expect(amount).toHaveAttribute('data-format-tone', 'gradient-2');
  await page.reload();
  await expect(amount).toHaveAttribute('data-format-tone', 'gradient-2');
});
import type { AppError, SessionStatus } from '../../src/ipc/contracts';

const runButton = (page: Page) => page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ });
const connection = (page: Page) => page.getByRole('combobox', { name: 'Console connection' });
const settings = (page: Page) => page.locator('summary[aria-label="Settings"]');

for (const environment of ['local', 'development', 'staging', 'production'] as const) {
  test(`Run stays legible for ${environment} in both themes`, async ({ page }) => {
    await mountFixture(page, { environment });
    await connection(page).selectOption({ label: 'Local PostgreSQL / postgres' });
    const run = runButton(page);
    await expect(run).toBeEnabled();
    for (const theme of ['dark', 'light']) {
      if (theme === 'light') {
        await settings(page).click();
        await page.getByRole('button', { name: 'Toggle light / dark theme' }).click();
      }
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      for (const hover of [false, true]) {
        if (hover) await run.hover();
        else await page.mouse.move(0, 0);
        const ratios = await run.evaluate(button => {
          function luminance(rgb: string) {
            const channels = rgb.match(/[\d.]+/g)?.map(Number) ?? [];
            if (channels.length !== 3) throw new Error(`Expected opaque RGB, found ${rgb}`);
            const [r, g, b] = channels.map(value => {
              const c = value / 255;
              return c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4;
            });
            return .2126 * r + .7152 * g + .0722 * b;
          }
          const background = luminance(getComputedStyle(button).backgroundColor);
          return [button, button.querySelector('kbd')!].map(element => {
            for (let ancestor: Element | null = element; ancestor; ancestor = ancestor.parentElement) {
              const style = getComputedStyle(ancestor);
              if (style.opacity !== '1' || style.filter !== 'none') throw new Error('Unexpected background blending');
              if (ancestor === button) break;
            }
            const fg = luminance(getComputedStyle(element).color);
            return (Math.max(fg, background) + .05) / (Math.min(fg, background) + .05);
          });
        });
        for (const ratio of ratios) expect(ratio).toBeGreaterThanOrEqual(4.5);
      }
    }
  });
}

test('updates the environment when switching consoles and removing a selection', async ({ page }) => {
  await mountFixture(page, { environment: 'production', extraLocal: true });
  await connection(page).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: 'New console' }).click();
  await connection(page).selectOption({ label: 'Second Local / postgres' });
  const shell = page.locator('.workspace-shell');
  const ink = page.locator('.ink-line path');
  for (const [number, env, text, color] of [
    [1, 'production', 'ProductionLocked', 'rgb(248, 162, 165)'],
    [2, 'local', 'Local', 'rgb(94, 224, 202)'],
  ] as const) {
    await page.getByRole('tab', { name: new RegExp(`Console ${number}`) }).click();
    await expect(shell).toHaveAttribute('data-env', env);
    await expect(page.locator('.context-label')).toHaveText(text);
    await expect(runButton(page)).toHaveCSS('background-color', color);
    await expect(ink).toHaveCSS('stroke', color);
    const indicator = page.locator('.tab-ink');
    const active = page.locator('.tab-container.active');
    if (await indicator.isVisible()) {
      await expect(indicator).toHaveCSS('background-color', color);
      await expect.poll(async () => Math.abs((await indicator.boundingBox())!.x - (await active.boundingBox())!.x)).toBeLessThan(1);
    } else {
      await expect(active).toHaveCSS('box-shadow', new RegExp(color.replaceAll(/[()]/g, '\\$&')));
    }
  }
  await connection(page).selectOption('');
  await expect(shell).not.toHaveAttribute('data-env');
  await expect(page.locator('.context-label')).toHaveText('No connection');
});

type Outcome = { error?: AppError; sessionClosed?: boolean; sessionStatus?: SessionStatus };
async function finish(page: Page, status: string, options?: Outcome) {
  await page.evaluate(({ status, options }) => (window as unknown as { __rowquillFixture: {
    finishQuery(status: string, options?: Outcome): void;
  } }).__rowquillFixture.finishQuery(status, options), { status, options });
}

test('distinguishes a timeout, a successful cancellation and an idle disconnect', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await connection(page).selectOption({ label: 'Local PostgreSQL / postgres' });
  const ink = page.locator('.ink-line');
  const cancel = page.getByRole('button', { name: 'Cancel query' });
  await expect(cancel).toHaveText('Cancel');
  const cancelBox = await cancel.boundingBox();
  const start = async () => {
    await runButton(page).click();
    await expect(ink).toHaveAttribute('data-state', 'running');
    await expect(page.getByText('Waiting for rows…')).toBeVisible();
  };
  await start();
  expect(await cancel.boundingBox()).toEqual(cancelBox);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(page.getByRole('status').filter({ hasText: 'Running query' })).toBeVisible();
  expect(await page.evaluate(() => document.getAnimations().filter(animation => animation.playState === 'running').length)).toBe(0);
  await finish(page, 'cancelled', { error: { code: 'timeout', message: 'Query timed out', retryable: true }, sessionClosed: true, sessionStatus: 'disconnected' });
  await expect(ink).toHaveAttribute('data-state', 'failed');
  await expect(page.getByRole('region', { name: 'Query results' }).getByRole('alert')).toContainText('Query timed out');
  await expect(page.getByText('Query cancelled')).toHaveCount(0);
  await start();
  await finish(page, 'cancelled', { sessionClosed: true, sessionStatus: 'disconnected' });
  await expect(ink).toHaveAttribute('data-state', 'idle');
  await expect(page.getByText('Query cancelled')).toBeVisible();
  await start();
  await finish(page, 'succeeded');
  await expect(ink).toHaveAttribute('data-state', 'idle');
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { disconnectSession(): void } }).__rowquillFixture.disconnectSession());
  await expect(ink).toHaveAttribute('data-state', 'failed', { timeout: 6500 });
  await expect(page.locator('.statusbar')).toContainText('Disconnected');
});

test('offers a preselected engine once the saved connections are loaded', async ({ page }) => {
  await mountFixture(page, { empty: true, holdProfiles: true });
  const results = page.getByRole('region', { name: 'Query results' });
  await expect(results.getByText('Query results appear here')).toBeVisible();
  await expect(results.getByText('Connect your first database')).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { releaseProfiles(): void } }).__rowquillFixture.releaseProfiles());
  await results.getByRole('button', { name: 'MySQL' }).click();
  await expect(page.getByRole('dialog', { name: 'New connection' }).getByLabel('Database engine')).toHaveValue('mysql');
});

test('changes language from the palette at the minimum window size', async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await mountFixture(page);
  await expect(page.getByRole('button', { name: /Search commands/ })).toBeVisible();
  for (const [query, name, locale] of [
    ['Change interface language', 'Interface language', 'vi-VN'],
    ['doi ngon ngu giao dien', 'Ngôn ngữ giao diện', 'en-US'],
  ]) {
    await page.keyboard.press('ControlOrMeta+Shift+p');
    const search = page.locator('.palette-search input');
    await search.fill(query);
    await expect(page.locator('.palette-next .palette-enter')).toBeVisible();
    await expect(search).toHaveAttribute('aria-describedby', /-language$/);
    await search.press('Enter');
    const picker = page.getByRole('combobox', { name });
    await expect(picker).toBeFocused();
    // Chromium on macOS ignores Home/End on a closed select.
    await picker.selectOption(locale);
    await expect(page.locator('html')).toHaveAttribute('lang', locale);
    await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.productivity'))).toContain(locale);
    await page.locator('.locale-picker').press('Escape');
    await expect(page.locator('.locale-picker')).toBeHidden();
    expect(await page.locator('.topbar').evaluate(bar => [...bar.children].every(child => child.scrollWidth <= child.clientWidth + 1))).toBe(true);
  }
});

test('animates explorer children on expansion without replaying when a filter is cleared', async ({ page }) => {
  await mountFixture(page);
  await page.locator('[role="tree"]').evaluate(tree => {
    const animated = new Set<string>();
    Object.assign(window, { animated });
    tree.addEventListener('animationstart', event => {
      if ((event as AnimationEvent).animationName === 'tree-enter') animated.add((event.target as Element).textContent ?? '');
    });
  });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await expect(page.getByRole('treeitem', { name: 'public' })).toBeVisible();
  const animated = () => page.evaluate(() => [...(window as unknown as { animated: Set<string> }).animated]);
  await expect.poll(animated).toContain('public');
  await page.evaluate(() => (window as unknown as { animated: Set<string> }).animated.clear());
  const filter = page.getByRole('textbox', { name: 'Filter expanded tree' });
  await filter.fill('missing');
  await expect(page.getByRole('treeitem', { name: 'public' })).toHaveCount(0);
  await filter.clear();
  await expect(page.getByRole('treeitem', { name: 'public' })).toBeVisible();
  await expect(page.locator('.tree-enter')).toHaveCount(0);
  expect(await animated()).toEqual([]);
});
