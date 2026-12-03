import { test, expect, openApp, mount, calls } from '../../support/app.mjs';

// What the File Explorer's editor (wc/code-editor.js) does that needs a real browser: scrolling, which draws only
// the lines in view, the mouse (clicks, Alt+Click, column selection, the fold markers), and real typing.
const editor = page => page.locator('app-code-editor');
const value = page => editor(page).evaluate(el => el.value);
const selections = page => editor(page).evaluate(el => el.selections.map(sel => [el.offsetOf(sel.anchor), el.offsetOf(sel.head)]));
const line = (page, number) => editor(page).locator(`.layer .line[data-line="${number}"]`);
const show = async (page, text, path = 'notes.txt') => {
    await openApp(page);
    await mount(page, '<app-code-editor style="display:flex;height:300px"></app-code-editor>');
    await editor(page).evaluate((el, [text, path]) => el.setValue(text, path), [text, path]);
    await expect.poll(() => value(page)).toBe(text);
};
/**
 * The point on screen of `ch` on line `number` (from 1), at the middle of the line's height. It is measured in one
 * step, since a line's element is replaced when its highlighting arrives, and an element measured as it goes has
 * no box.
 */
const pointAt = async (page, number, ch) => {
    await expect(line(page, number)).toBeInViewport();
    return editor(page).evaluate((el, [number, ch]) => {
        const box = (el.shadowRoot || el).querySelector(`.layer .line[data-line="${number}"]`).getBoundingClientRect();
        return { x: box.x + ch * el.metrics().char + 1, y: box.y + box.height / 2 };
    }, [number, ch]);
};

test('a long file draws the lines in view as it scrolls, and the page stays put', async ({ page }) => {
    const text = Array.from({ length: 5000 }, (_, at) => `line ${at + 1}`).join('\n');
    await show(page, text);
    await expect(line(page, 1)).toBeInViewport();
    await expect(line(page, 5000)).toHaveCount(0);
    const before = await page.evaluate(() => window.scrollY);
    await editor(page).locator('.scroller').evaluate(el => { el.scrollTop = el.scrollHeight; });
    await expect(line(page, 5000)).toBeInViewport();
    await expect(line(page, 1)).toHaveCount(0);
    await expect(editor(page).locator('.gutter-row .number', { hasText: /^5000$/ })).toBeInViewport();
    expect(await page.evaluate(() => window.scrollY)).toBe(before);
    // Only what was asked for in view was highlighted, not the whole file.
    await expect.poll(async () => (await calls(page, 'highlight_lines')).every(call => call.to - call.from < 1000)).toBe(true);
});

test('Ctrl+G scrolls to the line', async ({ page }) => {
    const text = Array.from({ length: 3000 }, (_, at) => `line ${at + 1}`).join('\n');
    await show(page, text);
    await editor(page).locator('.scroller').click();
    await page.keyboard.press('Control+g');
    await editor(page).getByLabel('Go to line').fill('2500');
    await editor(page).getByLabel('Go to line').press('Enter');
    await expect(line(page, 2500)).toBeInViewport();
});

test('a click puts the caret there, and typing is drawn there with its highlighting', async ({ page }) => {
    await show(page, 'fn a() {}\n', 'main.rs');
    const end = await pointAt(page, 1, 9);
    await page.mouse.click(end.x + 30, end.y);
    await expect.poll(() => selections(page)).toEqual([[9, 9]]);
    await page.keyboard.type('\nlet b');
    await expect.poll(() => value(page)).toBe('fn a() {}\nlet b\n');
    await expect(line(page, 2)).toHaveText('let b');
    await expect(line(page, 2).locator('.t-keyword')).toHaveText('let');
});

test('Alt+Click adds a caret, and typing goes to every one', async ({ page }) => {
    await show(page, 'one\ntwo\nthree');
    const first = await pointAt(page, 1, 0);
    const third = await pointAt(page, 3, 0);
    await page.mouse.click(first.x, first.y);
    await page.keyboard.down('Alt');
    await page.mouse.click(third.x, third.y);
    await page.keyboard.up('Alt');
    await expect.poll(() => selections(page)).toEqual([[0, 0], [8, 8]]);
    await expect(editor(page).locator('.cursors .caret')).toHaveCount(2);
    await page.keyboard.type('> ');
    await expect.poll(() => value(page)).toBe('> one\ntwo\n> three');
});

test('Alt+Shift+drag selects the same columns on each line', async ({ page }) => {
    await show(page, 'abcd\nefgh\nijkl');
    const from = await pointAt(page, 1, 1);
    const to = await pointAt(page, 3, 3);
    await page.mouse.click(from.x, from.y);
    await page.keyboard.down('Alt');
    await page.keyboard.down('Shift');
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(to.x, to.y, { steps: 4 });
    await page.mouse.up();
    await page.keyboard.up('Shift');
    await page.keyboard.up('Alt');
    await expect.poll(() => selections(page)).toEqual([[1, 3], [6, 8], [11, 13]]);
    await page.keyboard.type('-');
    await expect.poll(() => value(page)).toBe('a-d\ne-h\ni-l');
});

test('dragging selects text, and a double click selects a word', async ({ page }) => {
    await show(page, 'alpha beta gamma');
    const from = await pointAt(page, 1, 0);
    const to = await pointAt(page, 1, 5);
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(to.x, to.y, { steps: 4 });
    await page.mouse.up();
    await expect.poll(() => selections(page)).toEqual([[0, 5]]);
    const beta = await pointAt(page, 1, 8);
    await page.mouse.dblclick(beta.x, beta.y);
    await expect.poll(() => selections(page)).toEqual([[6, 10]]);
});

test('moving the mouse after its button was let go where the page saw no mouseup selects nothing', async ({ page }) => {
    await show(page, 'alpha beta gamma');
    const from = await pointAt(page, 1, 0);
    const to = await pointAt(page, 1, 10);
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    // As when the button is let go outside the window: the page gets no mouseup.
    await page.evaluate(() => window.addEventListener('mouseup', ev => ev.stopImmediatePropagation(), { capture: true, once: true }));
    await page.mouse.up();
    await page.mouse.move(to.x, to.y, { steps: 4 });
    await page.keyboard.type('>');
    await expect.poll(() => value(page)).toBe('>alpha beta gamma');
    await expect.poll(() => selections(page)).toEqual([[1, 1]]);
});

test('long lines wrap to the editor\'s width, and Word Wrap or Alt+Z turns it off and on for every editor', async ({ page }) => {
    const long = Array.from({ length: 24 }, (_, at) => `word${at}`).join(' ');
    await openApp(page);
    await mount(page, '<div><app-code-editor class="one" style="display:flex;height:300px;width:320px"></app-code-editor><app-code-editor class="two" style="display:flex;height:300px;width:320px"></app-code-editor></div>');
    const one = page.locator('app-code-editor.one');
    const two = page.locator('app-code-editor.two');
    for (const el of [one, two]) await el.evaluate((el, text) => el.setValue(text, 'notes.txt'), `${long}\nnext`);
    const rows = el => el.locator('.layer .line[data-line="1"]');
    // On by default: the line is drawn over several rows, which hold all of it, breaking between words.
    await expect.poll(() => rows(one).count()).toBeGreaterThan(2);
    await expect.poll(() => rows(one).allTextContents().then(parts => parts.join(''))).toBe(long);
    await expect.poll(() => rows(one).allTextContents().then(parts => parts.slice(0, -1).every(part => part.endsWith(' ')))).toBe(true);
    // Its number is on its first row only.
    await expect(one.locator('.gutter-row .number', { hasText: /^1$/ })).toHaveCount(1);
    await expect(one.locator('.layer .line[data-line="2"]')).toBeInViewport();
    // Down moves to the line's next row, not the next line.
    await one.locator('.scroller').click({ position: { x: 12, y: 12 } });
    await page.keyboard.press('Control+Home');
    await page.keyboard.press('ArrowDown');
    const second = await rows(one).nth(1).textContent();
    await expect.poll(() => one.evaluate(el => [el.selections[0].head.line, el.selections[0].head.ch])).toEqual([0, long.indexOf(second)]);
    // A click on a later row puts the caret there.
    const third = await rows(one).nth(2).evaluate(row => {
        const box = row.getBoundingClientRect();
        return { x: box.x + 2, y: box.y + box.height / 2, text: row.textContent };
    });
    await page.mouse.click(third.x, third.y);
    await expect.poll(() => one.evaluate(el => [el.selections[0].head.line, el.selections[0].head.ch])).toEqual([0, long.indexOf(third.text)]);
    // Word Wrap turns it off in both editors, and it's remembered.
    await one.getByRole('button', { name: 'Word Wrap' }).click();
    await expect(rows(one)).toHaveCount(1);
    await expect(rows(two)).toHaveCount(1);
    await expect(one.getByRole('button', { name: 'Word Wrap' })).toHaveAttribute('aria-pressed', 'false');
    await expect.poll(() => page.evaluate(() => webui.getData('app-editor-wrap'))).toBe(false);
    // Alt+Z turns it back on.
    await page.keyboard.press('Alt+z');
    await expect.poll(() => rows(two).count()).toBeGreaterThan(2);
    await expect(two.getByRole('button', { name: 'Word Wrap' })).toHaveAttribute('aria-pressed', 'true');
    await expect.poll(() => page.evaluate(() => webui.getData('app-editor-wrap'))).toBe(true);
});

test('the gutter marker folds a block, and its mark in the text opens it', async ({ page }) => {
    await show(page, 'fn a() {\n    one\n    two\n}\nlast', 'main.rs');
    await editor(page).locator('.gutter-row [data-fold="0"]').click();
    await expect(line(page, 2)).toHaveCount(0);
    await expect(line(page, 4)).toBeInViewport();
    await editor(page).locator('.layer .fold-mark').click();
    await expect(line(page, 2)).toBeInViewport();
    await expect(editor(page).locator('.layer .fold-mark')).toHaveCount(0);
});

test('a completion is chosen with the mouse', async ({ page }) => {
    const items = [{ label: 'length', kind: 'method', detail: '', documentation: '', insertText: 'length()', filterText: 'length', sortText: '1' }];
    await openApp(page, { languages: [{ id: 'rust', name: 'Rust', version: '2.1.0', extensions: ['.rs'], command: 'ra', server: '/ra', install: [], update: [] }],
        lsp: { answers: { completion: { items, incomplete: false } } }, appData: { 'app-trusted-projects': ['/repo'] } });
    await mount(page, '<app-code-editor style="display:flex;height:300px"></app-code-editor>');
    await editor(page).evaluate(el => el.setValue('x', 'src/main.rs'));
    await expect.poll(() => editor(page).evaluate(el => el._lsp?.state)).toBe('running');
    const end = await pointAt(page, 1, 1);
    await page.mouse.click(end.x + 20, end.y);
    await page.keyboard.type('.');
    const item = editor(page).locator('.completion .item', { hasText: 'length' });
    await expect(item).toBeInViewport();
    await item.click();
    await expect.poll(() => value(page)).toBe('x.length()');
});

test('a click far down a long file puts the caret on the line clicked, and draws it there', async ({ page }) => {
    // Far enough down that rows placed even a fraction of a pixel off from the rows drawn miss by a line or more.
    const text = Array.from({ length: 3000 }, (_, at) => `line ${at + 1}`).join('\n');
    await show(page, text);
    await editor(page).locator('.scroller').click();
    await page.keyboard.press('Control+g');
    await editor(page).getByLabel('Go to line').fill('2500');
    await editor(page).getByLabel('Go to line').press('Enter');
    for (const number of [2496, 2498, 2500]) {
        const point = await pointAt(page, number, 0);
        await page.mouse.click(point.x + 1, point.y);
        await expect.poll(() => editor(page).evaluate(el => el.selections.map(sel => sel.head.line))).toEqual([number - 1]);
        // The caret drawn is on that line: its middle inside the line's box, as the text is.
        await expect.poll(() => editor(page).evaluate((el, number) => {
            const row = (el.shadowRoot || el).querySelector(`.layer .line[data-line="${number}"]`)?.getBoundingClientRect();
            const caret = (el.shadowRoot || el).querySelector('.cursors .caret.primary')?.getBoundingClientRect();
            if (!row || !caret) return false;
            const center = caret.y + caret.height / 2;
            return center > row.y && center < row.y + row.height;
        }, number)).toBe(true);
    }
});
