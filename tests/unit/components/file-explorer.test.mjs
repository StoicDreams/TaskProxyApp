import { test, expect, openApp, goToPage, switchProject, calls, onCommand, dialogButton, openDialog, emit } from '../support/app.mjs';
import { actionNote, alertPopup } from '../../support/wait.mjs';

// The File Explorer (/files, wc/file-explorer.js). The mock backend keeps the project's files as
// services/explorer.rs does, over `files`, `binaryFiles` and `folders`.
const project = {
    files: {
        'README.md': '# Read Me',
        'src/main.rs': 'fn main() {}\n',
        'src/lib.rs': 'pub fn lib() {}\n',
        'win.txt': 'one\r\ntwo\r\n',
        'target/debug/app.d': 'x',
        '.git/HEAD': 'ref',
    },
    binaryFiles: { 'logo.png': 'iVBORw0KGgo=' },
    folders: ['empty'],
    ignoredFiles: ['target'],
};
const open = async (page, state = {}) => {
    await openApp(page, { currentPage: '/files', ...project, ...state }, '/files');
    await expect(rows(page).first()).toBeVisible();
};
const explorer = page => page.locator('app-file-explorer');
const rows = page => explorer(page).locator('.tree .row');
const row = (page, path) => explorer(page).locator(`.tree .row[data-path="${path}"]`);
const tab = (page, path) => explorer(page).locator(`.tabs .tab[data-path="${path}"]`);
// The editor keeps its own text; typing reaches it through its hidden input.
const editorInput = page => explorer(page).locator('app-code-editor textarea.input');
const editorValue = page => explorer(page).locator('app-code-editor').evaluate(el => el.value);
const typeAll = async (page, text) => {
    await editorInput(page).press('Control+a');
    await editorInput(page).fill(text);
};
const saveButton = page => explorer(page).locator('button.save');

test('the tree lists folders first, leaves out .git, and opens a folder when clicked', async ({ page }) => {
    await open(page);
    await expect(rows(page).locator('.name')).toHaveText(['empty', 'src', 'target', 'logo.png', 'README.md', 'win.txt']);
    await row(page, 'src').click();
    await expect(row(page, 'src')).toHaveAttribute('aria-expanded', 'true');
    await expect(rows(page).locator('.name')).toHaveText(['empty', 'src', 'lib.rs', 'main.rs', 'target', 'logo.png', 'README.md', 'win.txt']);
    await expect.poll(async () => (await calls(page, 'explorer_list')).map(call => call.dir)).toContain('src');
    // Closed again, its files leave the tree.
    await row(page, 'src').click();
    await expect(row(page, 'src/main.rs')).toHaveCount(0);
});

test('ignored files are dimmed, and Hide ignored leaves them out', async ({ page }) => {
    await open(page);
    await expect(row(page, 'target')).toHaveClass(/ignored/);
    await expect(row(page, 'src')).not.toHaveClass(/ignored/);
    await explorer(page).getByLabel('Hide ignored').check();
    await expect(row(page, 'target')).toHaveCount(0);
    await expect(row(page, 'src')).toHaveCount(1);
});

test('folders left open are open again when the page opens', async ({ page }) => {
    await open(page);
    await row(page, 'src').click();
    await expect(row(page, 'src/main.rs')).toBeVisible();
    await goToPage(page, '/');
    await goToPage(page, '/files');
    await expect(row(page, 'src/main.rs')).toBeVisible();
});

test('a file opens in a tab, and Save writes exactly what was typed with the hash it was read with', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await expect(tab(page, 'README.md')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await expect(saveButton(page)).toBeDisabled();
    await typeAll(page, '# Changed');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await expect(row(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await saveButton(page).click();
    await expect.poll(() => calls(page, 'explorer_save')).toEqual([
        { path: 'README.md', contents: '# Changed', baseHash: 'hash:# Read Me', force: false },
    ]);
    await expect(actionNote(explorer(page), 'Saved README.md.')).toHaveCount(1);
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(0);
    await expect(saveButton(page)).toBeDisabled();
});

test('a file with Windows line endings is saved with them', async ({ page }) => {
    await open(page);
    await row(page, 'win.txt').click();
    await expect.poll(() => editorValue(page)).toBe('one\ntwo\n');
    await typeAll(page, 'one\ntwo\nthree\n');
    await editorInput(page).press('Control+s');
    await expect.poll(async () => (await calls(page, 'explorer_save'))[0]?.contents).toBe('one\r\ntwo\r\nthree\r\n');
});

test('saving a file changed on disk asks before overwriting it', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const save = handlers.explorer_save;
        handlers.explorer_save = args => args.force ? save(args) : Promise.reject('Files: Changed on disk since it was opened.');
    });
    await typeAll(page, '# Mine');
    await saveButton(page).click();
    await expect(openDialog(page)).toContainText('changed on disk');
    await dialogButton(page, 'Overwrite').click();
    await expect.poll(async () => (await calls(page, 'explorer_save')).map(call => call.force)).toEqual([false, true]);
    await expect(actionNote(explorer(page), 'Saved README.md.')).toHaveCount(1);
});

test('changes not saved are kept after leaving the page, and Revert drops them', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await typeAll(page, '# Draft');
    await goToPage(page, '/');
    await goToPage(page, '/files');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await expect.poll(() => editorValue(page)).toBe('# Draft');
    await expect(saveButton(page)).toBeEnabled();
    await explorer(page).locator('button.revert').click();
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => Object.keys(webui.projectData.data._fileDrafts || {}))).toEqual([]);
});

test('closing a tab keeps its changes for when it opens again', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await typeAll(page, '# Draft');
    await tab(page, 'README.md').locator('.close-tab').click();
    await expect(tab(page, 'README.md')).toHaveCount(0);
    await expect(explorer(page).locator('.empty')).toBeVisible();
    await row(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# Draft');
});

test('markdown can be shown drawn, in the sandboxed preview', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await explorer(page).locator('.render-toggle button[data-mode="preview"]').click();
    const frame = explorer(page).locator('iframe.rendered');
    await expect(frame).toBeVisible();
    await expect(frame).toHaveAttribute('sandbox', '');
    await expect(frame).toHaveAttribute('srcdoc', /<h1[^>]*>Read Me<\/h1>/);
    await explorer(page).locator('.render-toggle button[data-mode="raw"]').click();
    await expect(explorer(page).locator('app-code-editor')).toBeVisible();
});

test('a file that is not text is previewed, not edited', async ({ page }) => {
    await open(page);
    await row(page, 'logo.png').click();
    await expect(explorer(page).locator('webui-file-preview')).toBeVisible();
    await expect(explorer(page).locator('app-code-editor')).toBeHidden();
    await expect(saveButton(page)).toBeHidden();
});

test('New File makes a file in the selected folder and opens it', async ({ page }) => {
    await open(page);
    await row(page, 'src').click();
    await explorer(page).locator('button.new-file').click();
    const name = explorer(page).getByLabel('New file name');
    await name.fill('util.rs');
    await name.press('Enter');
    await expect.poll(() => calls(page, 'explorer_create')).toEqual([{ path: 'src/util.rs', dir: false }]);
    await expect(row(page, 'src/util.rs')).toBeVisible();
    await expect(tab(page, 'src/util.rs')).toHaveAttribute('aria-selected', 'true');
});

test('New Folder makes a folder, and Escape cancels', async ({ page }) => {
    await open(page);
    await explorer(page).locator('button.new-folder').click();
    await explorer(page).getByLabel('New folder name').press('Escape');
    await expect(explorer(page).getByLabel('New folder name')).toHaveCount(0);
    await explorer(page).locator('button.new-folder').click();
    await explorer(page).getByLabel('New folder name').fill('docs');
    await explorer(page).getByLabel('New folder name').press('Enter');
    await expect.poll(() => calls(page, 'explorer_create')).toEqual([{ path: 'docs', dir: true }]);
    await expect(row(page, 'docs')).toHaveAttribute('aria-expanded', 'true');
});

test('F2 renames in place, and the open tab and its changes follow', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await typeAll(page, '# Draft');
    await row(page, 'README.md').focus();
    await row(page, 'README.md').press('F2');
    const name = explorer(page).getByLabel('Rename README.md');
    await name.fill('NOTES.md');
    await name.press('Enter');
    await expect.poll(() => calls(page, 'explorer_rename')).toEqual([{ from: 'README.md', to: 'NOTES.md' }]);
    await expect(row(page, 'NOTES.md')).toBeVisible();
    await expect(tab(page, 'NOTES.md')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => editorValue(page)).toBe('# Draft');
});

test('Delete asks first, then moves it to the trash', async ({ page }) => {
    await open(page);
    await row(page, 'src').click();
    await row(page, 'src/main.rs').click();
    await row(page, 'src').dispatchEvent('contextmenu');
    await page.locator('.explorer-menu button', { hasText: 'Delete' }).click();
    await expect(openDialog(page)).toContainText('src');
    await dialogButton(page, 'Cancel').click();
    await expect(openDialog(page)).toHaveCount(0);
    expect(await calls(page, 'explorer_delete')).toEqual([]);
    await row(page, 'src').dispatchEvent('contextmenu');
    await page.locator('.explorer-menu button', { hasText: 'Delete' }).click();
    await dialogButton(page, 'Move to Trash').click();
    await expect.poll(() => page.evaluate(() => window.__backend.trashed)).toEqual(['src']);
    await expect(row(page, 'src')).toHaveCount(0);
    // Its open file closed with it.
    await expect(tab(page, 'src/main.rs')).toHaveCount(0);
    await expect(actionNote(explorer(page), 'Moved src to the trash.')).toHaveCount(1);
});

test('Copy Path copies the path from the project\'s root, from the menu Shift+F10 opens', async ({ page }) => {
    await open(page);
    await row(page, 'src').click();
    await row(page, 'src/main.rs').focus();
    await row(page, 'src/main.rs').press('Shift+F10');
    await page.locator('.explorer-menu button', { hasText: 'Copy Path' }).click();
    await expect.poll(() => page.evaluate(() => window.__backend.clipboard)).toEqual({ text: 'src/main.rs' });
});

test('Open Terminal Here starts a terminal in that folder', async ({ page }) => {
    await open(page);
    await row(page, 'src').dispatchEvent('contextmenu');
    await page.locator('.explorer-menu button', { hasText: 'Open Terminal Here' }).click();
    await expect.poll(async () => (await calls(page, 'spawn_script')).map(call => call.request?.scriptContent ?? call.scriptContent))
        .toEqual([expect.stringMatching(/^\$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath 'src'\n/)]);
});

test('a PowerShell script open in Files runs in the Terminal Manager, saved first when it has changes', async ({ page }) => {
    await open(page, { files: { ...project.files, 'tools/build.ps1': "Write-Host 'one'" }, folders: ['empty', 'tools'] });
    // Only scripts get Run.
    await row(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await expect(explorer(page).locator('button.run-script')).toBeHidden();
    await row(page, 'tools').click();
    await row(page, 'tools/build.ps1').click();
    const run = explorer(page).locator('button.run-script');
    await expect(run).toHaveText('Run');
    await run.click();
    await expect.poll(async () => (await calls(page, 'run_script')).map(call => call.terminalId)).toEqual(['tools/build.ps1']);
    await expect(actionNote(explorer(page), 'build.ps1 is running in the Terminal Manager.')).toHaveCount(1);
    // With changes, it saves them before running, so what runs is what is shown.
    await typeAll(page, "Write-Host 'two'");
    await expect(run).toHaveText('Save and Run');
    await run.click();
    await expect.poll(() => calls(page, 'explorer_save')).toEqual([
        { path: 'tools/build.ps1', contents: "Write-Host 'two'", baseHash: "hash:Write-Host 'one'", force: false },
    ]);
    await expect.poll(async () => (await calls(page, 'run_script')).map(call => call.terminalId)).toEqual(['tools/build.ps1', 'tools/build.ps1']);
    await expect(run).toHaveText('Run');
});

test('a PowerShell script\'s parameters get inputs, show in its command, and are passed when it runs', async ({ page }) => {
    const script = "param(\n  [string]$Suite,\n  [switch]$Watch\n)\nWrite-Host $Suite";
    await open(page, { files: { ...project.files, 'test.ps1': script } });
    await row(page, 'test.ps1').click();
    const tools = explorer(page).locator('.script-tools');
    await expect(tools.locator('.param')).toHaveCount(2);
    await expect(tools.locator('.command')).toHaveText('./test.ps1');
    await expect(tools.locator('button.clear-params')).toBeDisabled();
    await tools.getByLabel('Suite').fill("e2e's");
    await tools.locator('.param[data-param="Watch"] input').check();
    await expect(tools.locator('.command')).toHaveText("./test.ps1 -Suite 'e2e''s' -Watch");
    await tools.getByLabel('Full path').check();
    await expect(tools.locator('.command')).toHaveText(/^\/.+\/test\.ps1 -Suite 'e2e''s' -Watch$/);
    await explorer(page).locator('button.run-script').click();
    await expect.poll(async () => (await calls(page, 'run_script')).map(call => [call.terminalId, call.args])).toEqual([['test.ps1', ['-Suite', "e2e's", '-Watch']]]);
    // A parameter added to the script gets its input as it is typed, and the values are kept for the file.
    await typeAll(page, script.replace('[switch]$Watch', '[switch]$Watch,\n  [string]$Filter'));
    await expect(tools.locator('.param')).toHaveCount(3);
    await expect(tools.getByLabel('Suite')).toHaveValue("e2e's");
    await tools.locator('button.clear-params').click();
    await expect(tools.getByLabel('Suite')).toHaveValue('');
    await expect(tools.locator('.param[data-param="Watch"] input')).not.toBeChecked();
    await expect(tools.locator('.command')).toHaveText(/test\.ps1$/);
    // Other files have no script tools.
    await row(page, 'README.md').click();
    await expect(tools).toBeHidden();
});

test('Write with AI changes the file shown, as a change to check, save or undo', async ({ page }) => {
    const AI = { providers: [{ id: 'p', name: 'Local', kind: 'openAi', baseUrl: 'http://localhost:11434/v1', models: [{ id: 'm', name: 'Model' }], hidden: [] }] };
    await open(page, { ai: AI, appData: { 'app-ai-integrations': { files: true, scripts: true } }, aiReplies: { files: '```\n# Written\n```', scripts: 'Write-Host done' } });
    await row(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    const ai = explorer(page).locator('app-ai-action.file-ai');
    await ai.locator('webui-button.ai-run').click();
    await page.locator('textarea[name="ai_request"]').fill('Make it say Written');
    await dialogButton(page, 'Write with AI').click();
    // A reply in one code fence is the file without it.
    await expect.poll(() => editorValue(page)).toBe('# Written');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await expect(actionNote(explorer(page), 'Written with AI, and not saved yet. Check it, then Save it, or Revert.')).toHaveCount(1);
    await expect.poll(async () => (await calls(page, 'ai_write')).map(call => [call.request.integration, call.request.context])).toEqual([['files', 'The file README.md now:\n\n```\n# Read Me\n```']]);
    await editorInput(page).press('Control+z');
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    // A PowerShell script is written with the instructions for scripts.
    await row(page, 'win.txt').click();
    await expect(ai).toHaveAttribute('integration', 'files');
});

test('a PowerShell script is written with AI with the instructions for scripts', async ({ page }) => {
    const AI = { providers: [{ id: 'p', name: 'Local', kind: 'openAi', baseUrl: 'http://localhost:11434/v1', models: [{ id: 'm', name: 'Model' }], hidden: [] }] };
    await open(page, { ai: AI, appData: { 'app-ai-integrations': { scripts: true } }, aiReplies: { scripts: 'Write-Host done' }, files: { ...project.files, 'go.ps1': 'Write-Host hi' } });
    await row(page, 'go.ps1').click();
    const ai = explorer(page).locator('app-ai-action.file-ai');
    await expect(ai).toHaveAttribute('integration', 'scripts');
    await ai.locator('webui-button.ai-run').click();
    await page.locator('textarea[name="ai_request"]').fill('Say done');
    await dialogButton(page, 'Write with AI').click();
    await expect.poll(() => editorValue(page)).toBe('Write-Host done');
    await expect.poll(async () => (await calls(page, 'ai_write')).map(call => call.request.integration)).toEqual(['scripts']);
});

test('a tab\'s menu closes it, the others, those beside it, or all of them', async ({ page }) => {
    await open(page, { files: { ...project.files, 'a.txt': 'a', 'b.txt': 'b', 'c.txt': 'c', 'd.txt': 'd' } });
    for (const name of ['a.txt', 'b.txt', 'c.txt', 'd.txt']) {
        await row(page, name).click();
        await expect(tab(page, name)).toHaveAttribute('aria-selected', 'true');
    }
    const tabNames = () => explorer(page).locator('.tabs .tab .tab-name');
    const menu = async (name, item) => {
        await tab(page, name).dispatchEvent('contextmenu');
        await page.locator('.explorer-menu button', { hasText: item }).click();
    };
    await menu('b.txt', 'Close to the Left');
    await expect(tabNames()).toHaveText(['b.txt', 'c.txt', 'd.txt']);
    // The first tab has nothing to its left to close.
    await tab(page, 'b.txt').dispatchEvent('contextmenu');
    await expect(page.locator('.explorer-menu button')).toHaveText(['Close', 'Close Others', 'Close to the Right', 'Close All']);
    await page.keyboard.press('Escape');
    await menu('c.txt', 'Close to the Right');
    await expect(tabNames()).toHaveText(['b.txt', 'c.txt']);
    await menu('c.txt', 'Close Others');
    await expect(tabNames()).toHaveText(['c.txt']);
    await row(page, 'a.txt').click();
    await menu('a.txt', 'Close All');
    await expect(tabNames()).toHaveCount(0);
    await expect(explorer(page).locator('.empty')).toBeVisible();
});

test('Search finds text in every file, and a match opens its file there', async ({ page }) => {
    await open(page, { files: { ...project.files, 'src/main.rs': 'fn main() {\n    todo!();\n}\n', 'notes.txt': 'A TODO list' } });
    await explorer(page).locator('.side-modes button[data-mode="search"]').click();
    const input = explorer(page).getByLabel('Search every file');
    await expect(input).toBeFocused();
    await input.fill('todo');
    await input.press('Enter');
    const results = explorer(page).locator('.search-results');
    await expect(results.locator('.search-file-name')).toHaveText(['notes.txt (1)', 'src/main.rs (1)']);
    await expect(explorer(page).locator('.search-summary')).toHaveText('2 matches in 2 files.');
    // Ignored files are left out.
    await expect.poll(async () => (await calls(page, 'explorer_search')).at(-1)).toEqual({ query: 'todo', caseSensitive: false, regex: false, wholeWord: false });
    await explorer(page).locator('.search-options button[data-option="case"]').click();
    await expect(results.locator('.search-file-name')).toHaveText(['src/main.rs (1)']);
    await expect(results.locator('.place mark')).toHaveText(['todo']);
    await results.locator('.place').first().click();
    await expect(tab(page, 'src/main.rs')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => explorer(page).locator('app-code-editor').evaluate(el => el.selections.map(sel => [sel.anchor, sel.head]))).toEqual([[{ line: 1, ch: 4 }, { line: 1, ch: 8 }]]);
    // A regular expression that can't be read says why.
    await explorer(page).locator('.search-options button[data-option="regex"]').click();
    await input.fill('(');
    await input.press('Enter');
    await expect(actionNote(explorer(page), /isn't a regular expression/)).toHaveCount(1);
    // Ctrl+Shift+F shows Search again from the tree.
    await explorer(page).locator('.side-modes button[data-mode="files"]').click();
    await expect(explorer(page).locator('.tree')).toBeVisible();
    await row(page, 'README.md').click();
    await editorInput(page).press('Control+Shift+F');
    await expect(input).toBeFocused();
});

test('finding files by name lists the matches from anywhere in the project', async ({ page }) => {
    await open(page, { projectFiles: [{ value: 'src/lib.rs', display: 'lib.rs' }] });
    await explorer(page).getByLabel('Find files by name').fill('lib');
    await expect(rows(page).locator('.name')).toHaveText(['lib.rs']);
    await expect.poll(async () => (await calls(page, 'search_project_files')).map(call => call.filter)).toEqual(['*lib*']);
    await rows(page).first().click();
    await expect(tab(page, 'src/lib.rs')).toHaveCount(1);
    await explorer(page).getByLabel('Find files by name').fill('');
    await expect(row(page, 'src')).toBeVisible();
});

test('files changed since the last commit are marked, with the folders holding them', async ({ page }) => {
    await open(page, { git: { repos: [''], changes: [' M src/main.rs', '?? README.md'] } });
    await expect(row(page, 'src')).toHaveAttribute('data-git', 'modified');
    await expect(row(page, 'README.md')).toHaveAttribute('data-git', 'added');
    await row(page, 'src').click();
    await expect(row(page, 'src/main.rs')).toHaveAttribute('data-git', 'modified');
    await expect(row(page, 'src/lib.rs')).not.toHaveAttribute('data-git');
});

test('an error listing a folder is said by the tree', async ({ page }) => {
    await open(page);
    await onCommand(page, 'explorer_list', () => { throw 'Files: Permission denied'; });
    await row(page, 'src').click();
    await expect(actionNote(explorer(page), 'Files: Permission denied')).toHaveCount(1);
    await expect(row(page, 'src')).toHaveAttribute('aria-expanded', 'false');
});

test('Overwrite saves the file it asked about, with the text it asked about, after moving to another tab', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const save = handlers.explorer_save;
        handlers.explorer_save = args => args.force || args.path !== 'README.md' ? save(args) : Promise.reject('Files: Changed on disk since it was opened.');
    });
    await typeAll(page, '# Mine');
    await saveButton(page).click();
    await expect(openDialog(page)).toContainText('README.md');
    // The dialog stays while another file is opened and changed.
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await expect(tab(page, 'win.txt')).toHaveAttribute('aria-selected', 'true');
    await typeAll(page, 'changed');
    await dialogButton(page, 'Overwrite').click();
    await expect.poll(() => calls(page, 'explorer_save')).toEqual([
        { path: 'README.md', contents: '# Mine', baseHash: 'hash:# Read Me', force: false },
        { path: 'README.md', contents: '# Mine', baseHash: 'hash:# Read Me', force: true },
    ]);
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(0);
    await expect(tab(page, 'win.txt').locator('.unsaved')).toHaveCount(1);
});

test('Overwrite saves nothing when the file changed again while it asked', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const save = handlers.explorer_save;
        handlers.explorer_save = args => args.force ? save(args) : Promise.reject('Files: Changed on disk since it was opened.');
    });
    await typeAll(page, '# Mine');
    await saveButton(page).click();
    await expect(openDialog(page)).toContainText('README.md');
    await typeAll(page, '# Mine, and more');
    await dialogButton(page, 'Overwrite').click();
    await expect(alertPopup(page, 'README.md changed while you were asked')).toHaveCount(1);
    expect((await calls(page, 'explorer_save')).map(call => call.force)).toEqual([false]);
});

test('what is typed while a save is under way stays a change, and the saved text is what was sent', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const save = handlers.explorer_save;
        window.__releaseSave = null;
        handlers.explorer_save = args => new Promise(resolve => { window.__releaseSave = () => resolve(save(args)); });
    });
    await typeAll(page, '# One');
    await saveButton(page).click();
    await page.waitForFunction(() => window.__releaseSave);
    await typeAll(page, '# One and two');
    await page.evaluate(() => window.__releaseSave());
    await expect(actionNote(explorer(page), 'Saved README.md.')).toHaveCount(1);
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await expect(saveButton(page)).toBeEnabled();
    await expect.poll(() => page.evaluate(() => webui.projectData.data._fileDrafts['README.md'])).toEqual({ text: '# One and two', saved: '# One', hash: 'hash:# One' });
    // Moving to another tab and back keeps it.
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await tab(page, 'README.md').click();
    await expect.poll(() => editorValue(page)).toBe('# One and two');
});

test('changes to several files are each kept, however quickly they were made', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await typeAll(page, '# A');
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await expect(tab(page, 'win.txt')).toHaveAttribute('aria-selected', 'true');
    await typeAll(page, 'B');
    await goToPage(page, '/');
    await expect.poll(() => page.evaluate(() => Object.keys(window.__backend.savedProjects['/repo'].data._fileDrafts || {}).sort())).toEqual(['README.md', 'win.txt']);
});

test('another project opened shows its own files, and the last project keeps its changes', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await typeAll(page, '# Draft in repo');
    await page.evaluate(() => {
        window.__backend.savedProjects['/other'] = {
            id: 'id-other', path: '/other', currentPage: '/files', docs: [], navigation: [], variables: [],
            data: { _explorer: { open: ['README.md'], active: 'README.md', expanded: [] } },
        };
    });
    await switchProject(page, { name: 'Other', path: '/other' });
    await expect(tab(page, 'README.md')).toHaveAttribute('aria-selected', 'true');
    // Read from disk for this project, not the last project's changes.
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.__backend.savedProjects['/repo'].data._fileDrafts?.['README.md']?.text)).toBe('# Draft in repo');
});

test('a Revert that can\'t read the file keeps the changes', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await typeAll(page, '# Draft');
    await expect.poll(() => page.evaluate(() => webui.projectData.data._fileDrafts?.['README.md']?.text)).toBe('# Draft');
    await onCommand(page, 'explorer_read', () => { throw 'Files: Permission denied'; });
    await explorer(page).locator('button.revert').click();
    await expect(actionNote(explorer(page), 'README.md couldn\'t be read, so your changes are kept.')).toHaveCount(1);
    await expect.poll(() => editorValue(page)).toBe('# Draft');
    expect(await page.evaluate(() => webui.projectData.data._fileDrafts['README.md'].text)).toBe('# Draft');
});

test('files named like an object\'s own properties open and keep their changes as any other', async ({ page }) => {
    await open(page, { files: { constructor: 'text one', toString: 'text three' } });
    await row(page, 'constructor').click();
    await expect.poll(() => editorValue(page)).toBe('text one');
    await expect(explorer(page).locator('webui-file-preview')).toBeHidden();
    // A test's state can't hold a file named __proto__, so it is made here.
    await explorer(page).locator('button.new-file').click();
    await explorer(page).getByLabel('New file name').fill('__proto__');
    await explorer(page).getByLabel('New file name').press('Enter');
    await expect(tab(page, '__proto__')).toHaveAttribute('aria-selected', 'true');
    await typeAll(page, 'changed two');
    await goToPage(page, '/');
    await expect.poll(() => page.evaluate(() => {
        const kept = window.__backend.savedProjects['/repo'].data._fileDrafts;
        return kept && Object.hasOwn(kept, '__proto__') ? kept.__proto__.text : null;
    })).toBe('changed two');
    await goToPage(page, '/files');
    await tab(page, '__proto__').click();
    await expect.poll(() => editorValue(page)).toBe('changed two');
});

test('one row is always reached with Tab, and the tabs work from the keyboard', async ({ page }) => {
    await open(page);
    await expect(explorer(page).locator('.tree .row[tabindex="0"]')).toHaveCount(1);
    await expect(explorer(page).locator('.tree .row[tabindex="0"]')).toHaveAttribute('data-path', 'empty');
    await explorer(page).getByLabel('Hide ignored').check();
    await expect(explorer(page).locator('.tree .row[tabindex="0"]')).toHaveCount(1);
    await row(page, 'README.md').click();
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await expect(tab(page, 'win.txt')).toHaveAttribute('aria-selected', 'true');
    await expect(explorer(page).locator('.tabs .tab[tabindex="0"]')).toHaveAttribute('data-path', 'win.txt');
    await tab(page, 'win.txt').focus();
    await tab(page, 'win.txt').press('ArrowLeft');
    await expect(tab(page, 'README.md')).toBeFocused();
    await tab(page, 'README.md').press('Enter');
    await expect(tab(page, 'README.md')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => editorValue(page)).toBe('# Read Me');
});

test('a folder renamed while open shows its files where they are now', async ({ page }) => {
    await open(page);
    await row(page, 'src').click();
    await expect(row(page, 'src/main.rs')).toBeVisible();
    await row(page, 'src').focus();
    await row(page, 'src').press('F2');
    await explorer(page).getByLabel('Rename src').fill('code');
    await explorer(page).getByLabel('Rename src').press('Enter');
    await expect(row(page, 'code')).toHaveAttribute('aria-expanded', 'true');
    await expect(row(page, 'code/main.rs')).toBeVisible();
    await expect(row(page, 'code/lib.rs')).toBeVisible();
});

test('a file with Windows line endings that wasn\'t changed stays unchanged when another file is shown', async ({ page }) => {
    await open(page);
    await row(page, 'win.txt').click();
    await expect.poll(() => editorValue(page)).toBe('one\ntwo\n');
    await row(page, 'README.md').click();
    await expect(tab(page, 'README.md')).toHaveAttribute('aria-selected', 'true');
    await expect(tab(page, 'win.txt').locator('.unsaved')).toHaveCount(0);
    await expect(row(page, 'win.txt').locator('.unsaved')).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => Object.keys(webui.projectData.data._fileDrafts || {}))).toEqual([]);
});

test('from a remote browser, Reveal isn\'t offered and files that aren\'t text say why they aren\'t shown', async ({ page }) => {
    await page.addInitScript(() => { window.__taskProxyRemote = { deviceName: 'Chrome on Linux', desktopName: 'Desk PC' }; });
    await open(page);
    await row(page, 'README.md').dispatchEvent('contextmenu');
    await expect(page.locator('.explorer-menu button', { hasText: 'Copy Path' })).toHaveCount(1);
    await expect(page.locator('.explorer-menu button', { hasText: 'Reveal' })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await row(page, 'logo.png').click();
    await expect(explorer(page).locator('.note')).toHaveText('Files that aren\'t text can only be shown on the computer itself.');
    await expect(explorer(page).locator('webui-file-preview')).toBeHidden();
    expect(await calls(page, 'get_file_server_base')).toEqual([]);
});

test('changes in a nested repo named with backslashes are marked on the tree\'s paths', async ({ page }) => {
    await open(page, { files: { 'libs/api/x.rs': 'fn x() {}' }, git: { repos: ['', 'libs\\api'], changes: [' M x.rs'] } });
    await expect(row(page, 'libs')).toHaveAttribute('data-git', 'modified');
    await row(page, 'libs').click();
    await row(page, 'libs/api').click();
    await expect(row(page, 'libs/api/x.rs')).toHaveAttribute('data-git', 'modified');
});

/* ---- Language features: the mock backend's language server, for files a Rust pack covers ---- */

const rustPack = { id: 'rust', name: 'Rust', version: '2.1.0', extensions: ['.rs'], command: 'rust-analyzer', server: '/bin/rust-analyzer', install: [], update: [] };
const withServer = (lsp = {}, trusted = true) => ({ languages: [rustPack], lsp, appData: { 'app-trusted-projects': trusted ? ['/repo'] : [] } });
const openRust = async (page, path) => {
    if (!await row(page, path).count()) await row(page, 'src').click();
    await row(page, path).click();
    await expect.poll(() => explorer(page).locator('app-code-editor').evaluate(el => el._lsp?.state)).toBe('running');
};
const caretOf = page => explorer(page).locator('app-code-editor').evaluate(el => el.selections.map(sel => [sel.head.line, sel.head.ch]));

test('a definition in another file opens it at the place, and Alt+Left goes back', async ({ page }) => {
    await open(page, withServer({ answers: { definition: { locations: [{ path: 'src/lib.rs', line: 0, ch: 7, endLine: 0, endCh: 10 }], outside: 0 } } }));
    await openRust(page, 'src/main.rs');
    await explorer(page).locator('app-code-editor').evaluate(el => el.goTo({ line: 0, ch: 4 }));
    await editorInput(page).press('F12');
    await expect(tab(page, 'src/lib.rs')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => explorer(page).locator('app-code-editor').evaluate(el => el.selections.map(sel => [sel.anchor.ch, sel.head.ch]))).toEqual([[7, 10]]);
    await editorInput(page).press('Alt+ArrowLeft');
    await expect(tab(page, 'src/main.rs')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => caretOf(page)).toEqual([[0, 4]]);
    await editorInput(page).press('Alt+ArrowRight');
    await expect(tab(page, 'src/lib.rs')).toHaveAttribute('aria-selected', 'true');
});

test('the Problems list shows each file\'s errors, and opens the file at one', async ({ page }) => {
    await open(page, withServer());
    await expect(explorer(page).locator('.ide-panel')).toBeHidden();
    await emit(page, 'lsp-diagnostics', { root: '/repo', path: 'src/lib.rs', diagnostics: [
        { line: 0, ch: 7, endLine: 0, endCh: 10, severity: 'warning', message: 'unused', source: 'rustc', code: '' },
        { line: 0, ch: 0, endLine: 0, endCh: 3, severity: 'error', message: 'bad', source: '', code: '' },
    ] });
    // Another project's are left out.
    await emit(page, 'lsp-diagnostics', { root: '/other', path: 'x.rs', diagnostics: [{ line: 0, ch: 0, endLine: 0, endCh: 1, severity: 'error', message: 'elsewhere' }] });
    const problems = explorer(page).locator('.problems-list button.place');
    await expect(problems.locator('.what')).toHaveText(['Error: bad', 'Warning: unused (rustc)']);
    await expect(explorer(page).locator('button.problems-tab')).toHaveText('Problems (2)');
    await problems.nth(1).click();
    await expect(tab(page, 'src/lib.rs')).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => caretOf(page)).toEqual([[0, 10]]);
});

test('Find References lists the places, and each opens its file', async ({ page }) => {
    const locations = [{ path: 'src/main.rs', line: 0, ch: 3, endLine: 0, endCh: 7 }, { path: 'src/lib.rs', line: 0, ch: 7, endLine: 0, endCh: 10 }];
    await open(page, withServer({ answers: { references: { locations, outside: 2 } } }));
    await openRust(page, 'src/main.rs');
    await explorer(page).locator('app-code-editor').evaluate(el => el.goTo({ line: 0, ch: 4 }));
    await editorInput(page).press('Shift+F12');
    const list = explorer(page).locator('.references-list');
    await expect(list.locator('.references-title')).toHaveText('References to main: 2, and 2 outside this project');
    await expect(list.locator('button.place .where')).toHaveText(['src/main.rs:1:4', 'src/lib.rs:1:8']);
    await list.locator('button.place').nth(1).click();
    await expect(tab(page, 'src/lib.rs')).toHaveAttribute('aria-selected', 'true');
});

test('a rename\'s changes to other files open them with the changes unsaved, to review and save', async ({ page }) => {
    const files = {
        'src/main.rs': [{ line: 0, ch: 3, endLine: 0, endCh: 7, text: 'start' }],
        'src/lib.rs': [{ line: 0, ch: 7, endLine: 0, endCh: 10, text: 'start' }],
    };
    await open(page, withServer({ answers: { rename: { files } } }));
    await openRust(page, 'src/main.rs');
    await explorer(page).locator('app-code-editor').evaluate(el => el.goTo({ line: 0, ch: 4 }));
    await editorInput(page).press('F2');
    await explorer(page).getByLabel('New name').fill('start');
    await explorer(page).getByLabel('New name').press('Enter');
    await expect.poll(() => editorValue(page)).toBe('fn start() {}\n');
    await expect(tab(page, 'src/lib.rs').locator('.unsaved')).toHaveCount(1);
    await actionNote(explorer(page), 'Renamed in 1 other file, open in tabs with the changes to review and save.');
    await tab(page, 'src/lib.rs').click();
    await expect.poll(() => editorValue(page)).toBe('pub fn start() {}\n');
    // Nothing was written: the changes are drafts until saved.
    await expect.poll(() => calls(page, 'explorer_save')).toEqual([]);
});

test('in a project that isn\'t trusted, the editor offers to trust it and start the server', async ({ page }) => {
    await open(page, withServer({}, false));
    await row(page, 'src').click();
    await row(page, 'src/main.rs').click();
    const note = explorer(page).locator('.language-note');
    await expect(note).toContainText('Trust this project to start the Rust language server in it.');
    await note.locator('button.trust-language').click();
    await dialogButton(page, 'Trust').click();
    await expect(note).toBeHidden();
    await expect.poll(() => page.evaluate(() => window.__backend.lsp.docs['src/main.rs']?.join('\n'))).toBe('fn main() {}\n');
});

test('when a pack\'s server isn\'t installed, the editor says so and opens Languages', async ({ page }) => {
    await open(page, withServer({ state: 'missing', message: "rust-analyzer wasn't found. Install it from Languages, in the Plugins tool." }));
    await row(page, 'src').click();
    await row(page, 'src/main.rs').click();
    const note = explorer(page).locator('.language-note');
    await expect(note).toContainText("rust-analyzer wasn't found.");
    await note.locator('button.open-languages').click();
    await expect(page.locator('webui-drawer.shared app-language-manager [data-pack="rust"]')).toBeVisible();
});
