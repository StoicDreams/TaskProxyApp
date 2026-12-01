import { test, expect, openApp, goToPage, switchProject, calls, onCommand, dialogButton, openDialog } from '../support/app.mjs';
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
const editorText = page => explorer(page).locator('app-code-editor textarea');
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
    await expect(editorText(page)).toHaveValue('# Read Me');
    await expect(saveButton(page)).toBeDisabled();
    await editorText(page).fill('# Changed');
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
    await expect(editorText(page)).toHaveValue('one\ntwo\n');
    await editorText(page).fill('one\ntwo\nthree\n');
    await editorText(page).press('Control+s');
    await expect.poll(async () => (await calls(page, 'explorer_save'))[0]?.contents).toBe('one\r\ntwo\r\nthree\r\n');
});

test('saving a file changed on disk asks before overwriting it', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await expect(editorText(page)).toHaveValue('# Read Me');
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const save = handlers.explorer_save;
        handlers.explorer_save = args => args.force ? save(args) : Promise.reject('Files: Changed on disk since it was opened.');
    });
    await editorText(page).fill('# Mine');
    await saveButton(page).click();
    await expect(openDialog(page)).toContainText('changed on disk');
    await dialogButton(page, 'Overwrite').click();
    await expect.poll(async () => (await calls(page, 'explorer_save')).map(call => call.force)).toEqual([false, true]);
    await expect(actionNote(explorer(page), 'Saved README.md.')).toHaveCount(1);
});

test('changes not saved are kept after leaving the page, and Revert drops them', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await expect(editorText(page)).toHaveValue('# Read Me');
    await editorText(page).fill('# Draft');
    await goToPage(page, '/');
    await goToPage(page, '/files');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await expect(editorText(page)).toHaveValue('# Draft');
    await expect(saveButton(page)).toBeEnabled();
    await explorer(page).locator('button.revert').click();
    await expect(editorText(page)).toHaveValue('# Read Me');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => Object.keys(webui.projectData.data._fileDrafts || {}))).toEqual([]);
});

test('closing a tab keeps its changes for when it opens again', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await editorText(page).fill('# Draft');
    await tab(page, 'README.md').locator('.close-tab').click();
    await expect(tab(page, 'README.md')).toHaveCount(0);
    await expect(explorer(page).locator('.empty')).toBeVisible();
    await row(page, 'README.md').click();
    await expect(editorText(page)).toHaveValue('# Draft');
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
    await expect(editorText(page)).toBeVisible();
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
    await editorText(page).fill('# Draft');
    await row(page, 'README.md').focus();
    await row(page, 'README.md').press('F2');
    const name = explorer(page).getByLabel('Rename README.md');
    await name.fill('NOTES.md');
    await name.press('Enter');
    await expect.poll(() => calls(page, 'explorer_rename')).toEqual([{ from: 'README.md', to: 'NOTES.md' }]);
    await expect(row(page, 'NOTES.md')).toBeVisible();
    await expect(tab(page, 'NOTES.md')).toHaveAttribute('aria-selected', 'true');
    await expect(editorText(page)).toHaveValue('# Draft');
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
    await expect(editorText(page)).toHaveValue('# Read Me');
    await page.evaluate(() => {
        const handlers = window.__backend.handlers;
        const save = handlers.explorer_save;
        handlers.explorer_save = args => args.force || args.path !== 'README.md' ? save(args) : Promise.reject('Files: Changed on disk since it was opened.');
    });
    await editorText(page).fill('# Mine');
    await saveButton(page).click();
    await expect(openDialog(page)).toContainText('README.md');
    // The dialog stays while another file is opened and changed.
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await expect(tab(page, 'win.txt')).toHaveAttribute('aria-selected', 'true');
    await editorText(page).fill('changed');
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
    await editorText(page).fill('# Mine');
    await saveButton(page).click();
    await expect(openDialog(page)).toContainText('README.md');
    await editorText(page).fill('# Mine, and more');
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
    await editorText(page).fill('# One');
    await saveButton(page).click();
    await page.waitForFunction(() => window.__releaseSave);
    await editorText(page).fill('# One and two');
    await page.evaluate(() => window.__releaseSave());
    await expect(actionNote(explorer(page), 'Saved README.md.')).toHaveCount(1);
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(1);
    await expect(saveButton(page)).toBeEnabled();
    await expect.poll(() => page.evaluate(() => webui.projectData.data._fileDrafts['README.md'])).toEqual({ text: '# One and two', saved: '# One', hash: 'hash:# One' });
    // Moving to another tab and back keeps it.
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await tab(page, 'README.md').click();
    await expect(editorText(page)).toHaveValue('# One and two');
});

test('changes to several files are each kept, however quickly they were made', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await editorText(page).fill('# A');
    await page.evaluate(() => document.querySelector('app-file-explorer').open('win.txt'));
    await expect(tab(page, 'win.txt')).toHaveAttribute('aria-selected', 'true');
    await editorText(page).fill('B');
    await goToPage(page, '/');
    await expect.poll(() => page.evaluate(() => Object.keys(window.__backend.savedProjects['/repo'].data._fileDrafts || {}).sort())).toEqual(['README.md', 'win.txt']);
});

test('another project opened shows its own files, and the last project keeps its changes', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await editorText(page).fill('# Draft in repo');
    await page.evaluate(() => {
        window.__backend.savedProjects['/other'] = {
            id: 'id-other', path: '/other', currentPage: '/files', docs: [], navigation: [], variables: [],
            data: { _explorer: { open: ['README.md'], active: 'README.md', expanded: [] } },
        };
    });
    await switchProject(page, { name: 'Other', path: '/other' });
    await expect(tab(page, 'README.md')).toHaveAttribute('aria-selected', 'true');
    // Read from disk for this project, not the last project's changes.
    await expect(editorText(page)).toHaveValue('# Read Me');
    await expect(tab(page, 'README.md').locator('.unsaved')).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.__backend.savedProjects['/repo'].data._fileDrafts?.['README.md']?.text)).toBe('# Draft in repo');
});

test('a Revert that can\'t read the file keeps the changes', async ({ page }) => {
    await open(page);
    await row(page, 'README.md').click();
    await editorText(page).fill('# Draft');
    await expect.poll(() => page.evaluate(() => webui.projectData.data._fileDrafts?.['README.md']?.text)).toBe('# Draft');
    await onCommand(page, 'explorer_read', () => { throw 'Files: Permission denied'; });
    await explorer(page).locator('button.revert').click();
    await expect(actionNote(explorer(page), 'README.md couldn\'t be read, so your changes are kept.')).toHaveCount(1);
    await expect(editorText(page)).toHaveValue('# Draft');
    expect(await page.evaluate(() => webui.projectData.data._fileDrafts['README.md'].text)).toBe('# Draft');
});

test('files named like an object\'s own properties open and keep their changes as any other', async ({ page }) => {
    await open(page, { files: { constructor: 'text one', toString: 'text three' } });
    await row(page, 'constructor').click();
    await expect(editorText(page)).toHaveValue('text one');
    await expect(explorer(page).locator('webui-file-preview')).toBeHidden();
    // A test's state can't hold a file named __proto__, so it is made here.
    await explorer(page).locator('button.new-file').click();
    await explorer(page).getByLabel('New file name').fill('__proto__');
    await explorer(page).getByLabel('New file name').press('Enter');
    await expect(tab(page, '__proto__')).toHaveAttribute('aria-selected', 'true');
    await editorText(page).fill('changed two');
    await goToPage(page, '/');
    await expect.poll(() => page.evaluate(() => {
        const kept = window.__backend.savedProjects['/repo'].data._fileDrafts;
        return kept && Object.hasOwn(kept, '__proto__') ? kept.__proto__.text : null;
    })).toBe('changed two');
    await goToPage(page, '/files');
    await tab(page, '__proto__').click();
    await expect(editorText(page)).toHaveValue('changed two');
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
    await expect(editorText(page)).toHaveValue('# Read Me');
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
    await expect(editorText(page)).toHaveValue('one\ntwo\n');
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
