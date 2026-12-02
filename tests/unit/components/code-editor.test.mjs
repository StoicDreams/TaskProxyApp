import { test, expect, openApp, mount, calls, emit } from '../support/app.mjs';

// The File Explorer's editor (wc/code-editor.js). The mock backend highlights `fn`, `let`, `const`, `function` and
// `return` as keywords and double-quoted text as strings. The editor keeps its own text and selections; typing reaches
// it through its hidden input, as a browser's does.
const editor = page => page.locator('app-code-editor');
const input = page => editor(page).locator('textarea.input');
const findInput = page => editor(page).getByLabel('Find', { exact: true });
const count = page => editor(page).locator('.count');
const value = page => editor(page).evaluate(el => el.value);
/** The selections as [anchor, head] offsets in the text, the primary one last. */
const selections = page => editor(page).evaluate(el => el.selections.map(sel => [el.offsetOf(sel.anchor), el.offsetOf(sel.head)]));
/** Sets the selections from [anchor, head] offsets, or a single offset for a caret. */
const select = (page, ...ranges) => editor(page).evaluate((el, ranges) => {
    el.focus();
    el.setSelections(ranges.map(range => Array.isArray(range)
        ? { anchor: el.posOf(range[0]), head: el.posOf(range[1]) }
        : { anchor: el.posOf(range), head: el.posOf(range) }));
}, ranges);
const type = (page, text) => input(page).fill(text);
const press = (page, key) => input(page).press(key);
const shownLines = page => editor(page).locator('.layer .line').evaluateAll(lines => lines.map(line => line.dataset.line));
const clipboard = (page, type, text) => input(page).evaluate((el, [type, text]) => {
    let copied = '';
    const ev = new Event(type, { bubbles: true, cancelable: true });
    ev.clipboardData = { getData: () => text, setData: (_, data) => { copied = data; } };
    el.dispatchEvent(ev);
    return copied;
}, [type, text]);
const show = async (page, text, path = 'main.rs') => {
    await openApp(page);
    await mount(page, '<app-code-editor style="height:400px"></app-code-editor>');
    await editor(page).evaluate((el, [text, path]) => el.setValue(text, path), [text, path]);
    await expect.poll(() => value(page)).toBe(text.replace(/\r\n/g, '\n'));
};

test('the text is drawn with its highlighting, as text', async ({ page }) => {
    await show(page, 'fn main() {\n    let s = "<b>hi</b>";\n}');
    await expect(editor(page).locator('.layer .t-keyword')).toHaveText(['fn', 'let']);
    await expect(editor(page).locator('.layer .t-string')).toHaveText(['"<b>hi</b>"']);
    // The file's text is never read as markup.
    await expect(editor(page).locator('.layer b')).toHaveCount(0);
    await expect(editor(page).locator('.gutter-row .number')).toHaveText(['1', '2', '3']);
    await expect(editor(page).locator('.status')).toContainText('Rust');
});

test('typing replaces the selection, and sends only the lines it changed', async ({ page }) => {
    await show(page, 'a\nb\nc');
    await select(page, [2, 3]);
    await type(page, 'let x');
    await expect.poll(() => value(page)).toBe('a\nlet x\nc');
    await expect.poll(async () => (await calls(page, 'highlight_edit')).map(({ fromLine, toLine, lines }) => [fromLine, toLine, lines]))
        .toEqual([[1, 2, ['let x']]]);
    await expect(editor(page).locator('.layer .t-keyword')).toHaveText(['let']);
    await expect.poll(() => selections(page)).toEqual([[7, 7]]);
    await expect.poll(() => editor(page).evaluate(el => el.dirty)).toBe(true);
});

test('changing the text says it changed, and markSaved makes it saved', async ({ page }) => {
    await show(page, 'one');
    await editor(page).evaluate(el => { el._changes = []; el.addEventListener('change', ev => el._changes.push(ev.detail.dirty)); });
    await press(page, 'Control+a');
    await type(page, 'two');
    await expect.poll(() => editor(page).evaluate(el => el._changes)).toEqual([true]);
    await editor(page).evaluate(el => el.markSaved());
    await expect.poll(() => editor(page).evaluate(el => [el.dirty, el._changes])).toEqual([false, [true, false]]);
});

test('Ctrl+S asks to save', async ({ page }) => {
    await show(page, 'one');
    await editor(page).evaluate(el => { el._saves = 0; el.addEventListener('save', () => el._saves++); });
    await press(page, 'Control+s');
    await expect.poll(() => editor(page).evaluate(el => el._saves)).toBe(1);
});

test('typing at several carets types at each, and one undo takes it all back', async ({ page }) => {
    await show(page, 'one\ntwo\nthree');
    await select(page, 0, 4, 8);
    await type(page, '- ');
    await expect.poll(() => value(page)).toBe('- one\n- two\n- three');
    await expect.poll(() => selections(page)).toEqual([[2, 2], [8, 8], [14, 14]]);
    await expect(editor(page).locator('.cursors .caret')).toHaveCount(3);
    await expect(editor(page).locator('.status')).toContainText('3 selections');
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('one\ntwo\nthree');
    await expect.poll(() => selections(page)).toEqual([[0, 0], [4, 4], [8, 8]]);
    await press(page, 'Control+y');
    await expect.poll(() => value(page)).toBe('- one\n- two\n- three');
});

test('several carets on one line each type and delete in their own place', async ({ page }) => {
    await show(page, 'a,b,c');
    await select(page, 1, 3);
    await type(page, '\n');
    await expect.poll(() => value(page)).toBe('a\n,b\n,c');
    await press(page, 'Backspace');
    await expect.poll(() => value(page)).toBe('a,b,c');
    await expect.poll(() => selections(page)).toEqual([[1, 1], [3, 3]]);
    await press(page, 'Delete');
    await expect.poll(() => value(page)).toBe('abc');
});

test('words deleted at two carets in the same word are deleted once', async ({ page }) => {
    await show(page, 'say hello there');
    await select(page, 6, 8);
    await press(page, 'Control+Backspace');
    await expect.poll(() => value(page)).toBe('say o there');
    await expect.poll(() => selections(page)).toEqual([[4, 4]]);
});

test('typing a word is one step for undo', async ({ page }) => {
    await show(page, '');
    // Time stands still, so the keys count as typed together however busy the machine is.
    await page.clock.install();
    await page.clock.pauseAt(await page.evaluate(() => Date.now()) + 100);
    await select(page, 0);
    for (const key of ['a', 'b', 'c', ' ', 'd']) await press(page, key);
    await expect.poll(() => value(page)).toBe('abc d');
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('abc ');
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('abc');
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('');
    await press(page, 'Control+Shift+z');
    await expect.poll(() => value(page)).toBe('abc');
});

test('Ctrl+D selects the word, then adds the next match of it', async ({ page }) => {
    await show(page, 'foo bar foo baz foo');
    await select(page, 1);
    await press(page, 'Control+d');
    await expect.poll(() => selections(page)).toEqual([[0, 3]]);
    await press(page, 'Control+d');
    await expect.poll(() => selections(page)).toEqual([[0, 3], [8, 11]]);
    await type(page, 'X');
    await expect.poll(() => value(page)).toBe('X bar X baz foo');
});

test('Ctrl+D wraps round to the start, and stops once every match is selected', async ({ page }) => {
    await show(page, 'ab ab ab');
    await select(page, [3, 5]);
    await press(page, 'Control+d');
    await press(page, 'Control+d');
    await expect.poll(() => selections(page)).toEqual([[3, 5], [6, 8], [0, 2]]);
    await press(page, 'Control+d');
    await expect.poll(async () => (await selections(page)).length).toBe(3);
});

test('Ctrl+Shift+L selects every match, and Escape goes back to one caret', async ({ page }) => {
    await show(page, 'let a = a + a;');
    await select(page, [4, 5]);
    await press(page, 'Control+Shift+l');
    await expect.poll(() => selections(page)).toEqual([[4, 5], [8, 9], [12, 13]]);
    await type(page, 'b');
    await expect.poll(() => value(page)).toBe('let b = b + b;');
    await press(page, 'Escape');
    await expect.poll(async () => (await selections(page)).length).toBe(1);
});

test('Ctrl+Alt+Down adds a caret on the line below, at the same column', async ({ page }) => {
    await show(page, 'abcd\nab\nabcd');
    await select(page, 3);
    await press(page, 'Control+Alt+ArrowDown');
    await expect.poll(() => selections(page)).toEqual([[3, 3], [7, 7]]);
    await press(page, 'Control+Alt+ArrowDown');
    // The column it was asked for is kept across the short line.
    await expect.poll(() => selections(page)).toEqual([[3, 3], [7, 7], [11, 11]]);
    await type(page, '|');
    await expect.poll(() => value(page)).toBe('abc|d\nab|\nabc|d');
});

test('a column selection selects the same columns on each line', async ({ page }) => {
    await show(page, 'abcd\nefgh\nijkl');
    await editor(page).evaluate(el => el.selectColumns(el.posOf(1), el.posOf(13)));
    await expect.poll(() => selections(page)).toEqual([[1, 3], [6, 8], [11, 13]]);
    await press(page, 'Delete');
    await expect.poll(() => value(page)).toBe('ad\neh\nil');
});

test('pasting as many lines as there are carets puts one at each', async ({ page }) => {
    await show(page, 'a\nb');
    await select(page, 1, 3);
    await clipboard(page, 'paste', '1\n2');
    await expect.poll(() => value(page)).toBe('a1\nb2');
    await clipboard(page, 'paste', 'x');
    await expect.poll(() => value(page)).toBe('a1x\nb2x');
});

test('copying with no selection copies the line, and pasting it puts it above', async ({ page }) => {
    await show(page, 'one\ntwo');
    await select(page, 5);
    const copied = await clipboard(page, 'copy');
    expect(copied).toBe('two\n');
    await clipboard(page, 'paste', copied);
    await expect.poll(() => value(page)).toBe('one\ntwo\ntwo');
    await expect.poll(() => selections(page)).toEqual([[9, 9]]);
});

test('cutting with no selection cuts the whole line', async ({ page }) => {
    await show(page, 'one\ntwo\nthree');
    await select(page, 5);
    await expect.poll(() => clipboard(page, 'cut')).toBe('two\n');
    await expect.poll(() => value(page)).toBe('one\nthree');
});

test('Ctrl+Shift+[ folds the block at the caret, and Ctrl+Shift+] opens it', async ({ page }) => {
    await show(page, 'fn a() {\n    one\n    two\n}\nlast');
    await expect(editor(page).locator('.gutter-row [data-fold="0"]')).toHaveCount(1);
    await select(page, 12);
    await press(page, 'Control+Shift+[');
    // The closing bracket's line stays in view.
    await expect.poll(() => shownLines(page)).toEqual(['1', '4', '5']);
    await expect(editor(page).locator('.layer .fold-mark')).toHaveCount(1);
    await expect.poll(() => selections(page)).toEqual([[8, 8]]);
    await press(page, 'Control+Shift+]');
    await expect.poll(() => shownLines(page)).toEqual(['1', '2', '3', '4', '5']);
});

test('a folded block opens when a caret goes inside it, or an edit reaches it', async ({ page }) => {
    await show(page, 'if x:\n    one\n    two\nend');
    await editor(page).evaluate(el => el.fold(0));
    await expect.poll(() => shownLines(page)).toEqual(['1', '4']);
    await press(page, 'Control+g');
    await editor(page).getByLabel('Go to line').fill('2');
    await editor(page).getByLabel('Go to line').press('Enter');
    await expect.poll(() => shownLines(page)).toEqual(['1', '2', '3', '4']);
    await editor(page).evaluate(el => el.fold(0));
    await select(page, [3, 10]);
    await type(page, 'X');
    await expect.poll(() => value(page)).toBe('if Xone\n    two\nend');
    await expect.poll(() => shownLines(page)).toEqual(['1', '2', '3']);
});

test('the gutter folds and opens a block, and moving down steps over a folded one', async ({ page }) => {
    await show(page, 'a {\n  b\n  c\n}\nd');
    await editor(page).locator('.gutter-row [data-fold="0"]').click();
    await expect.poll(() => shownLines(page)).toEqual(['1', '4', '5']);
    await expect.poll(() => editor(page).evaluate(el => el.folds)).toEqual([{ start: 0, end: 2 }]);
    await select(page, 1);
    await press(page, 'ArrowDown');
    await expect.poll(() => selections(page)).toEqual([[13, 13]]);
    await editor(page).locator('.gutter-row [data-fold="0"]').click();
    await expect.poll(() => shownLines(page)).toEqual(['1', '2', '3', '4', '5']);
});

test('Ctrl+K Ctrl+0 folds every block, and Ctrl+K Ctrl+J opens them all', async ({ page }) => {
    await show(page, 'a {\n  b {\n    c\n  }\n}\nd {\n  e\n}');
    await select(page, 0);
    await press(page, 'Control+k');
    await press(page, 'Control+0');
    await expect.poll(() => shownLines(page)).toEqual(['1', '5', '6', '8']);
    await press(page, 'Control+k');
    await press(page, 'Control+j');
    await expect.poll(async () => (await shownLines(page)).length).toBe(8);
});

test('lines added above a fold move it with them', async ({ page }) => {
    await show(page, 'x\na {\n  b\n}');
    await editor(page).evaluate(el => el.fold(1));
    await select(page, 1);
    await type(page, '\nnew');
    await expect.poll(() => editor(page).evaluate(el => el.folds)).toEqual([{ start: 2, end: 3 }]);
    await expect.poll(() => shownLines(page)).toEqual(['1', '2', '3', '5']);
});

test('Find counts the matches and moves between them, with case and regex choices', async ({ page }) => {
    await show(page, 'cat Cat\ncat dog\nCAT');
    await press(page, 'Control+f');
    await findInput(page).fill('cat');
    await expect(count(page)).toHaveText('1 of 4');
    await expect.poll(() => selections(page)).toEqual([[0, 3]]);
    await findInput(page).press('Enter');
    await expect(count(page)).toHaveText('2 of 4');
    await expect.poll(() => selections(page)).toEqual([[4, 7]]);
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

test('Replace replaces the match shown, and Replace All every one in one undo', async ({ page }) => {
    await show(page, 'a1 a2 a3');
    await press(page, 'Control+h');
    await findInput(page).fill('a');
    await editor(page).getByLabel('Replace with').fill('b');
    await editor(page).locator('button.replace-one').click();
    await expect.poll(() => value(page)).toBe('b1 a2 a3');
    await expect(count(page)).toHaveText('1 of 2');
    await editor(page).locator('button.replace-all').click();
    await expect.poll(() => value(page)).toBe('b1 b2 b3');
    await expect(count(page)).toHaveText('Replaced 2');
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('b1 a2 a3');
});

test('Replace All with a regex fills in what it captured', async ({ page }) => {
    await show(page, 'x=1, y=2');
    await press(page, 'Control+h');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('(\\w)=(\\d)');
    await editor(page).getByLabel('Replace with').fill('$2:$1');
    await editor(page).locator('button.replace-all').click();
    await expect.poll(() => value(page)).toBe('1:x, 2:y');
});

test('Replace with a regex that looks around the match replaces it', async ({ page }) => {
    await show(page, 'foobar foobaz');
    await press(page, 'Control+h');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('foo(?=bar)');
    await expect(count(page)).toHaveText('1 of 1');
    await editor(page).getByLabel('Replace with').fill('X');
    await editor(page).locator('button.replace-one').click();
    await expect.poll(() => value(page)).toBe('Xbar foobaz');
    await findInput(page).fill('(?<=X)(b)ar');
    await editor(page).getByLabel('Replace with').fill('$1ee');
    await editor(page).locator('button.replace-one').click();
    await expect.poll(() => value(page)).toBe('Xbee foobaz');
});

test('Replace All replaces what Find counts, and says how many', async ({ page }) => {
    await show(page, 'xx a x');
    await press(page, 'Control+h');
    await editor(page).locator('button.regex').click();
    await findInput(page).fill('x*');
    await expect(count(page)).toHaveText('1 of 2');
    await editor(page).getByLabel('Replace with').fill('[$&]');
    await editor(page).locator('button.replace-all').click();
    await expect.poll(() => value(page)).toBe('[xx] a [x]');
    await expect(count(page)).toHaveText('Replaced 2');
});

test('Ctrl+G goes to a line', async ({ page }) => {
    await show(page, 'one\ntwo\nthree');
    await press(page, 'Control+g');
    await editor(page).getByLabel('Go to line').fill('3');
    await editor(page).getByLabel('Go to line').press('Enter');
    await expect.poll(() => selections(page)).toEqual([[8, 8]]);
    await expect(editor(page).locator('.status')).toContainText('Ln 3, Col 1');
});

test('Tab indents the selected lines, and Shift+Tab outdents them, in the file\'s own indent', async ({ page }) => {
    await show(page, 'a\n  b\n    c\nd');
    // Indented in twos, so the editor indents in twos.
    await select(page, [0, 3]);
    await press(page, 'Tab');
    await expect.poll(() => value(page)).toBe('  a\n    b\n    c\nd');
    await press(page, 'Shift+Tab');
    await expect.poll(() => value(page)).toBe('a\n  b\n    c\nd');
    await select(page, 14);
    await press(page, 'Tab');
    await expect.poll(() => value(page)).toBe('a\n  b\n    c\nd  ');
});

test('Tab with a few characters selected indents the line and keeps them selected', async ({ page }) => {
    await show(page, 'let value = 1;');
    await select(page, [4, 9]);
    await press(page, 'Tab');
    await expect.poll(() => value(page)).toBe('    let value = 1;');
    await expect.poll(() => selections(page)).toEqual([[8, 13]]);
    await press(page, 'Shift+Tab');
    await expect.poll(() => value(page)).toBe('let value = 1;');
    await expect.poll(() => selections(page)).toEqual([[4, 9]]);
});

test('Enter keeps the indent, and adds one after an opening bracket', async ({ page }) => {
    await show(page, '\tif (x) {');
    await select(page, 9);
    await press(page, 'Enter');
    await expect.poll(() => value(page)).toBe('\tif (x) {\n\t\t');
});

test('a closing bracket typed before the same one steps over it', async ({ page }) => {
    await show(page, 'f()');
    await select(page, 2);
    await type(page, ')');
    await expect.poll(() => value(page)).toBe('f()');
    await expect.poll(() => selections(page)).toEqual([[3, 3]]);
});

test('the arrows, Home and End move the carets, and Shift extends the selection', async ({ page }) => {
    await show(page, '    word other\nnext');
    await select(page, 9);
    await press(page, 'Home');
    await expect.poll(() => selections(page)).toEqual([[4, 4]]);
    await press(page, 'Home');
    await expect.poll(() => selections(page)).toEqual([[0, 0]]);
    await press(page, 'End');
    await expect.poll(() => selections(page)).toEqual([[14, 14]]);
    await press(page, 'Control+ArrowLeft');
    await expect.poll(() => selections(page)).toEqual([[9, 9]]);
    await press(page, 'Shift+ArrowRight');
    await expect.poll(() => selections(page)).toEqual([[9, 10]]);
    await press(page, 'ArrowLeft');
    await expect.poll(() => selections(page)).toEqual([[9, 9]]);
    await press(page, 'Control+End');
    await expect.poll(() => selections(page)).toEqual([[19, 19]]);
});

test('the bracket matching the one by the caret is marked', async ({ page }) => {
    await show(page, 'f(a[1])');
    await select(page, 2);
    await expect(editor(page).locator('.marks .bracket')).toHaveCount(2);
    await expect.poll(() => editor(page).locator('.marks .bracket').evaluateAll(boxes => boxes.map(box => box.dataset.offset))).toEqual(['1', '6']);
});

test('read only, the text can be found in but not changed', async ({ page }) => {
    await show(page, 'a b a');
    await editor(page).evaluate(el => { el.readOnly = true; });
    await expect(input(page)).toHaveAttribute('readonly', '');
    await select(page, 0);
    await press(page, 'Delete');
    await press(page, 'Control+h');
    await expect(editor(page).locator('.replace-row')).toBeHidden();
    await findInput(page).fill('a');
    await expect(count(page)).toHaveText('1 of 2');
    await expect.poll(() => value(page)).toBe('a b a');
});

test('a document is closed in the backend when the editor goes', async ({ page }) => {
    await show(page, 'one');
    await expect.poll(async () => (await calls(page, 'highlight_open')).length).toBe(1);
    const [{ docId }] = await calls(page, 'highlight_open');
    await editor(page).evaluate(el => el.remove());
    await expect.poll(() => calls(page, 'highlight_close')).toEqual([{ docId }]);
});

test('marked saved with the text that was sent, what was typed since is still a change', async ({ page }) => {
    await show(page, 'one');
    await press(page, 'Control+a');
    await type(page, 'two');
    await press(page, 'Control+a');
    await type(page, 'three');
    await editor(page).evaluate(el => el.markSaved('two'));
    await expect.poll(() => editor(page).evaluate(el => el.dirty)).toBe(true);
    await press(page, 'Control+a');
    await type(page, 'two');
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
    await select(page, 1);
    await press(page, 'b');
    await press(page, 'c');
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
    await select(page, [3, 4]);
    await type(page, 'b');
    await expect(editor(page).locator('.layer .line[data-line="1"]')).toHaveText('fn b() {}');
    await expect(editor(page).locator('.layer .t-keyword')).toHaveCount(0);
});

test('edits at many carets, undone and done again, leave the backend with the same lines as the editor', async ({ page }) => {
    const start = 'one\n\ttwo\nthree three\nfour';
    await show(page, start);
    const steps = [
        [[0, 4, 9], '\n'], [[2, 7], 'XY'], [[[0, 6], [10, 14]], ''], [[1, 3, 5], 'a\nb'], [[0], 'top\n'],
    ];
    for (const [ranges, text] of steps) {
        await select(page, ...ranges);
        if (text) await type(page, text);
        else await press(page, 'Delete');
    }
    const typed = await value(page);
    for (let undo = 0; undo < steps.length; undo++) await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe(start);
    for (let redo = 0; redo < steps.length; redo++) await press(page, 'Control+y');
    await expect.poll(() => value(page)).toBe(typed);
    // Rust was told each edit as the lines it replaced, which leaves it with the same lines.
    await expect.poll(async () => {
        const lines = start.split('\n');
        for (const { fromLine, toLine, lines: replaced } of await calls(page, 'highlight_edit')) lines.splice(fromLine, toLine - fromLine, ...replaced);
        return lines.join('\n');
    }).toBe(typed);
});

/* ---- With a language server: the mock backend's, for files a Rust pack covers ---- */

const rustPack = { id: 'rust', name: 'Rust', version: '2.1.0', extensions: ['.rs'], command: 'rust-analyzer', server: '/bin/rust-analyzer', install: [], update: [] };
const withServer = async (page, text, lsp = {}, { trusted = true } = {}) => {
    await openApp(page, { languages: [rustPack], lsp, appData: { 'app-trusted-projects': trusted ? ['/repo'] : [] } });
    await mount(page, '<app-code-editor style="height:400px"></app-code-editor>');
    await editor(page).evaluate((el, text) => el.setValue(text, 'src/main.rs'), text);
    await expect.poll(() => editor(page).evaluate(el => el._lsp?.state)).toBe(trusted ? 'running' : 'untrusted');
};
const serverText = page => page.evaluate(() => window.__backend.lsp.docs['src/main.rs']?.join('\n'));

test('a file a language pack covers opens with its server, which is kept in step with each edit', async ({ page }) => {
    await withServer(page, 'fn a() {}\nlet b;');
    await expect.poll(() => serverText(page)).toBe('fn a() {}\nlet b;');
    await expect(editor(page).locator('.status')).toContainText('Rust language server');
    await select(page, 10, 0);
    await type(page, '// ');
    await select(page, [13, 19]);
    await press(page, 'Delete');
    await expect.poll(() => serverText(page)).toBe(await value(page));
    await editor(page).evaluate(el => el.remove());
    await expect.poll(() => calls(page, 'lsp_close')).toEqual([{ path: 'src/main.rs' }]);
});

test('in a project that isn\'t trusted, no server starts', async ({ page }) => {
    await withServer(page, 'fn a() {}', {}, { trusted: false });
    await expect.poll(() => serverText(page)).toBe(undefined);
    await expect(editor(page).locator('.status')).not.toContainText('language server');
});

test('completion shows after a trigger character, narrows as a word is typed, and Enter puts it in', async ({ page }) => {
    const items = [
        { label: 'length', kind: 'method', detail: 'fn length(&self) -> usize', documentation: '', insertText: 'length()', filterText: 'length', sortText: '1' },
        { label: 'last', kind: 'method', detail: '', documentation: '', insertText: 'last()', filterText: 'last', sortText: '2' },
        { label: 'iter', kind: 'method', detail: '', documentation: '', insertText: 'iter()', filterText: 'iter', sortText: '3' },
    ];
    await withServer(page, 'x', { answers: { completion: { items, incomplete: false } } });
    await select(page, 1);
    await press(page, '.');
    const list = editor(page).locator('.completion');
    await expect(list.locator('.item .label')).toHaveText(['length', 'last', 'iter']);
    await press(page, 'l');
    await press(page, 'e');
    await expect(list.locator('.item .label')).toHaveText(['length']);
    await press(page, 'Enter');
    await expect.poll(() => value(page)).toBe('x.length()');
    await expect(list).toBeHidden();
    // Ctrl+Space asks again, and Escape closes the list.
    await press(page, 'Control+ ');
    await expect(list.locator('.item')).toHaveCount(3);
    await press(page, 'Escape');
    await expect(list).toBeHidden();
});

test('signature help shows the call\'s parameters, the one being typed in bold', async ({ page }) => {
    await withServer(page, 'add', { answers: { signatureHelp: { label: 'fn add(a: u32, b: u32) -> u32', documentation: 'Adds them.', parameters: [[7, 13], [15, 21]], active: 0 } } });
    await select(page, 3);
    await type(page, '(');
    const help = editor(page).locator('.signature');
    await expect(help).toBeVisible();
    await expect(help.locator('strong')).toHaveText('a: u32');
    await expect(help.locator('.doc')).toHaveText('Adds them.');
    await type(page, ')');
    await expect(help).toBeHidden();
});

test('errors and warnings are drawn under their text, counted, and shown on hover with the server\'s help', async ({ page }) => {
    await withServer(page, 'fn a() {}\nlet b;', { answers: { hover: { text: '```rust\nfn a()\n```\nMakes an a.' } } });
    await emit(page, 'lsp-diagnostics', { root: '/repo', path: 'src/main.rs', diagnostics: [
        { line: 0, ch: 3, endLine: 0, endCh: 4, severity: 'error', message: 'a is wrong', source: 'rustc', code: 'E1' },
        { line: 1, ch: 4, endLine: 1, endCh: 5, severity: 'warning', message: 'unused b', source: '', code: '' },
    ] });
    await expect(editor(page).locator('.decorations .squiggle.error')).toHaveCount(1);
    await expect(editor(page).locator('.decorations .squiggle.warning')).toHaveCount(1);
    await expect(editor(page).locator('.ruler .ruler-mark')).toHaveCount(2);
    await expect(editor(page).locator('.status')).toContainText('1 error · 1 warning');
    // jsdom has no sizes, so the editor's default line (20px) and character (8px) place the point over the `a`.
    await editor(page).evaluate(el => el.hoverAt(8 + 3 * 8 + 2, 8 + 10));
    await expect(editor(page).locator('.hover > div')).toHaveText(['Error: a is wrong (rustc)', 'fn a()\nMakes an a.']);
    // A line added above moves them with their lines.
    await select(page, 0);
    await type(page, '\n');
    await expect.poll(() => editor(page).locator('.decorations .squiggle').evaluateAll(marks => marks.map(mark => mark.dataset.line))).toEqual(['1', '2']);
});

test('F12 goes to the definition, in this file or by asking the page for another', async ({ page }) => {
    await withServer(page, 'fn a() {}\na();', { answers: { definition: { locations: [{ path: 'src/main.rs', line: 0, ch: 3, endLine: 0, endCh: 4 }], outside: 0 } } });
    await select(page, 11);
    await press(page, 'F12');
    await expect.poll(() => selections(page)).toEqual([[3, 4]]);
    await page.evaluate(() => { window.__backend.lsp.answers.definition = { locations: [{ path: 'src/lib.rs', line: 4, ch: 1, endLine: 4, endCh: 2 }], outside: 0 }; });
    await editor(page).evaluate(el => { el._went = []; el.addEventListener('navigate', ev => { ev.preventDefault(); el._went.push([ev.detail.path, ev.detail.line, ev.detail.from.line]); }); });
    await press(page, 'F12');
    await expect.poll(() => editor(page).evaluate(el => el._went)).toEqual([['src/lib.rs', 4, 0]]);
    await page.evaluate(() => { window.__backend.lsp.answers.definition = { locations: [], outside: 1 }; });
    await press(page, 'F12');
    await expect(editor(page).locator('.status')).toContainText('The definition is outside this project.');
});

test('Shift+F12 lists the references for the page to show', async ({ page }) => {
    const locations = [{ path: 'src/main.rs', line: 0, ch: 3, endLine: 0, endCh: 4 }, { path: 'src/lib.rs', line: 2, ch: 0, endLine: 2, endCh: 1 }];
    await withServer(page, 'fn a() {}', { answers: { references: { locations, outside: 0 } } });
    await editor(page).evaluate(el => { el._lists = []; el.addEventListener('references', ev => el._lists.push(ev.detail)); });
    await select(page, 3);
    await press(page, 'Shift+F12');
    await expect.poll(() => editor(page).evaluate(el => el._lists)).toEqual([{ title: 'References to a', locations, outside: 0 }]);
});

test('F2 renames in this file at once, and hands the other files\' changes to the page', async ({ page }) => {
    const files = {
        'src/main.rs': [{ line: 0, ch: 3, endLine: 0, endCh: 4, text: 'total' }, { line: 1, ch: 0, endLine: 1, endCh: 1, text: 'total' }],
        'src/lib.rs': [{ line: 0, ch: 0, endLine: 0, endCh: 1, text: 'total' }],
    };
    await withServer(page, 'fn a() {}\na();', { answers: { rename: { files } } });
    await editor(page).evaluate(el => { el._others = []; el.addEventListener('rename-edits', ev => { ev.preventDefault(); el._others.push(ev.detail.files); }); });
    await select(page, 3);
    await press(page, 'F2');
    const name = editor(page).getByLabel('New name');
    await expect(name).toHaveValue('a');
    await name.fill('total');
    await name.press('Enter');
    await expect.poll(() => value(page)).toBe('fn total() {}\ntotal();');
    await expect.poll(() => calls(page, 'lsp_request').then(list => list.filter(call => call.kind === 'rename').map(call => call.extra))).toEqual([{ newName: 'total' }]);
    await expect.poll(() => editor(page).evaluate(el => el._others)).toEqual([{ 'src/lib.rs': files['src/lib.rs'] }]);
    await expect(editor(page).locator('.status')).toContainText('Renamed in 2 files.');
    // One undo takes the rename back.
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('fn a() {}\na();');
});

test('Shift+Alt+F formats the file with the server\'s edits, as one undo', async ({ page }) => {
    await withServer(page, 'fn a(){\nlet b=1;\n}', { answers: { formatting: [
        { line: 0, ch: 6, endLine: 0, endCh: 6, text: ' ' }, { line: 1, ch: 0, endLine: 1, endCh: 0, text: '    ' },
        { line: 1, ch: 5, endLine: 1, endCh: 6, text: ' = ' },
    ] } });
    await press(page, 'Shift+Alt+f');
    await expect.poll(() => value(page)).toBe('fn a() {\n    let b = 1;\n}');
    await expect.poll(() => calls(page, 'lsp_request').then(list => list.filter(call => call.kind === 'formatting').map(call => call.extra))).toEqual([{ tabSize: 4, insertSpaces: true }]);
    await press(page, 'Control+z');
    await expect.poll(() => value(page)).toBe('fn a(){\nlet b=1;\n}');
});

test('Go to Symbol lists what the file defines, without a server from the highlighting, and goes to the one chosen', async ({ page }) => {
    await show(page, 'fn one() {}\nfn two() {}\none();');
    await press(page, 'Control+Shift+O');
    const picker = editor(page).locator('.symbol-picker');
    await expect(picker.locator('.symbol-list .item .label')).toHaveText(['one', 'two']);
    await picker.getByLabel('Go to symbol').fill('tw');
    await expect(picker.locator('.symbol-list .item .label')).toHaveText(['two']);
    await picker.getByLabel('Go to symbol').press('Enter');
    await expect(picker).toBeHidden();
    await expect.poll(() => selections(page)).toEqual([[15, 18]]);
});

test('the right-click menu offers what the server can do, and runs it', async ({ page }) => {
    await withServer(page, 'fn a() {}\na();', { features: ['definition', 'hover'], answers: { definition: { locations: [{ path: 'src/main.rs', line: 0, ch: 3, endLine: 0, endCh: 4 }], outside: 0 } } });
    await select(page, 11);
    await press(page, 'Shift+F10');
    const menu = editor(page).locator('.menu');
    await expect(menu.getByRole('menuitem', { name: /Go to Definition/ })).toBeEnabled();
    await expect(menu.getByRole('menuitem', { name: /Rename Symbol/ })).toBeDisabled();
    await expect(menu.getByRole('menuitem', { name: /Go to Symbol/ })).toBeEnabled();
    await menu.getByRole('menuitem', { name: /Go to Definition/ }).click();
    await expect(menu).toBeHidden();
    await expect.poll(() => selections(page)).toEqual([[3, 4]]);
});
