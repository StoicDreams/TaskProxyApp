import { test, expect, openApp, mount, calls } from '../support/app.mjs';

// The File Explorer's editor (wc/code-editor.js). The mock backend highlights `fn`, `let`, `const`, `function` and
// `return` as keywords and double-quoted text as strings.
const editor = page => page.locator('app-code-editor');
const area = page => editor(page).locator('textarea');
const findInput = page => editor(page).getByLabel('Find', { exact: true });
const count = page => editor(page).locator('.count');
const caret = page => area(page).evaluate(el => [el.selectionStart, el.selectionEnd]);
const show = async (page, text, path = 'main.rs') => {
    await openApp(page);
    await mount(page, '<app-code-editor style="height:400px"></app-code-editor>');
    await page.locator('app-code-editor').evaluate((el, [text, path]) => el.setValue(text, path), [text, path]);
    await expect(area(page)).toHaveValue(text.replace(/\r\n/g, '\n'));
};

test('the text is drawn with its highlighting, as text', async ({ page }) => {
    await show(page, 'fn main() {\n    let s = "<b>hi</b>";\n}');
    await expect(editor(page).locator('.layer .t-keyword')).toHaveText(['fn', 'let']);
    await expect(editor(page).locator('.layer .t-string')).toHaveText(['"<b>hi</b>"']);
    // The file's text is never read as markup.
    await expect(editor(page).locator('.layer b')).toHaveCount(0);
    await expect(editor(page).locator('.gutter-lines div')).toHaveText(['1', '2', '3']);
    await expect(editor(page).locator('.status')).toContainText('Rust');
});

test('an edit sends only the lines it changed, and draws them again', async ({ page }) => {
    await show(page, 'a\nb\nc');
    await area(page).evaluate(el => {
        el.setRangeText('let x', 2, 3, 'end');
        el.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await expect.poll(async () => (await calls(page, 'highlight_edit')).map(({ fromLine, toLine, lines }) => [fromLine, toLine, lines]))
        .toEqual([[1, 2, ['let x']]]);
    await expect(editor(page).locator('.layer .t-keyword')).toHaveText(['let']);
    await expect.poll(() => editor(page).evaluate(el => el.dirty)).toBe(true);
});

test('changing the text says it changed, and markSaved makes it saved', async ({ page }) => {
    await show(page, 'one');
    await editor(page).evaluate(el => { el._changes = []; el.addEventListener('change', ev => el._changes.push(ev.detail.dirty)); });
    await area(page).fill('two');
    await expect.poll(() => editor(page).evaluate(el => el._changes)).toEqual([true]);
    await editor(page).evaluate(el => el.markSaved());
    await expect.poll(() => editor(page).evaluate(el => [el.dirty, el._changes])).toEqual([false, [true, false]]);
});

test('Ctrl+S asks to save', async ({ page }) => {
    await show(page, 'one');
    await editor(page).evaluate(el => { el._saves = 0; el.addEventListener('save', () => el._saves++); });
    await area(page).press('Control+s');
    await expect.poll(() => editor(page).evaluate(el => el._saves)).toBe(1);
});

test('Find counts the matches and moves between them, with case and regex choices', async ({ page }) => {
    await show(page, 'cat Cat\ncat dog\nCAT');
    await area(page).press('Control+f');
    await findInput(page).fill('cat');
    await expect(count(page)).toHaveText('1 of 4');
    await expect.poll(() => caret(page)).toEqual([0, 3]);
    await findInput(page).press('Enter');
    await expect(count(page)).toHaveText('2 of 4');
    await expect.poll(() => caret(page)).toEqual([4, 7]);
    await findInput(page).press('Shift+Enter');
    await expect(count(page)).toHaveText('1 of 4');
    await editor(page).locator('button.case').click();
    await expect(count(page)).toHaveText('1 of 2');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('c.t\\s');
    await expect(count(page)).toHaveText('1 of 2');
    await findInput(page).fill('(');
    await expect(count(page)).toHaveText('Not a valid pattern');
    await findInput(page).fill('bird');
    await expect(count(page)).toHaveText('No results');
});

test('Replace replaces the match shown, and Replace All every one', async ({ page }) => {
    await show(page, 'a1 a2 a3');
    await area(page).press('Control+h');
    await findInput(page).fill('a');
    await editor(page).getByLabel('Replace with').fill('b');
    await editor(page).locator('button.replace-one').click();
    await expect(area(page)).toHaveValue('b1 a2 a3');
    await expect(count(page)).toHaveText('1 of 2');
    await editor(page).locator('button.replace-all').click();
    await expect(area(page)).toHaveValue('b1 b2 b3');
    await expect(count(page)).toHaveText('Replaced 2');
});

test('Replace All with a regex fills in what it captured', async ({ page }) => {
    await show(page, 'x=1, y=2');
    await area(page).press('Control+h');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('(\\w)=(\\d)');
    await editor(page).getByLabel('Replace with').fill('$2:$1');
    await editor(page).locator('button.replace-all').click();
    await expect(area(page)).toHaveValue('1:x, 2:y');
});

test('Ctrl+G goes to a line', async ({ page }) => {
    await show(page, 'one\ntwo\nthree');
    await area(page).press('Control+g');
    await editor(page).getByLabel('Go to line').fill('3');
    await editor(page).getByLabel('Go to line').press('Enter');
    await expect.poll(() => caret(page)).toEqual([8, 8]);
    await expect(editor(page).locator('.status')).toContainText('Ln 3, Col 1');
});

test('Tab indents the selected lines, and Shift+Tab outdents them, in the file\'s own indent', async ({ page }) => {
    await show(page, 'a\n  b\n    c\nd');
    // Indented in twos, so the editor indents in twos.
    await area(page).evaluate(el => el.setSelectionRange(0, 3));
    await area(page).press('Tab');
    await expect(area(page)).toHaveValue('  a\n    b\n    c\nd');
    await area(page).press('Shift+Tab');
    await expect(area(page)).toHaveValue('a\n  b\n    c\nd');
    await area(page).evaluate(el => el.setSelectionRange(14, 14));
    await area(page).press('Tab');
    await expect(area(page)).toHaveValue('a\n  b\n    c\nd  ');
});

test('Enter keeps the indent, and adds one after an opening bracket', async ({ page }) => {
    await show(page, '\tif (x) {');
    await area(page).evaluate(el => el.setSelectionRange(el.value.length, el.value.length));
    await area(page).press('Enter');
    await expect(area(page)).toHaveValue('\tif (x) {\n\t\t');
});

test('the bracket matching the one by the caret is marked', async ({ page }) => {
    await show(page, 'f(a[1])');
    await area(page).evaluate(el => {
        el.focus();
        el.setSelectionRange(2, 2);
        el.dispatchEvent(new Event('select'));
    });
    await expect(editor(page).locator('.marks .bracket')).toHaveCount(2);
    await expect.poll(() => editor(page).locator('.marks .bracket').evaluateAll(boxes => boxes.map(box => box.dataset.offset))).toEqual(['1', '6']);
});

test('read only, the text can be found in but not changed', async ({ page }) => {
    await show(page, 'a b a');
    await editor(page).evaluate(el => { el.readOnly = true; });
    await expect(area(page)).toHaveAttribute('readonly', '');
    await area(page).press('Control+h');
    await expect(editor(page).locator('.replace-row')).toBeHidden();
    await findInput(page).fill('a');
    await expect(count(page)).toHaveText('1 of 2');
});

test('a document is closed in the backend when the editor goes', async ({ page }) => {
    await show(page, 'one');
    await expect.poll(async () => (await calls(page, 'highlight_open')).length).toBe(1);
    const [{ docId }] = await calls(page, 'highlight_open');
    await editor(page).evaluate(el => el.remove());
    await expect.poll(() => calls(page, 'highlight_close')).toEqual([{ docId }]);
});

test('Tab with a few characters selected indents the line and keeps them selected', async ({ page }) => {
    await show(page, 'let value = 1;');
    await area(page).evaluate(el => el.setSelectionRange(4, 9));
    await area(page).press('Tab');
    await expect(area(page)).toHaveValue('    let value = 1;');
    await expect.poll(async () => {
        const [start, end] = await caret(page);
        return (await area(page).inputValue()).slice(start, end);
    }).toBe('value');
    await area(page).press('Shift+Tab');
    await expect(area(page)).toHaveValue('let value = 1;');
    await expect.poll(() => caret(page)).toEqual([4, 9]);
});

test('Replace with a regex that looks around the match replaces it', async ({ page }) => {
    await show(page, 'foobar foobaz');
    await area(page).press('Control+h');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('foo(?=bar)');
    await expect(count(page)).toHaveText('1 of 1');
    await editor(page).getByLabel('Replace with').fill('X');
    await editor(page).locator('button.replace-one').click();
    await expect(area(page)).toHaveValue('Xbar foobaz');
    await findInput(page).fill('(?<=X)(b)ar');
    await editor(page).getByLabel('Replace with').fill('$1ee');
    await editor(page).locator('button.replace-one').click();
    await expect(area(page)).toHaveValue('Xbee foobaz');
});

test('marked saved with the text that was sent, what was typed since is still a change', async ({ page }) => {
    await show(page, 'one');
    await area(page).fill('two');
    await area(page).fill('three');
    await editor(page).evaluate(el => el.markSaved('two'));
    await expect.poll(() => editor(page).evaluate(el => el.dirty)).toBe(true);
    await area(page).fill('two');
    await expect.poll(() => editor(page).evaluate(el => el.dirty)).toBe(false);
});

test('a long file asks for its highlighting once, then waits', async ({ page }) => {
    await page.clock.install();
    await show(page, Array.from({ length: 3000 }, (_, at) => `let line${at} = ${at};`).join('\n'));
    await page.clock.runFor(200);
    await expect(editor(page).locator('.layer .t-keyword').first()).toHaveText('let');
    const asked = (await calls(page, 'highlight_lines')).length;
    expect(asked).toBeGreaterThan(0);
    await page.clock.runFor(2000);
    await expect.poll(async () => (await calls(page, 'highlight_lines')).length).toBe(asked);
});

test('edits reach the backend one at a time, in the order they were made', async ({ page }) => {
    await show(page, 'a');
    await expect.poll(async () => (await calls(page, 'highlight_open')).length).toBe(1);
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const edit = handlers.highlight_edit;
        window.__heldEdits = [];
        handlers.highlight_edit = args => new Promise(resolve => window.__heldEdits.push(() => resolve(edit(args))));
    });
    const type = text => area(page).evaluate((el, text) => {
        el.setRangeText(text, el.value.length, el.value.length, 'end');
        el.dispatchEvent(new Event('input', { bubbles: true }));
    }, text);
    await type('b');
    await type('c');
    await expect.poll(() => page.evaluate(() => window.__heldEdits.length)).toBe(1);
    await page.evaluate(() => window.__heldEdits.shift()());
    await expect.poll(() => page.evaluate(() => window.__heldEdits.length)).toBe(1);
    await page.evaluate(() => window.__heldEdits.shift()());
    await expect.poll(async () => (await calls(page, 'highlight_edit')).map(call => call.lines)).toEqual([['ab'], ['abc']]);
});

test('an edit the backend refuses leaves the text drawn plain', async ({ page }) => {
    await show(page, 'fn a() {}');
    await expect(editor(page).locator('.layer .t-keyword')).toHaveText(['fn']);
    await page.evaluate(() => { window.__backend.handlers.highlight_edit = () => { throw 'Highlighting: The text is too large to highlight.'; }; });
    await area(page).fill('fn b() {}');
    await expect(editor(page).locator('.layer .line[data-line="1"]')).toHaveText('fn b() {}');
    await expect(editor(page).locator('.layer .t-keyword')).toHaveCount(0);
});

test('Replace All replaces what Find counts, and says how many', async ({ page }) => {
    await show(page, 'xx a x');
    await area(page).press('Control+h');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('x*');
    await expect(count(page)).toHaveText('1 of 2');
    await editor(page).getByLabel('Replace with').fill('[$&]');
    await editor(page).locator('button.replace-all').click();
    await expect(area(page)).toHaveValue('[xx] a [x]');
    await expect(count(page)).toHaveText('Replaced 2');
});

test('edits found from the selection keep the lines, where each starts, and the widest one, as the whole text has them', async ({ page }) => {
    await show(page, 'one\n\ttwo\nthree three\nfour');
    // As typing does: the selection before, then the change, then the input event.
    const edits = [
        [4, 4, 'X'], [0, 3, 'first line here'], [5, 10, ''], [3, 3, '\nnew\nlines\n'], [0, 0, 'a much much longer line than the rest\n'],
        [12, 40, 'cut'], [0, 9999, 'all\nreplaced'], [3, 4, ''], [3, 3, '\n'],
    ];
    const result = await editor(page).evaluate((el, edits) => {
        const area = el._area;
        const problems = [];
        for (const [from, to, text] of edits) {
            const end = Math.min(to, area.value.length);
            area.setSelectionRange(Math.min(from, end), end);
            area.dispatchEvent(new InputEvent('beforeinput', { bubbles: true, inputType: 'insertText', data: text }));
            area.setRangeText(text, Math.min(from, end), end, 'end');
            area.dispatchEvent(new Event('input', { bubbles: true }));
            const lines = area.value.split('\n');
            if (JSON.stringify(el._lines) !== JSON.stringify(lines)) problems.push(['lines', from, to, text, el._lines, lines]);
            let at = 0;
            const starts = lines.map(line => { const start = at; at += line.length + 1; return start; });
            if (JSON.stringify(el._starts) !== JSON.stringify(starts)) problems.push(['starts', from, to, text]);
            const widest = Math.max(...lines.map(line => line.replace(/\t/g, '    ').length));
            if (el._longest.width !== widest) problems.push(['widest', from, to, text, el._longest.width, widest]);
        }
        return problems;
    }, edits);
    expect(result).toEqual([]);
    // Rust was told each edit as the lines it replaced, which leaves it with the same lines.
    await expect.poll(async () => {
        const lines = 'one\n\ttwo\nthree three\nfour'.split('\n');
        for (const { fromLine, toLine, lines: replaced } of await calls(page, 'highlight_edit')) lines.splice(fromLine, toLine - fromLine, ...replaced);
        return lines.join('\n');
    }).toBe(await area(page).inputValue());
});
