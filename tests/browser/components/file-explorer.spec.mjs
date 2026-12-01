import { test, expect, openApp, calls } from '../../support/app.mjs';

// What the File Explorer (wc/file-explorer.js) does that needs a real browser: dragging with the mouse.
const explorer = page => page.locator('app-file-explorer');
const row = (page, path) => explorer(page).locator(`.tree .row[data-path="${path}"]`);

test('dragging a file onto a folder moves it there', async ({ page }) => {
    await openApp(page, { currentPage: '/files', files: { 'a.txt': 'a', 'docs/b.md': 'b' } }, '/files');
    await expect(row(page, 'a.txt')).toBeVisible();
    await row(page, 'a.txt').dragTo(row(page, 'docs'));
    await expect.poll(() => calls(page, 'explorer_rename')).toEqual([{ from: 'a.txt', to: 'docs/a.txt' }]);
    await expect(row(page, 'a.txt')).toHaveCount(0);
    await row(page, 'docs').click();
    await expect(row(page, 'docs/a.txt')).toBeVisible();
});

test('the tree and the open file scroll on their own, and the page stays put', async ({ page }) => {
    const files = Object.fromEntries(Array.from({ length: 200 }, (_, at) => [`file${String(at).padStart(3, '0')}.txt`, `text ${at}`]));
    await openApp(page, { currentPage: '/files', files }, '/files');
    await expect(row(page, 'file000.txt')).toBeVisible();
    const before = await page.evaluate(() => window.scrollY);
    await row(page, 'file199.txt').scrollIntoViewIfNeeded();
    await expect(row(page, 'file199.txt')).toBeInViewport();
    await row(page, 'file199.txt').click();
    await expect(explorer(page).locator('app-code-editor textarea')).toHaveValue('text 199');
    await expect(explorer(page).locator('app-code-editor textarea')).toBeInViewport();
    expect(await page.evaluate(() => window.scrollY)).toBe(before);
});
