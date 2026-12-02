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
    await expect.poll(() => explorer(page).locator('app-code-editor').evaluate(el => el.value)).toBe('text 199');
    await expect(explorer(page).locator('app-code-editor .layer .line[data-line="1"]')).toBeInViewport();
    expect(await page.evaluate(() => window.scrollY)).toBe(before);
});

test('with many files open, every tab is in view and can be clicked', async ({ page }) => {
    const names = Array.from({ length: 14 }, (_, at) => `a-rather-long-file-name-${at}.txt`);
    await openApp(page, { currentPage: '/files', files: Object.fromEntries(names.map(name => [name, `text of ${name}`])) }, '/files');
    await expect(row(page, names[0])).toBeVisible();
    await explorer(page).evaluate(async (el, names) => { for (const name of names) await el.open(name); }, names);
    const tab = name => explorer(page).locator(`.tabs .tab[data-path="${name}"]`);
    for (const name of names) await expect(tab(name)).toBeInViewport();
    await tab(names[0]).click();
    await expect(tab(names[0])).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => explorer(page).locator('app-code-editor').evaluate(el => el.value)).toBe(`text of ${names[0]}`);
});

for (const colorScheme of ['light', 'dark']) {
    test(`a markdown preview is readable on its own background, in a ${colorScheme} color scheme`, async ({ page }) => {
        await page.emulateMedia({ colorScheme });
        await openApp(page, { currentPage: '/files', files: { 'README.md': '# Title\n\nSome words.' } }, '/files');
        await row(page, 'README.md').click();
        await explorer(page).locator('.render-toggle button[data-mode="preview"]').click();
        const frame = explorer(page).locator('iframe.rendered').contentFrame();
        await expect(frame.locator('p')).toHaveText('Some words.');
        // Text and the page behind it, as rendered: the page paints its own background, so neither depends on the app.
        const contrast = await frame.locator('p').evaluate(el => {
            const rgb = text => text.match(/[\d.]+/g).slice(0, 3).map(Number);
            const luminance = ([r, g, b]) => [r, g, b].map(v => v / 255).map(v => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
                .reduce((sum, v, at) => sum + v * [0.2126, 0.7152, 0.0722][at], 0);
            const background = getComputedStyle(document.documentElement).backgroundColor;
            const alpha = Number((background.match(/[\d.]+/g) || [])[3] ?? 1);
            if (alpha < 1) return 0;
            const [a, b] = [luminance(rgb(getComputedStyle(el).color)), luminance(rgb(background))].sort((x, y) => y - x);
            return (a + 0.05) / (b + 0.05);
        });
        expect(contrast).toBeGreaterThanOrEqual(4.5);
    });
}
