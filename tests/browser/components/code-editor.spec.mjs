import { test, expect, openApp, mount, calls } from '../../support/app.mjs';

// What the File Explorer's editor (wc/code-editor.js) does that needs a real browser: scrolling, which draws only
// the lines in view, and the browser's own undo.
const editor = page => page.locator('app-code-editor');
const area = page => editor(page).locator('textarea');
const show = async (page, text) => {
    await openApp(page);
    await mount(page, '<app-code-editor style="display:flex;height:300px"></app-code-editor>');
    await editor(page).evaluate((el, text) => el.setValue(text, 'notes.txt'), text);
    await expect(area(page)).toHaveValue(text);
};

test('a long file draws the lines in view as it scrolls, and the page stays put', async ({ page }) => {
    const text = Array.from({ length: 5000 }, (_, at) => `line ${at + 1}`).join('\n');
    await show(page, text);
    const line = number => editor(page).locator(`.layer .line[data-line="${number}"]`);
    await expect(line(1)).toBeInViewport();
    await expect(line(5000)).toHaveCount(0);
    const before = await page.evaluate(() => window.scrollY);
    await editor(page).locator('.scroller').evaluate(el => { el.scrollTop = el.scrollHeight; });
    await expect(line(5000)).toBeInViewport();
    await expect(line(1)).toHaveCount(0);
    await expect(editor(page).locator('.gutter-lines div', { hasText: /^5000$/ })).toBeInViewport();
    expect(await page.evaluate(() => window.scrollY)).toBe(before);
    // Only what was asked for in view was highlighted, not the whole file.
    await expect.poll(async () => (await calls(page, 'highlight_lines')).every(call => call.to - call.from < 1000)).toBe(true);
});

test('Ctrl+G scrolls to the line', async ({ page }) => {
    const text = Array.from({ length: 3000 }, (_, at) => `line ${at + 1}`).join('\n');
    await show(page, text);
    await area(page).focus();
    await page.keyboard.press('Control+g');
    await editor(page).getByLabel('Go to line').fill('2500');
    await editor(page).getByLabel('Go to line').press('Enter');
    await expect(editor(page).locator('.layer .line[data-line="2500"]')).toBeInViewport();
});

test('undo puts back what Replace All and Tab changed', async ({ page }) => {
    await show(page, 'a1\na2');
    await area(page).focus();
    await page.keyboard.press('Control+h');
    await editor(page).getByLabel('Find', { exact: true }).fill('a');
    await editor(page).getByLabel('Replace with').fill('b');
    await editor(page).locator('button.replace-all').click();
    await expect(area(page)).toHaveValue('b1\nb2');
    await area(page).focus();
    await page.keyboard.press('Control+z');
    await expect(area(page)).toHaveValue('a1\na2');
    await area(page).evaluate(el => el.setSelectionRange(0, 0));
    await page.keyboard.press('Tab');
    await expect(area(page)).toHaveValue('    a1\na2');
    await page.keyboard.press('Control+z');
    await expect(area(page)).toHaveValue('a1\na2');
});

test('typing goes where the caret is and is drawn there', async ({ page }) => {
    await show(page, 'fn a() {}');
    await area(page).click();
    await area(page).evaluate(el => el.setSelectionRange(el.value.length, el.value.length));
    await page.keyboard.type('\nlet b');
    await expect(area(page)).toHaveValue('fn a() {}\nlet b');
    await expect(editor(page).locator('.layer .line[data-line="2"]')).toHaveText('let b');
    await expect(editor(page).locator('.layer .line[data-line="2"] .t-keyword')).toHaveText('let');
});
