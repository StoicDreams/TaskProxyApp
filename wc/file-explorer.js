/*
 * The File Explorer (/files): every file in the open project as a tree, opened in tabs, viewed, and edited.
 *
 * The tree loads a folder when it is first opened (services/explorer.rs), with files a .gitignore leaves out dimmed,
 * or hidden with Hide ignored. Text opens in <app-code-editor>, markdown, HTML, SVG and Web UI icons can also be
 * shown drawn, through the same sandboxed preview as the Git Controller, and anything else, such as images and
 * video, opens in webui-file-preview from the file server.
 *
 * Changes not saved yet are kept with the project, as `_fileDrafts[path]` = {text, saved, hash} in its data, so they
 * are still here after leaving the page or restarting. Each edit is put there at once, and sent to Rust once typing
 * pauses, or straight away when the page or project changes. Saving sends the hash the file was read with, and a
 * file changed on disk since asks before it is overwritten. Which files are open and which folders are expanded are
 * kept as `_explorer` in the project's data.
 *
 * Everything here belongs to the project the explorer loaded (`_data`), never whichever project is open by the time
 * a read or save finishes.
 */
"use strict"
{
    /** How long typing pauses before drafts are sent to Rust. */
    const DRAFT_DELAY = 400;
    /** How long typing in Search pauses before it searches. */
    const SEARCH_DELAY = 300;

    function escape(text) {
        return webui.escapeForHTML(`${text ?? ''}`);
    }
    function nameOf(path) {
        return `${path || ''}`.split('/').pop();
    }
    function parentOf(path) {
        const at = `${path || ''}`.lastIndexOf('/');
        return at === -1 ? '' : path.slice(0, at);
    }
    /** The text as the editor holds it, with `\n` line endings, or null for a file that isn't text. */
    /** `text` with a language server's edits ([{line, ch, endLine, endCh, text}]) made, or null when they overlap. */
    function applyEdits(text, edits) {
        const starts = [0];
        for (let at = text.indexOf('\n'); at !== -1; at = text.indexOf('\n', at + 1)) starts.push(at + 1);
        const offset = (line, ch) => line >= starts.length ? text.length : Math.min(starts[line] + ch, line + 1 < starts.length ? starts[line + 1] - 1 : text.length);
        const ranges = edits.map(edit => [offset(edit.line, edit.ch), offset(edit.endLine, edit.endCh), `${edit.text ?? ''}`.replace(/\r\n?/g, '\n')])
            .sort((a, b) => b[0] - a[0]);
        for (let at = 1; at < ranges.length; at++) if (ranges[at][1] > ranges[at - 1][0]) return null;
        return ranges.reduce((result, [start, end, insert]) => result.slice(0, start) + insert + result.slice(end), text);
    }
    function lf(text) {
        return typeof text === 'string' ? text.replace(/\r\n?/g, '\n') : null;
    }
    function joinPath(dir, name) {
        return dir ? `${dir}/${name}` : name;
    }
    /** A project's explorer state: open files, the one shown, expanded folders. */
    function explorerState(project) {
        const data = project?.data;
        if (!data) return { open: [], active: '', expanded: [] };
        data._explorer ??= { open: [], active: '', expanded: [] };
        return data._explorer;
    }
    /**
     * A project's drafts by path. Paths are any file names, such as `constructor` or `__proto__`, so the drafts are
     * kept in an object with no prototype, made again so after being read from disk, and read only by own keys.
     */
    function drafts(project, create = false) {
        const data = project?.data;
        if (!data) return null;
        if (!data._fileDrafts) {
            if (!create) return null;
            data._fileDrafts = Object.create(null);
        } else if (Object.getPrototypeOf(data._fileDrafts) !== null) {
            data._fileDrafts = Object.assign(Object.create(null), data._fileDrafts);
        }
        return data._fileDrafts;
    }
    function draftOf(project, path) {
        const kept = drafts(project);
        return kept && Object.hasOwn(kept, path) ? kept[path] : undefined;
    }
    /** Git's two status letters as a mark for the tree: changed, added or deleted. */
    function gitMark(code) {
        if (code.includes('?') || code.includes('A')) return 'added';
        if (code.includes('D')) return 'deleted';
        return 'modified';
    }
    const markTitles = { added: 'New, not committed', modified: 'Changed, not committed', deleted: 'Deleted, not committed' };

    /** Whether a file is a PowerShell script, which Files can run. */
    const isPowerShell = path => /\.ps1$/i.test(path || '');
    /** An AI reply with the file in one code fence, as models often send despite being asked not to, without it. */
    function unfence(text) {
        const match = `${text}`.match(/^\s*(`{3,}|~{3,})[^\n]*\n([\s\S]*?)\n\1\s*$/);
        return match ? match[2] : `${text}`;
    }

    webui.define("app-file-explorer", {
        linkCss: false,
        preload: 'app:code-editor app:ai-action split-panes toggle-icon file-preview icon alert',
        constructor() {
            const t = this;
            t._tree = t.template.querySelector('.tree');
            t._filter = t.template.querySelector('input.filter');
            t._hideIgnored = t.template.querySelector('input.hide-ignored');
            t._tabs = t.template.querySelector('.tabs');
            t._view = t.template.querySelector('.view');
            t._toolbar = t.template.querySelector('.file-bar');
            t._pathLabel = t.template.querySelector('.file-path');
            t._editor = t.template.querySelector('app-code-editor');
            t._frame = t.template.querySelector('iframe.rendered');
            t._iconPreview = t.template.querySelector('.icon-preview');
            t._preview = t.template.querySelector('webui-file-preview');
            t._empty = t.template.querySelector('.empty');
            t._btnSave = t.template.querySelector('button.save');
            t._btnRevert = t.template.querySelector('button.revert');
            t._btnRun = t.template.querySelector('button.run-script');
            t._fileTools = t.template.querySelector('.file-tools');
            t._ai = t.template.querySelector('app-ai-action.file-ai');
            t._ai.action = args => t.writeWithAi(args);
            // A request is kept by the project and file it is for, so it carries on when another tab is shown.
            t._ai.job = () => (t._active && t._data?.path ? `${t._data.path}|${t._active}` : '');
            t._scriptTools = t.template.querySelector('.script-tools');
            t._params = t.template.querySelector('.params');
            t._command = t.template.querySelector('.command');
            t._fullPath = t.template.querySelector('input.full-path');
            t._btnClearParams = t.template.querySelector('button.clear-params');
            t._btnCopyCommand = t.template.querySelector('button.copy-command');
            t._filesPane = t.template.querySelector('.files-pane');
            t._searchPane = t.template.querySelector('.search-pane');
            t._searchInput = t.template.querySelector('input.search-query');
            t._searchResults = t.template.querySelector('.search-results');
            t._searchSummary = t.template.querySelector('.search-summary');
            t._searchOptions = [...t.template.querySelectorAll('.search-options button')];
            t._renderToggle = t.template.querySelector('.render-toggle');
            t._note = t.template.querySelector('.note');
            t._split = t.template.querySelector('webui-split-panes');
            t._viewToggle = t.template.querySelector('webui-toggle-icon.files-view');
            t._languageNote = t.template.querySelector('.language-note');
            t._panel = t.template.querySelector('.ide-panel');
            t._problemsTab = t.template.querySelector('button.problems-tab');
            t._referencesTab = t.template.querySelector('button.references-tab');
            t._problemsList = t.template.querySelector('.problems-list');
            t._referencesList = t.template.querySelector('.references-list');
            /** Places gone from with Go to Definition and the lists, for Alt+Left, and back from, for Alt+Right. */
            t._back = [];
            t._forward = [];
            /** Folders listed so far, by path, as their entries. */
            t._listed = new Map();
            /** Open files by path: {path, text, saved, hash, eol, binary, large, size}. */
            t._files = new Map();
            t._active = '';
            t._renderMode = 'raw';
            t._marks = new Map();
            t._filterText = '';
            t._searchCount = 0;
            t._hideIgnored.checked = webui.getData('app-explorer-hide-ignored') === true;
            t._hideIgnored.addEventListener('change', () => {
                webui.setData('app-explorer-hide-ignored', t._hideIgnored.checked);
                t.drawTree();
            });
            t._filter.addEventListener('input', () => t.onFilter());
            t.template.querySelector('button.new-file').addEventListener('click', () => t.startCreate(t.targetFolder(), false));
            t.template.querySelector('button.new-folder').addEventListener('click', () => t.startCreate(t.targetFolder(), true));
            t.template.querySelector('button.refresh').addEventListener('click', () => t.refresh());
            t._btnSave.addEventListener('click', () => t.save());
            t._btnRevert.addEventListener('click', () => t.revert());
            t._btnRun.addEventListener('click', () => t.runFile());
            t._params.addEventListener('input', ev => t.onParam(ev));
            t._params.addEventListener('change', ev => t.onParam(ev));
            t._fullPath.addEventListener('change', () => t.drawCommand());
            t._btnClearParams.addEventListener('click', () => t.clearParams());
            t._btnCopyCommand.addEventListener('click', async () => {
                clearActionNote(t._btnCopyCommand);
                const copied = await webui.proxy.copyText(t._command.textContent, err => actionNote(t._btnCopyCommand, `${err}`, 'danger'));
                if (copied !== undefined) actionNote(t._btnCopyCommand, 'Copied the command.', 'success');
            });
            t._renderToggle.querySelectorAll('button').forEach(button => button.addEventListener('click', () => {
                t._renderMode = button.dataset.mode;
                t.drawFile();
            }));
            t._editor.addEventListener('change', () => t.onEdit());
            t._editor.addEventListener('save', () => t.save());
            t._editor.addEventListener('navigate', ev => {
                ev.preventDefault();
                t.goToPlace(ev.detail);
            });
            t._editor.addEventListener('references', ev => t.showReferences(ev.detail));
            t._editor.addEventListener('rename-edits', ev => {
                ev.preventDefault();
                t.applyRenameEdits(ev.detail.files);
            });
            t._editor.addEventListener('language', ev => t.showLanguage(ev.detail));
            t.template.querySelectorAll('.side-modes button').forEach(button => button.addEventListener('click', () => t.showSide(button.dataset.mode)));
            t._searchInput.addEventListener('input', () => {
                clearTimeout(t._searchTimer);
                t._searchTimer = setTimeout(() => t.search(), SEARCH_DELAY);
            });
            t._searchInput.addEventListener('keydown', ev => {
                if (ev.key !== 'Enter') return;
                ev.preventDefault();
                clearTimeout(t._searchTimer);
                t.search();
            });
            t._searchOptions.forEach(button => button.addEventListener('click', () => {
                button.setAttribute('aria-pressed', `${button.getAttribute('aria-pressed') !== 'true'}`);
                t.search();
            }));
            t._searchResults.addEventListener('click', ev => {
                const row = ev.target.closest('button.place');
                if (!row) return;
                const line = Number(row.dataset.line);
                t.goToPlace({ path: row.dataset.path, line, ch: Number(row.dataset.ch), endLine: line, endCh: Number(row.dataset.endCh) });
            });
            t.addEventListener('keydown', ev => {
                // Ctrl+Shift+F searches every file of the project.
                if ((ev.ctrlKey || ev.metaKey) && ev.shiftKey && !ev.altKey && ev.code === 'KeyF') {
                    ev.preventDefault();
                    t.showSide('search');
                    return;
                }
                if (!ev.altKey || ev.ctrlKey || ev.metaKey || ev.shiftKey) return;
                if (ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
                    ev.preventDefault();
                    t.goBack(ev.key === 'ArrowLeft' ? -1 : 1);
                }
            });
            t._problemsTab.addEventListener('click', () => t.showPanel('problems'));
            t._referencesTab.addEventListener('click', () => t.showPanel('references'));
            [t._problemsList, t._referencesList].forEach(list => list.addEventListener('click', ev => {
                const row = ev.target.closest('button.place');
                if (!row) return;
                t.goToPlace({ path: row.dataset.path, line: Number(row.dataset.line), ch: Number(row.dataset.ch), endLine: Number(row.dataset.endLine), endCh: Number(row.dataset.endCh) });
            }));
            t._onDiagnostics = () => t.drawProblems();
            t._tree.addEventListener('click', ev => t.onTreeClick(ev));
            t._tree.addEventListener('keydown', ev => t.onTreeKey(ev));
            t._tree.addEventListener('contextmenu', ev => t.onContextMenu(ev));
            t._tree.addEventListener('dragstart', ev => t.onDragStart(ev));
            t._tree.addEventListener('dragover', ev => t.onDragOver(ev));
            t._tree.addEventListener('drop', ev => t.onDrop(ev));
            t._tabs.addEventListener('click', ev => t.onTabClick(ev));
            t._tabs.addEventListener('keydown', ev => t.onTabKey(ev));
            t._tabs.addEventListener('contextmenu', ev => t.onTabMenu(ev));
            t._onFocus = () => t.checkOnDisk();
            // The app is closing: what the editor holds goes with the project's data before it is saved.
            t._onClosing = () => {
                t.keepEditorText();
                t.flushDrafts();
            };
        },
        connected() {
            const t = this;
            rememberSplit(t._split, t._viewToggle, 'app-explorer');
            window.addEventListener('focus', t._onFocus);
            window.addEventListener('taskproxy-closing', t._onClosing);
            document.addEventListener('app-lsp-diagnostics', t._onDiagnostics);
            whenProxyReady().then(() => {
                if (t.isConnected) t.drawProblems();
                if (!t.isConnected) return;
                webui.proxy.projects.runWhenLoaded(() => t.load());
                // Another project opened while the page stays.
                t._offLoaded ??= webui.proxy.projects.onLoaded(() => {
                    if (webui.projectData !== t._data) t.load();
                });
            });
        },
        disconnected() {
            const t = this;
            window.removeEventListener('focus', t._onFocus);
            window.removeEventListener('taskproxy-closing', t._onClosing);
            document.removeEventListener('app-lsp-diagnostics', t._onDiagnostics);
            t._offLoaded?.();
            t._offLoaded = null;
            t.keepEditorText();
            t.flushDrafts();
            t.closeMenu();
        },
        /** The project opened, or the page did: lists the root and the folders left open, and opens the files left open. */
        async load() {
            const t = this;
            // What the last project's open file has in the editor is kept with that project, and sent now.
            if (t._data && t._data !== webui.projectData) t.keepEditorText();
            t.flushDrafts();
            const data = t._data = webui.projectData;
            t._project = data?.path;
            t._listed.clear();
            t._files.clear();
            t._active = '';
            t._editorPath = null;
            t._selected = undefined;
            t._found = null;
            t._marks = new Map();
            t.drawTabs();
            t.drawFile();
            const state = t.state();
            await t.listFolder('');
            for (const dir of [...state.expanded]) {
                if (t._data !== data) return;
                await t.listFolder(dir, { quiet: true });
            }
            if (t._data !== data) return;
            t.drawTree();
            t.loadGitMarks();
            for (const path of [...state.open]) {
                if (t._data !== data) return;
                await t.readFile(path, { quiet: true });
            }
            if (t._data !== data) return;
            state.open = state.open.filter(path => t._files.has(path));
            if (t._files.has(state.active)) {
                t._selected = state.active;
                t.drawTree();
            }
            t.show(t._files.has(state.active) ? state.active : state.open[0] || '');
        },
        /** This project's explorer state. */
        state() {
            return explorerState(this._data);
        },
        /** Lists a folder's entries. A folder that is gone is closed rather than said, when `quiet`. */
        async listFolder(dir, { quiet = false } = {}) {
            const t = this;
            const data = t._data;
            const error = quiet ? () => undefined : err => actionNote(t._tree, `${err}`, 'danger');
            const entries = await webui.proxy.explorer.list(dir, error);
            // Another project opened meanwhile.
            if (t._data !== data) return false;
            if (!Array.isArray(entries)) {
                t._listed.delete(dir);
                const state = t.state();
                state.expanded = state.expanded.filter(path => path !== dir && !path.startsWith(`${dir}/`));
                return false;
            }
            t._listed.set(dir, entries);
            return true;
        },
        isExpanded(dir) {
            return this.state().expanded.includes(dir);
        },
        async toggleFolder(dir, open) {
            const t = this;
            const state = t.state();
            const expanded = t.isExpanded(dir);
            if (open === undefined) open = !expanded;
            if (open && !expanded) {
                if (!t._listed.has(dir) && !await t.listFolder(dir)) return;
                state.expanded.push(dir);
            } else if (!open && expanded) {
                state.expanded = state.expanded.filter(path => path !== dir);
            }
            t.keepState();
            t.drawTree();
        },
        /** Lists again every folder shown, as after something outside Task Proxy changed the files. */
        async refresh() {
            const t = this;
            clearActionNote(t._tree);
            const dirs = ['', ...t.state().expanded];
            for (const dir of dirs) await t.listFolder(dir, { quiet: dir !== '' });
            t.drawTree();
            t.loadGitMarks();
            t.checkOnDisk();
        },
        /** Marks changed files, and the folders holding them, from each repo's changes. */
        async loadGitMarks() {
            const t = this;
            const project = t._project;
            const repos = await webui.proxy.git.getRepos(() => undefined);
            if (!Array.isArray(repos) || project !== t._project) return;
            const marks = new Map();
            for (const found of repos) {
                // Windows names nested repos with backslashes, and the tree's paths use slashes.
                const repo = `${found ?? ''}`.replace(/\\/g, '/');
                const changes = await webui.proxy.git.getChanges(found, () => undefined);
                if (!Array.isArray(changes) || project !== t._project) continue;
                for (const line of changes) {
                    if (!line || line.length < 4) continue;
                    let file = line.slice(3).trim().replace(/^"|"$/g, '');
                    if (file.includes(' -> ')) file = file.split(' -> ').pop();
                    const path = joinPath(repo, file.replace(/\/$/, ''));
                    const mark = gitMark(line.slice(0, 2));
                    marks.set(path, mark);
                    for (let dir = parentOf(path); dir; dir = parentOf(dir)) if (!marks.has(dir)) marks.set(dir, 'modified');
                }
            }
            t._marks = marks;
            t.drawTree();
        },
        /** The folder new files go in: the selected folder, the selected file's folder, or the root. */
        targetFolder() {
            const t = this;
            const selected = t._selected || '';
            const entry = t.entryOf(selected);
            if (entry?.dir) return selected;
            return entry ? parentOf(selected) : '';
        },
        entryOf(path) {
            const t = this;
            return (t._listed.get(parentOf(path)) || []).find(entry => entry.path === path);
        },
        /** The filter: with text, the tree shows the project's files that match by name, from search_project_files. */
        onFilter() {
            const t = this;
            clearTimeout(t._filterTimer);
            t._filterTimer = setTimeout(async () => {
                const text = t._filter.value.trim();
                t._filterText = text;
                if (!text) {
                    t._found = null;
                    t.drawTree();
                    return;
                }
                const pattern = /[*?]/.test(text) ? text : `*${text}*`;
                const found = await webui.proxy.searchProjectFiles(pattern, '', err => actionNote(t._tree, `${err}`, 'danger'));
                if (text !== t._filterText) return;
                t._found = (Array.isArray(found) ? found : []).map(item => `${item.value ?? item.id ?? item}`.replace(/\\/g, '/')).sort();
                t.drawTree();
            }, 200);
        },
        /** Draws the tree from the folders listed, or the files the filter found. */
        drawTree() {
            const t = this;
            const rows = [];
            const hide = t._hideIgnored.checked;
            if (t._found) {
                for (const path of t._found) rows.push(t.row({ name: nameOf(path), path, dir: false, ignored: false }, 1, parentOf(path)));
                if (!rows.length) rows.push(Object.assign(document.createElement('div'), { className: 'tree-empty', textContent: 'No files match.' }));
            } else {
                const walk = (dir, level) => {
                    for (const entry of t._listed.get(dir) || []) {
                        if (hide && entry.ignored) continue;
                        rows.push(t.row(entry, level));
                        if (entry.dir && t.isExpanded(entry.path)) walk(entry.path, level + 1);
                    }
                };
                walk('', 1);
                if (!rows.length && t._listed.has('')) rows.push(Object.assign(document.createElement('div'), { className: 'tree-empty', textContent: 'This project has no files.' }));
            }
            // Tab reaches the tree at one row: the selected one, or the first.
            const items = rows.filter(row => row.classList.contains('row'));
            if (items.length && !items.some(row => row.tabIndex === 0)) items[0].tabIndex = 0;
            const focused = t.shadowRoot?.activeElement?.dataset?.path;
            t._tree.replaceChildren(...rows);
            if (focused !== undefined) t.rowOf(focused)?.focus();
        },
        row(entry, level, folder) {
            const t = this;
            const row = document.createElement('div');
            row.className = 'row';
            row.setAttribute('role', 'treeitem');
            row.setAttribute('aria-level', `${level}`);
            row.dataset.path = entry.path;
            row.tabIndex = t._selected !== undefined && entry.path === t._selected ? 0 : -1;
            row.setAttribute('aria-selected', `${entry.path === t._selected}`);
            row.draggable = true;
            row.style.paddingLeft = `${(level - 1) * 1.1 + 0.3}em`;
            if (entry.dir) {
                row.dataset.dir = '';
                row.setAttribute('aria-expanded', `${t.isExpanded(entry.path)}`);
            }
            if (entry.ignored) row.classList.add('ignored');
            if (entry.link) row.classList.add('link');
            const icon = webui.create('webui-icon', {
                icon: entry.dir ? (t.isExpanded(entry.path) ? 'folder-open|theme:warning' : 'folder|theme:warning') : 'file|theme:info',
            });
            const name = document.createElement('span');
            name.className = 'name';
            name.textContent = entry.name;
            row.title = entry.path + (entry.ignored ? ' (ignored by .gitignore)' : '') + (entry.link ? ' (link)' : '');
            row.append(icon, name);
            if (folder) {
                const where = document.createElement('span');
                where.className = 'where';
                where.textContent = folder;
                row.append(where);
            }
            const mark = t._marks.get(entry.path);
            if (mark) {
                const badge = document.createElement('span');
                badge.className = `mark ${mark}`;
                badge.textContent = mark === 'added' ? 'A' : mark === 'deleted' ? 'D' : 'M';
                badge.title = markTitles[mark];
                row.append(badge);
                row.dataset.git = mark;
            }
            if (t.isDirty(t._files.get(entry.path)) || draftOf(t._data, entry.path)) {
                const dot = document.createElement('span');
                dot.className = 'unsaved';
                dot.textContent = '●';
                dot.title = 'Has changes that aren\'t saved';
                row.append(dot);
            }
            return row;
        },
        rowOf(path) {
            return [...this._tree.querySelectorAll('.row')].find(row => row.dataset.path === path) || null;
        },
        select(path) {
            const t = this;
            t._selected = path;
            t._tree.querySelectorAll('.row').forEach(row => {
                const on = row.dataset.path === path;
                row.setAttribute('aria-selected', `${on}`);
                row.tabIndex = on ? 0 : -1;
            });
        },
        onTreeClick(ev) {
            const t = this;
            const row = ev.target.closest?.('.row');
            if (!row || row.querySelector('input.rename')) return;
            const path = row.dataset.path;
            t.select(path);
            if (row.hasAttribute('data-dir')) t.toggleFolder(path);
            else t.open(path);
        },
        onTreeKey(ev) {
            const t = this;
            const row = ev.target.closest?.('.row');
            if (!row || ev.target.localName === 'input') return;
            const rows = [...t._tree.querySelectorAll('.row')];
            const at = rows.indexOf(row);
            const path = row.dataset.path;
            const dir = row.hasAttribute('data-dir');
            const focus = next => {
                if (!next) return;
                t.select(next.dataset.path);
                next.focus();
            };
            switch (ev.key) {
                case 'ArrowDown':
                    focus(rows[at + 1]);
                    break;
                case 'ArrowUp':
                    focus(rows[at - 1]);
                    break;
                case 'ArrowRight':
                    if (dir && !t.isExpanded(path)) t.toggleFolder(path, true);
                    else focus(rows[at + 1]);
                    break;
                case 'ArrowLeft':
                    if (dir && t.isExpanded(path)) t.toggleFolder(path, false);
                    else focus(t.rowOf(parentOf(path)));
                    break;
                case 'Enter':
                case ' ':
                    if (dir) t.toggleFolder(path);
                    else t.open(path);
                    break;
                case 'F2':
                    t.startRename(path);
                    break;
                case 'Delete':
                    t.confirmDelete(path);
                    break;
                case 'ContextMenu':
                    t.onContextMenu(ev);
                    break;
                case 'F10':
                    if (!ev.shiftKey) return;
                    t.onContextMenu(ev);
                    break;
                default:
                    return;
            }
            ev.preventDefault();
        },
        onContextMenu(ev) {
            const t = this;
            const row = ev.target.closest?.('.row');
            ev.preventDefault();
            ev.stopPropagation();
            const path = row?.dataset.path ?? '';
            const dir = !row || row.hasAttribute('data-dir');
            if (row) t.select(path);
            const folder = dir ? path : parentOf(path);
            const items = [
                ['New File', () => t.startCreate(folder, false)],
                ['New Folder', () => t.startCreate(folder, true)],
            ];
            if (row) {
                items.push(['Rename', () => t.startRename(path)], ['Delete', () => t.confirmDelete(path)]);
            }
            items.push(
                ['Copy Path', () => t.copyPath(path, row)],
                // A browser using this computer remotely can't open the computer's file manager.
                ...(webui.proxy.remote ? [] : [['Reveal in File Manager', () => t.reveal(path, row)]]),
                ['Open Terminal Here', () => t.terminalHere(folder, row)],
            );
            // From the keyboard, the menu opens by the row.
            const box = row?.getBoundingClientRect?.();
            const x = Number(ev.clientX) || box?.left || 0;
            const y = Number(ev.clientY) || box?.bottom || 0;
            t.showMenu(x, y, items);
        },
        showMenu(x, y, items) {
            const t = this;
            t.closeMenu();
            const menu = document.createElement('div');
            menu.className = 'app-image-menu explorer-menu';
            menu.setAttribute('role', 'menu');
            for (const [label, action] of items) {
                const button = document.createElement('button');
                button.type = 'button';
                button.setAttribute('role', 'menuitem');
                button.textContent = label;
                button.addEventListener('click', () => {
                    t.closeMenu();
                    action();
                });
                menu.append(button);
            }
            menu.style.left = `${Math.max(0, Math.min(x, window.innerWidth - 220))}px`;
            menu.style.top = `${Math.max(0, Math.min(y, window.innerHeight - items.length * 36 - 10))}px`;
            menu.addEventListener('keydown', ev => {
                const buttons = [...menu.querySelectorAll('button')];
                const at = buttons.indexOf(document.activeElement);
                if (ev.key === 'ArrowDown') buttons[(at + 1) % buttons.length].focus();
                else if (ev.key === 'ArrowUp') buttons[(at - 1 + buttons.length) % buttons.length].focus();
                else if (ev.key === 'Escape') t.closeMenu();
                else return;
                ev.preventDefault();
            });
            t._closeOnClick = event => { if (!event.composedPath().includes(menu)) t.closeMenu(); };
            document.addEventListener('mousedown', t._closeOnClick, true);
            document.body.append(menu);
            t._menu = menu;
            menu.querySelector('button')?.focus();
        },
        closeMenu() {
            const t = this;
            t._menu?.remove();
            t._menu = null;
            if (t._closeOnClick) document.removeEventListener('mousedown', t._closeOnClick, true);
            t._closeOnClick = null;
        },
        async copyPath(path, row) {
            const t = this;
            const copied = await webui.proxy.copyText(path || '.', err => actionNote(t._tree, `${err}`, 'danger'));
            if (copied !== undefined) actionNote(t._tree, `Copied ${path || 'the project folder'}'s path.`, 'success');
        },
        async reveal(path) {
            const t = this;
            clearActionNote(t._tree);
            await webui.proxy.explorer.reveal(path, err => actionNote(t._tree, `${err}`, 'danger'));
        },
        /** A terminal in the Terminal Manager, started in the folder, that stays open for commands. */
        async terminalHere(folder) {
            const t = this;
            const helpers = webui.proxy.terminalHelpers;
            const name = `Terminal: ${folder || '.'}`;
            // Stops if the folder can't be entered, rather than leaving a prompt somewhere else.
            const script = `$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath ${quotePowerShell(folder || '.')}\n$Host.EnterNestedPrompt()`;
            try {
                helpers.ensureListeners();
                await helpers.runScript(name, script);
                helpers.getState().activeId = name;
                document.querySelector('app-terminals')?.openDrawer({ run: true, terminalId: name });
            } catch (err) {
                actionNote(t._tree, `${err}`, 'danger');
            }
        },
        /** Puts a name box in the tree, in `folder`, for a new file or folder. */
        startCreate(folder, dir) {
            const t = this;
            const finish = async name => {
                if (!name) {
                    t.drawTree();
                    return;
                }
                const path = joinPath(folder, name.replace(/\\/g, '/').replace(/^\/+|\/+$/g, ''));
                clearActionNote(t._tree);
                const made = await webui.proxy.explorer.create(path, dir, err => actionNote(t._tree, `${err}`, 'danger'));
                if (!made) {
                    t.drawTree();
                    return;
                }
                await t.reloadFolders(parentOf(path));
                t.select(path);
                t.drawTree();
                if (dir) await t.toggleFolder(path, true);
                else await t.open(path);
            };
            const show = async () => {
                if (folder && !t.isExpanded(folder)) await t.toggleFolder(folder, true);
                const input = t.nameInput('', dir ? 'New folder name' : 'New file name', finish);
                const holder = document.createElement('div');
                holder.className = 'row editing';
                const parentRow = folder ? t.rowOf(folder) : null;
                const level = parentRow ? Number(parentRow.getAttribute('aria-level')) + 1 : 1;
                holder.style.paddingLeft = `${(level - 1) * 1.1 + 0.3}em`;
                holder.append(webui.create('webui-icon', { icon: dir ? 'folder|theme:warning' : 'file|theme:info' }), input);
                if (parentRow) parentRow.after(holder);
                else t._tree.prepend(holder);
                input.focus();
            };
            show();
        },
        /** Lists a folder again, and each folder above it that the new path made. */
        async reloadFolders(dir) {
            const t = this;
            const dirs = [];
            for (let at = dir; ; at = parentOf(at)) {
                dirs.unshift(at);
                if (!at) break;
            }
            for (const folder of dirs) if (folder === '' || t._listed.has(folder) || t.isExpanded(folder)) await t.listFolder(folder, { quiet: true });
        },
        /** A name box: Enter keeps the name, Escape or leaving it cancels. */
        nameInput(value, label, finish) {
            const input = document.createElement('input');
            input.type = 'text';
            input.className = 'rename';
            input.value = value;
            input.setAttribute('aria-label', label);
            input.spellcheck = false;
            let done = false;
            const end = name => {
                if (done) return;
                done = true;
                finish(name);
            };
            input.addEventListener('keydown', ev => {
                ev.stopPropagation();
                if (ev.key === 'Enter') {
                    ev.preventDefault();
                    end(input.value.trim());
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    end('');
                }
            });
            input.addEventListener('blur', () => end(''));
            input.addEventListener('click', ev => ev.stopPropagation());
            return input;
        },
        startRename(path) {
            const t = this;
            const row = t.rowOf(path);
            if (!row || !path) return;
            const label = row.querySelector('.name');
            const input = t.nameInput(nameOf(path), `Rename ${nameOf(path)}`, async name => {
                if (!name || name === nameOf(path)) {
                    t.drawTree();
                    return;
                }
                await t.move(path, joinPath(parentOf(path), name));
            });
            label.replaceWith(input);
            input.focus();
            const dot = input.value.lastIndexOf('.');
            input.setSelectionRange(0, dot > 0 && !row.hasAttribute('data-dir') ? dot : input.value.length);
        },
        /** Renames or moves a file or folder, and keeps its open tabs, drafts and expanded folders with it. */
        async move(from, to) {
            const t = this;
            clearActionNote(t._tree);
            const moved = await webui.proxy.explorer.rename(from, to, err => actionNote(t._tree, `${err}`, 'danger'));
            if (!moved) {
                t.drawTree();
                return false;
            }
            t.keepEditorText();
            const rename = path => path === from ? to : path.startsWith(`${from}/`) ? to + path.slice(from.length) : path;
            const state = t.state();
            state.expanded = state.expanded.map(rename);
            state.open = state.open.map(rename);
            state.active = rename(state.active);
            const kept = drafts(t._data);
            if (kept) {
                for (const path of Object.keys(kept)) {
                    if (rename(path) !== path) {
                        kept[rename(path)] = kept[path];
                        delete kept[path];
                    }
                }
            }
            // The same file objects move, so a save still waiting finds its file, and the editor keeps its text.
            const files = new Map();
            for (const [path, file] of t._files) {
                file.path = rename(path);
                files.set(file.path, file);
            }
            t._files = files;
            if (t._active) t._active = rename(t._active);
            if (t._editorPath) t._editorPath = rename(t._editorPath);
            for (const dir of [...t._listed.keys()]) if (rename(dir) !== dir || dir === from) t._listed.delete(dir);
            await t.reloadFolders(parentOf(from));
            await t.reloadFolders(parentOf(to));
            // The folders left open inside what moved are listed again where they are now.
            for (const dir of [...state.expanded]) if (dir === to || dir.startsWith(`${to}/`)) await t.listFolder(dir, { quiet: true });
            t.keepState();
            webui.proxy.syncProjectData();
            t._selected = to;
            t.drawTree();
            t.drawTabs();
            if (t._active) t.drawFile();
            return true;
        },
        confirmDelete(path) {
            const t = this;
            if (!path) return;
            const entry = t.entryOf(path);
            const what = entry?.dir ? 'folder' : 'file';
            webui.dialog({
                title: `Delete ${what}`,
                content: `<p>Move the ${what} <strong>${escape(path)}</strong>${entry?.dir ? ' and everything in it' : ''} to the trash?</p>`,
                confirm: 'Move to Trash',
                cancel: 'Cancel',
                onconfirm: async () => {
                    clearActionNote(t._tree);
                    // The dialog closes either way, so what happened is said by the tree.
                    const removed = await webui.proxy.explorer.remove(path, err => actionNote(t._tree, `${err}`, 'danger'));
                    if (!removed) return true;
                    const gone = other => other === path || other.startsWith(`${path}/`);
                    const state = t.state();
                    state.expanded = state.expanded.filter(dir => !gone(dir));
                    for (const open of [...t._files.keys()]) if (gone(open)) t.closeTab(open, { force: true });
                    const kept = drafts(t._data);
                    if (kept) for (const draft of Object.keys(kept)) if (gone(draft)) delete kept[draft];
                    await t.listFolder(parentOf(path), { quiet: true });
                    t.keepState();
                    webui.proxy.syncProjectData();
                    t.drawTree();
                    actionNote(t._tree, `Moved ${path} to the trash.`, 'success');
                    return true;
                },
            });
        },
        onDragStart(ev) {
            const row = ev.target.closest?.('.row');
            if (!row || !ev.dataTransfer) return;
            ev.dataTransfer.setData('application/x-taskproxy-path', row.dataset.path);
            ev.dataTransfer.effectAllowed = 'move';
        },
        onDragOver(ev) {
            const row = ev.target.closest?.('.row');
            if (!ev.dataTransfer?.types?.includes('application/x-taskproxy-path')) return;
            if (row && !row.hasAttribute('data-dir')) return;
            ev.preventDefault();
            ev.dataTransfer.dropEffect = 'move';
        },
        async onDrop(ev) {
            const t = this;
            const from = ev.dataTransfer?.getData('application/x-taskproxy-path');
            if (!from) return;
            ev.preventDefault();
            const row = ev.target.closest?.('.row');
            const folder = row?.hasAttribute('data-dir') ? row.dataset.path : '';
            const to = joinPath(folder, nameOf(from));
            if (to === from || folder === from || folder.startsWith(`${from}/`)) return;
            await t.move(from, to);
        },
        /** Opens a file in a tab and shows it. */
        async open(path) {
            const t = this;
            const data = t._data;
            if (!t._files.has(path) && !await t.readFile(path)) return;
            if (t._data !== data) return;
            const state = t.state();
            if (!state.open.includes(path)) state.open.push(path);
            t.show(path);
        },
        /**
         * Reads a file as it is on disk, with its draft unless `withDraft` is false: the file for its tab, or undefined
         * when it couldn't be read or another project opened meanwhile.
         */
        async readEntry(path, { quiet = false, withDraft = true } = {}) {
            const t = this;
            const data = t._data;
            const error = quiet ? () => undefined : err => actionNote(t._tree, `${err}`, 'danger');
            const read = await webui.proxy.explorer.read(path, error);
            if (!read || t._data !== data) return undefined;
            const file = { path, ...read, saved: lf(read.text) };
            const draft = withDraft ? draftOf(data, path) : undefined;
            if (draft && file.text !== null && file.text !== undefined) {
                file.draft = draft.text;
                // The file changed on disk after the changes began, which saving will ask about.
                file.changedUnder = draft.hash !== read.hash;
                file.hash = draft.hash;
                file.saved = draft.saved;
            }
            return file;
        },
        /** Reads a file into its tab, with its draft when it has one. */
        async readFile(path, options) {
            const t = this;
            const file = await t.readEntry(path, options);
            if (!file) return false;
            t._files.set(path, file);
            return true;
        },
        show(path) {
            const t = this;
            t.keepEditorText();
            t._active = path;
            t.state().active = path;
            t.keepState();
            t.drawTabs();
            t.drawFile();
        },
        /** The open file as text: its draft, or what was read. */
        textOf(file) {
            return file.draft ?? file.saved ?? '';
        },
        /** The file's text now: the editor's, when it is the one shown, or its draft. */
        currentText(file) {
            const t = this;
            if (file.path === t._active && t._editorPath === file.path && t._files.get(file.path) === file) return t._editor.value;
            return t.textOf(file);
        },
        /** Takes the editor's text back into the file shown, and keeps it as its draft. */
        keepEditorText() {
            const t = this;
            const file = t._files.get(t._active);
            if (!file || file.saved === null || file.saved === undefined || t._editor.tooLarge) return;
            if (t._editorPath !== file.path) return;
            const text = t._editor.value;
            file.draft = text === file.saved ? undefined : text;
            t.keepDraft(file);
        },
        drawTabs() {
            const t = this;
            const state = t.state();
            const shown = state.open.filter(path => t._files.has(path));
            const tabs = shown.map(path => {
                const file = t._files.get(path);
                const tab = document.createElement('div');
                tab.className = 'tab';
                tab.setAttribute('role', 'tab');
                tab.dataset.path = path;
                // One tab is reached with Tab, and the arrow keys move between them.
                tab.tabIndex = path === t._active || (!shown.includes(t._active) && path === shown[0]) ? 0 : -1;
                tab.title = path;
                tab.setAttribute('aria-selected', `${path === t._active}`);
                const name = document.createElement('span');
                name.className = 'tab-name';
                name.textContent = nameOf(path);
                tab.append(name);
                if (t.isDirty(file)) {
                    const dot = document.createElement('span');
                    dot.className = 'unsaved';
                    dot.textContent = '●';
                    dot.title = 'Has changes that aren\'t saved';
                    tab.append(dot);
                }
                const close = document.createElement('button');
                close.type = 'button';
                close.className = 'close-tab';
                close.textContent = '×';
                close.tabIndex = -1;
                close.title = `Close ${nameOf(path)}`;
                close.setAttribute('aria-label', `Close ${nameOf(path)}`);
                tab.append(close);
                return tab;
            });
            const focused = t.shadowRoot?.activeElement?.closest?.('.tab')?.dataset.path;
            t._tabs.replaceChildren(...tabs);
            if (focused !== undefined) t._tabs.querySelector(`.tab[data-path="${CSS.escape(focused)}"]`)?.focus();
        },
        onTabClick(ev) {
            const t = this;
            const tab = ev.target.closest?.('.tab');
            if (!tab) return;
            if (ev.target.closest('.close-tab')) t.closeTab(tab.dataset.path);
            else if (tab.dataset.path !== t._active) t.show(tab.dataset.path);
        },
        /** Enter or Space shows the focused tab, Delete closes it, and the arrow keys, Home and End move between tabs. */
        onTabKey(ev) {
            const t = this;
            const tab = ev.target.closest?.('.tab');
            if (!tab) return;
            const tabs = [...t._tabs.querySelectorAll('.tab')];
            const at = tabs.indexOf(tab);
            const move = next => {
                if (!next) return;
                tabs.forEach(other => { other.tabIndex = other === next ? 0 : -1; });
                next.focus();
            };
            switch (ev.key) {
                case 'Enter':
                case ' ':
                    if (tab.dataset.path !== t._active) t.show(tab.dataset.path);
                    break;
                case 'Delete':
                    t.closeTab(tab.dataset.path);
                    t._tabs.querySelector('.tab[tabindex="0"]')?.focus();
                    break;
                case 'ContextMenu':
                    t.onTabMenu(ev);
                    break;
                case 'F10':
                    if (!ev.shiftKey) return;
                    t.onTabMenu(ev);
                    break;
                case 'ArrowRight':
                    move(tabs[(at + 1) % tabs.length]);
                    break;
                case 'ArrowLeft':
                    move(tabs[(at - 1 + tabs.length) % tabs.length]);
                    break;
                case 'Home':
                    move(tabs[0]);
                    break;
                case 'End':
                    move(tabs[tabs.length - 1]);
                    break;
                default:
                    return;
            }
            ev.preventDefault();
        },
        /** Shows the project's files, or the search across them, in the side pane, and focuses its box. */
        showSide(mode) {
            const t = this;
            const search = mode === 'search';
            t._filesPane.hidden = search;
            t._searchPane.hidden = !search;
            t.template.querySelectorAll('.side-modes button').forEach(button => button.setAttribute('aria-pressed', `${button.dataset.mode === mode}`));
            t._split.showPane?.('start');
            if (search) {
                const selected = t._active && t._editorPath === t._active ? t._editor.selectedText?.() : '';
                if (selected && !selected.includes('\n')) {
                    t._searchInput.value = selected;
                    t.search();
                }
                t._searchInput.focus();
                t._searchInput.select();
            }
        },
        /** Searches every file of the project for what is typed, and lists the matches by file. */
        async search() {
            const t = this;
            clearTimeout(t._searchTimer);
            const query = t._searchInput.value;
            const option = name => t._searchOptions.find(button => button.dataset.option === name)?.getAttribute('aria-pressed') === 'true';
            const asked = ++t._searchCount;
            clearActionNote(t._searchInput);
            if (!query) {
                t._searchResults.replaceChildren();
                t._searchSummary.textContent = '';
                return;
            }
            t._searchSummary.textContent = 'Searching…';
            let failed = null;
            const found = await webui.proxy.explorer.search(query, { caseSensitive: option('case'), regex: option('regex'), wholeWord: option('word') }, err => { failed = `${err}`; });
            if (asked !== t._searchCount) return;
            if (!found) {
                t._searchSummary.textContent = '';
                t._searchResults.replaceChildren();
                actionNote(t._searchInput, failed || 'The search couldn\'t be made.', 'danger');
                return;
            }
            const byFile = new Map();
            for (const match of found.matches || []) {
                if (!byFile.has(match.path)) byFile.set(match.path, []);
                byFile.get(match.path).push(match);
            }
            const count = (found.matches || []).length;
            t._searchSummary.textContent = !count
                ? 'No matches.'
                : `${count}${found.truncated ? '+' : ''} match${count === 1 ? '' : 'es'} in ${byFile.size} file${byFile.size === 1 ? '' : 's'}${found.truncated ? '. Only the first are listed: search for something more particular to see the rest.' : '.'}`;
            const groups = [];
            for (const [path, matches] of byFile) {
                const group = document.createElement('div');
                group.className = 'search-file';
                const head = document.createElement('div');
                head.className = 'search-file-name';
                head.title = path;
                head.textContent = `${path} (${matches.length})`;
                group.append(head);
                for (const match of matches) {
                    const row = document.createElement('button');
                    row.type = 'button';
                    row.className = 'place';
                    Object.assign(row.dataset, { path, line: `${match.line}`, ch: `${match.ch}`, endCh: `${match.endCh}` });
                    const number = document.createElement('span');
                    number.className = 'line-number';
                    number.textContent = `${match.line + 1}`;
                    const text = document.createElement('span');
                    text.className = 'line-text';
                    const mark = document.createElement('mark');
                    mark.textContent = match.text;
                    text.append(match.before.trimStart(), mark, match.after);
                    row.append(number, text);
                    group.append(row);
                }
                groups.push(group);
            }
            t._searchResults.replaceChildren(...groups);
        },
        /** A tab's menu, from a right-click, Shift+F10 or the menu key: closing it, the others, or those beside it. */
        onTabMenu(ev) {
            const t = this;
            const tab = ev.target.closest?.('.tab');
            if (!tab) return;
            ev.preventDefault();
            ev.stopPropagation();
            const path = tab.dataset.path;
            const open = t.state().open.filter(other => t._files.has(other));
            const at = open.indexOf(path);
            const left = open.slice(0, at);
            const right = open.slice(at + 1);
            // Only what would close something is offered. Changes not saved are kept as drafts, so nothing is asked.
            const items = [['Close', () => t.closeTabs([path])]];
            if (left.length || right.length) items.push(['Close Others', () => t.closeTabs([...left, ...right])]);
            if (left.length) items.push(['Close to the Left', () => t.closeTabs(left)]);
            if (right.length) items.push(['Close to the Right', () => t.closeTabs(right)]);
            items.push(['Close All', () => t.closeTabs(open)]);
            const box = tab.getBoundingClientRect?.();
            const x = Number(ev.clientX) || box?.left || 0;
            const y = Number(ev.clientY) || box?.bottom || 0;
            t.showMenu(x, y, items);
        },
        closeTabs(paths) {
            const t = this;
            for (const path of paths) t.closeTab(path);
            t._tabs.querySelector('.tab[tabindex="0"]')?.focus();
        },
        /** Closes a tab. Its unsaved changes are kept as a draft, which opens with it next time. */
        closeTab(path, { force = false } = {}) {
            const t = this;
            if (path === t._active) t.keepEditorText();
            const state = t.state();
            const at = state.open.indexOf(path);
            state.open = state.open.filter(open => open !== path);
            if (force) {
                const kept = drafts(t._data);
                if (kept && Object.hasOwn(kept, path)) {
                    delete kept[path];
                    t.syncSoon();
                }
            } else if (t._files.has(path)) {
                t.keepDraft(t._files.get(path));
            }
            t._files.delete(path);
            if (path === t._active) {
                t._editorPath = null;
                t._active = '';
                t.show(state.open[Math.min(at, state.open.length - 1)] || '');
            } else {
                t.keepState();
                t.drawTabs();
            }
        },
        isDirty(file) {
            return !!file && file.draft !== undefined && file.draft !== file.saved;
        },
        /** Draws the file shown: the editor, the drawn preview, or the file preview. */
        drawFile() {
            const t = this;
            const file = t._files.get(t._active);
            t._empty.hidden = !!file;
            t._toolbar.hidden = !file;
            t._editor.hidden = true;
            t._frame.hidden = true;
            t._iconPreview.hidden = true;
            t._preview.hidden = true;
            t._note.hidden = true;
            clearActionNote(t._btnSave);
            t._fileTools.hidden = true;
            t._scriptTools.hidden = true;
            if (!file) {
                t._pathLabel.textContent = '';
                return;
            }
            t._pathLabel.textContent = file.path;
            const isText = file.saved !== null && file.saved !== undefined;
            const kind = isText ? fileRenderKind(file.path, t.textOf(file)) : '';
            t._renderToggle.hidden = !kind;
            const preview = kind && t._renderMode === 'preview';
            t._renderToggle.querySelectorAll('button').forEach(button => {
                const on = button.dataset.mode === (preview ? 'preview' : 'raw');
                button.setAttribute('aria-pressed', `${on}`);
            });
            t._btnSave.hidden = !isText;
            t._btnRevert.hidden = !isText;
            if (!isText) {
                t.showPreview(file);
                return;
            }
            if (t._editorPath !== file.path) {
                t._editorPath = file.path;
                t._editor.setValue(t.textOf(file), file.path, file.saved);
            }
            if (preview) {
                const text = t._editor.value;
                if (kind === 'icon') {
                    t._iconPreview.hidden = false;
                    drawIconPreview(t._iconPreview, () => t._editor.value);
                } else {
                    t._frame.hidden = false;
                    const page = filePreviewDocument(kind, text);
                    if (t._frame.getAttribute('srcdoc') !== page) t._frame.srcdoc = page;
                }
            } else {
                t._editor.hidden = false;
            }
            if (t._editor.tooLarge) {
                t._note.hidden = false;
                t._note.textContent = 'This file is too large to edit here, so it is shown read-only.';
            }
            // Any text file can be written with AI, a PowerShell script with the instructions for scripts.
            t._fileTools.hidden = t._editor.tooLarge;
            const integration = isPowerShell(file.path) ? 'scripts' : 'files';
            if (t._ai.getAttribute('integration') !== integration) t._ai.setAttribute('integration', integration);
            t._ai.setAttribute('ask', isPowerShell(file.path)
                ? 'What should the script do? Describe it, or how to change it.'
                : `What should change in ${nameOf(file.path)}? Describe it.`);
            t._ai.refresh?.();
            t.drawScriptTools(file);
            if (file.changedUnder) actionNote(t._btnSave, 'This file changed on disk after you began changing it. Saving will ask before it replaces it. Revert shows the file as it is now, without your changes.', 'warning');
            t.refreshButtons();
        },
        async showPreview(file) {
            const t = this;
            // Previews stream from a server on the computer, which a browser elsewhere can't reach.
            if (webui.proxy.remote) {
                t._note.hidden = false;
                t._note.textContent = file.large
                    ? 'This file is too large to show as text, and files that aren\'t text can only be shown on the computer itself.'
                    : 'Files that aren\'t text can only be shown on the computer itself.';
                return;
            }
            if (file.large) {
                t._note.hidden = false;
                t._note.textContent = 'This file is too large to show as text.';
            }
            const url = await webui.proxy.projectFileUrl(file.path, err => actionNote(t._btnSave, `${err}`, 'danger'));
            if (!url || t._files.get(t._active) !== file) return;
            await customElements.whenDefined('webui-file-preview');
            if (t._files.get(t._active) !== file) return;
            if (typeof t._preview.setFile !== 'function') customElements.upgrade(t._preview);
            t._preview.hidden = false;
            t._preview.setFile({ name: nameOf(file.path), url, size: file.size });
        },
        refreshButtons() {
            const t = this;
            const file = t._files.get(t._active);
            const dirty = !!file && t._editorPath === file.path && t._editor.dirty;
            const readOnly = t._editor.tooLarge;
            t._btnSave.disabled = !dirty || readOnly || !!file?.saving;
            t._btnSave.title = dirty ? 'Save the changes (Ctrl+S)' : 'This file has no changes to save';
            t._btnRevert.disabled = !dirty && !file?.changedUnder;
            t._btnRevert.title = 'Drop the changes and show the file as it is on disk';
            // A PowerShell script open as text runs from its saved file, so changes are saved first.
            const runnable = !!file && isPowerShell(file.path) && file.saved !== null && file.saved !== undefined;
            t._btnRun.hidden = !runnable;
            t._btnRun.textContent = dirty ? 'Save and Run' : 'Run';
            t._btnRun.disabled = !runnable || !!file?.saving || (dirty && readOnly);
            t._btnRun.title = dirty
                ? 'Save the changes, then run the script in the Terminal Manager'
                : 'Run the script in the Terminal Manager, in the project\'s folder';
        },
        /** A script's parameter values, kept with the project by file: `{name: value}`, a switch true or false. */
        paramValues(path) {
            const state = this.state();
            state.params ??= {};
            if (!Object.hasOwn(state.params, path) || typeof state.params[path] !== 'object') state.params[path] = {};
            return state.params[path];
        },
        /** A PowerShell script's tools: an input for each parameter of its param() block, and the command it runs. */
        drawScriptTools(file) {
            const t = this;
            if (!file || !isPowerShell(file.path) || file.saved === null || file.saved === undefined) {
                t._scriptTools.hidden = true;
                return;
            }
            t._scriptTools.hidden = false;
            const params = parseScriptParams(t.currentText(file));
            const drawn = [...t._params.children].map(el => `${el.dataset.param}|${el.dataset.switch ?? ''}`).join(',');
            if (drawn !== params.map(p => `${p.name}|${p.isSwitch ? '1' : ''}`).join(',') || t._paramsFor !== file.path) {
                t._paramsFor = file.path;
                const values = t.paramValues(file.path);
                t._params.replaceChildren(...params.map(param => {
                    const label = document.createElement('label');
                    label.className = param.isSwitch ? 'param switch' : 'param';
                    label.dataset.param = param.name;
                    if (param.isSwitch) label.dataset.switch = '1';
                    const input = document.createElement('input');
                    input.dataset.param = param.name;
                    if (param.isSwitch) {
                        input.type = 'checkbox';
                        input.checked = values[param.name] === true;
                        label.append(input, ` -${param.name}`);
                    } else {
                        input.type = 'text';
                        input.value = typeof values[param.name] === 'string' ? values[param.name] : '';
                        input.setAttribute('aria-label', param.name);
                        const name = document.createElement('span');
                        name.textContent = `-${param.name}`;
                        label.append(name, input);
                    }
                    return label;
                }));
            }
            t.drawCommand();
        },
        onParam(ev) {
            const t = this;
            const input = ev.target.closest?.('input[data-param]');
            if (!input || !t._active) return;
            const values = t.paramValues(t._active);
            values[input.dataset.param] = input.type === 'checkbox' ? input.checked : input.value;
            t.keepState();
            t.drawCommand();
        },
        clearParams() {
            const t = this;
            if (!t._active) return;
            t.state().params ??= {};
            t.state().params[t._active] = {};
            t._params.querySelectorAll('input[data-param]').forEach(input => {
                if (input.type === 'checkbox') input.checked = false;
                else input.value = '';
            });
            t.keepState();
            t.drawCommand();
        },
        /** The arguments the parameters give, for the parameters the script has now. */
        scriptArgs(file) {
            const t = this;
            const values = t.paramValues(file.path);
            const args = [];
            for (const param of parseScriptParams(t.currentText(file))) {
                const value = values[param.name];
                if (param.isSwitch) {
                    if (value === true) args.push(`-${param.name}`);
                } else if (typeof value === 'string' && value !== '') {
                    args.push(`-${param.name}`, value);
                }
            }
            return args;
        },
        /** The command the script runs as, to read or copy: from the project's folder, or with the full path. */
        drawCommand() {
            const t = this;
            const file = t._files.get(t._active);
            if (!file || !isPowerShell(file.path)) return;
            const root = `${t._data?.path || ''}`.replace(/\\/g, '/').replace(/\/+$/, '');
            const path = t._fullPath.checked && root ? `${root}/${file.path}` : `./${file.path}`;
            const quote = text => `'${text.replace(/'/g, "''")}'`;
            const parts = [/[\s'"$`&;(){}]/.test(path) ? `& ${quote(path)}` : path];
            const values = t.paramValues(file.path);
            for (const param of parseScriptParams(t.currentText(file))) {
                const value = values[param.name];
                if (param.isSwitch) {
                    if (value === true) parts.push(`-${param.name}`);
                } else if (typeof value === 'string' && value !== '') {
                    parts.push(`-${param.name}`, quote(value));
                }
            }
            t._command.textContent = parts.join(' ');
            const has = Object.values(t.paramValues(file.path)).some(value => value === true || (typeof value === 'string' && value !== ''));
            t._btnClearParams.disabled = !has;
            t._btnClearParams.title = has ? 'Clear every parameter\'s value' : 'No parameter has a value to clear';
            t._params.hidden = !t._params.children.length;
            t._btnClearParams.hidden = !t._params.children.length;
        },
        /**
         * Writes or changes the file shown with AI. The draft becomes the file's change, not saved, for the user to check
         * and save, and goes to the file it was asked for, whichever is shown when it arrives.
         */
        async writeWithAi({ model, requestId, asked, isCurrent }) {
            const t = this;
            const file = t._files.get(t._active);
            if (!file || file.saved === null || file.saved === undefined) throw 'Open a text file to write it with AI.';
            const data = t._data;
            const path = file.path;
            const script = isPowerShell(path);
            const current = t.currentText(file);
            // Longer than any run of backticks in the file, so the file can't end its own fence.
            const fence = '`'.repeat(Math.max(2, ...(current.match(/`+/g) || []).map(run => run.length)) + 1);
            const context = current.trim()
                ? `The file ${path} now:\n\n${fence}${script ? 'powershell' : ''}\n${current}\n${fence}`
                : `The file is ${path}, and it is empty.`;
            const request = current.trim() ? `${asked}\n\nReply with the whole file as it should be.` : asked;
            const draft = await webui.proxy.ai.write({ integration: script ? 'scripts' : 'files', model, requestId, request, context });
            if (!isCurrent()) return;
            if (typeof draft !== 'string' || !draft.trim()) throw 'The AI answer was empty, so the file was left as it was. Try again, or with another model.';
            const text = unfence(draft);
            const open = t._data === data && t._files.get(path);
            const now = open ? t.currentText(open) : (draftOf(data, path)?.text ?? current);
            // What was typed while it wrote is kept, and the draft, written from the file before, is not used.
            if (now !== current) throw `${nameOf(path)} changed while AI was writing, so the draft wasn't used, to keep your changes. Write with AI again to start from the file as it is now.`;
            if (open && t._active === path && t._editorPath === path && t.isConnected) {
                t._editor.setText(text);
                t._editor.focus();
            } else if (open) {
                open.draft = text === open.saved ? undefined : text;
                t.keepDraft(open);
                t.drawTabs();
            } else {
                // The page or project changed meanwhile: the draft waits with the file's project, for when it opens.
                const kept = drafts(data, true);
                if (!kept) return;
                kept[path] = { text, saved: file.saved, hash: file.hash };
                if (data === webui.projectData) webui.proxy.syncProjectData();
                else webui.proxy.saveProjectData(undefined, data);
                return;
            }
            if (t._active === path) actionNote(t._btnSave, 'Written with AI, and not saved yet. Check it, then Save it, or Revert.', 'warning');
        },
        /** Runs the PowerShell script shown, as saved, in the Terminal Manager, saving its changes first. */
        async runFile() {
            const t = this;
            const file = t._files.get(t._active);
            if (!file || !isPowerShell(file.path) || t._btnRun.disabled) return;
            clearActionNote(t._btnRun);
            // What runs is the file on disk, so changes not saved would be left out: a save that fails runs nothing.
            if (t._editorPath === file.path && t._editor.dirty && !await t.saveFile(file, t._editor.value, false)) return;
            const helpers = webui.proxy.terminalHelpers;
            try {
                helpers.ensureListeners();
                const result = await helpers.runScript(file.path, file.saved, t.scriptArgs(file));
                helpers.getState().activeId = file.path;
                document.querySelector('app-terminals')?.openDrawer({ run: true, terminalId: file.path });
                actionNote(t._btnRun, result === 'Queued' ? `${nameOf(file.path)} is queued to run.` : `${nameOf(file.path)} is running in the Terminal Manager.`, 'success');
            } catch (err) {
                actionNote(t._btnRun, `${err}`, 'danger');
            }
        },
        /** An edit in the editor: marks the tab, and keeps the draft with the project at once. */
        onEdit() {
            const t = this;
            const file = t._files.get(t._active);
            if (!file || t._editorPath !== file.path) return;
            const wasDirty = t.isDirty(file);
            file.draft = t._editor.dirty ? t._editor.value : undefined;
            if (wasDirty !== t.isDirty(file)) {
                t.drawTabs();
                if (t.rowOf(file.path)) t.drawTree();
            }
            t.refreshButtons();
            if (isPowerShell(file.path)) t.drawScriptTools(file);
            if (t._renderMode === 'preview' && fileRenderKind(file.path, file.draft ?? file.saved)) t.drawFile();
            t.keepDraft(file);
        },
        /**
         * Keeps a file's draft with its project, or forgets it once it has no changes. It is in the project's data at
         * once, and sent to Rust once typing pauses (syncSoon).
         */
        keepDraft(file) {
            const t = this;
            if (!file || !t._data?.data || t._files.get(file.path) !== file) return;
            const dirty = t.isDirty(file);
            const kept = drafts(t._data, dirty);
            if (!kept) return;
            if (dirty) {
                const draft = kept[file.path];
                if (draft && draft.text === file.draft && draft.saved === file.saved && draft.hash === file.hash) return;
                kept[file.path] = { text: file.draft, saved: file.saved, hash: file.hash };
            } else if (Object.hasOwn(kept, file.path)) {
                delete kept[file.path];
            } else {
                return;
            }
            t.syncSoon();
        },
        /** Sends this project's data to Rust once typing pauses. */
        syncSoon() {
            const t = this;
            clearTimeout(t._syncTimer);
            t._syncData = t._data;
            t._syncTimer = setTimeout(() => t.flushDrafts(), DRAFT_DELAY);
        },
        /**
         * Sends the drafts waiting to go now, to the project they belong to: through the open project's sync when
         * it is still open, or saved to that project when another has opened.
         */
        flushDrafts() {
            const t = this;
            clearTimeout(t._syncTimer);
            const data = t._syncData;
            t._syncData = null;
            if (!data?.id || !webui.proxy) return;
            if (data === webui.projectData) webui.proxy.syncProjectData();
            else webui.proxy.saveProjectData(undefined, data);
        },
        keepState() {
            webui.proxy?.syncProjectData?.();
        },
        /** The text to write, with the file's own line endings. */
        textToSave(file, text) {
            return file.eol === 'crlf' ? text.replace(/\n/g, '\r\n') : text;
        },
        /** Saves the file shown. */
        save() {
            const t = this;
            const file = t._files.get(t._active);
            if (!file || t._editorPath !== file.path || !t._editor.dirty || t._editor.tooLarge) return false;
            return t.saveFile(file, t._editor.value, false);
        },
        /**
         * Writes `text` as `file`, which may no longer be the one shown when it finishes. What was sent becomes what
         * is saved, and anything typed meanwhile stays a change.
         */
        async saveFile(file, text, force) {
            const t = this;
            if (file.saving) return false;
            const data = t._data;
            clearActionNote(t._btnSave);
            file.saving = true;
            t.refreshButtons();
            let changed = false;
            const hash = await webui.proxy.explorer.save(file.path, t.textToSave(file, text), file.hash, force, err => {
                if (/Changed on disk/i.test(`${err}`)) changed = true;
                else if (t._files.get(t._active) === file) actionNote(t._btnSave, `${err}`, 'danger');
                // The tab changed meanwhile, so there is nothing by Save to say it on.
                else appAlert(`${nameOf(file.path)} couldn't be saved: ${err}`, 'danger');
            });
            file.saving = false;
            const current = t._data === data && t._files.get(file.path) === file;
            if (changed) {
                if (current) t.askOverwrite(file, text);
                t.refreshButtons();
                return false;
            }
            if (!hash) {
                t.refreshButtons();
                return false;
            }
            file.hash = hash;
            file.saved = text;
            file.changedUnder = false;
            if (!current) {
                // Another project opened meanwhile, or the tab closed: what was saved is no longer a change there.
                const kept = drafts(data);
                if (kept && Object.hasOwn(kept, file.path) && kept[file.path].text === text) {
                    delete kept[file.path];
                    if (data === webui.projectData) webui.proxy.syncProjectData();
                    else webui.proxy.saveProjectData(undefined, data);
                }
                return true;
            }
            const now = t.currentText(file);
            file.draft = now === text ? undefined : now;
            if (t._active === file.path && t._editorPath === file.path) t._editor.markSaved(text);
            webui.proxy.lsp?.saved(file.path);
            t.keepDraft(file);
            t.drawTabs();
            t.drawTree();
            t.refreshButtons();
            if (t._active === file.path) actionNote(t._btnSave, `Saved ${nameOf(file.path)}.`, 'success');
            // Another tab is shown by now, so there is no Save button of this file's to say it by.
            else appAlert(`Saved ${nameOf(file.path)}.`, 'success');
            t.loadGitMarks();
            return true;
        },
        /**
         * Asks before overwriting a file changed on disk. The answer applies to that file of that project, with the
         * text that was sent: one changed since, or a project changed since, is asked about again rather than saved.
         */
        askOverwrite(file, text) {
            const t = this;
            const data = t._data;
            webui.dialog({
                title: 'Changed on disk',
                content: `<p><strong>${escape(file.path)}</strong> changed on disk after it was opened here.</p><p>Overwrite replaces it with your changes. To see it as it is now instead, choose Cancel, then Revert, which drops your changes.</p>`,
                confirm: 'Overwrite',
                cancel: 'Cancel',
                onconfirm: () => {
                    const same = t._data === data && t._files.get(file.path) === file && t.currentText(file) === text;
                    // The dialog has closed, so this is said in the app's alerts.
                    if (!same) appAlert(`${nameOf(file.path)} changed while you were asked, so it wasn't overwritten. Save it again to choose.`, 'warning');
                    else t.saveFile(file, text, true);
                    return true;
                },
            });
        },
        /** Drops the changes and shows the file as it is on disk. The draft is only forgotten once that has been read. */
        async revert() {
            const t = this;
            const file = t._files.get(t._active);
            if (!file) return;
            clearActionNote(t._btnSave);
            const fresh = await t.readEntry(file.path, { withDraft: false, quiet: true });
            if (!fresh) {
                if (t._files.get(t._active) === file) actionNote(t._btnSave, `${nameOf(file.path)} couldn't be read, so your changes are kept.`, 'danger');
                return;
            }
            if (t._files.get(file.path) !== file) return;
            const kept = drafts(t._data);
            if (kept && Object.hasOwn(kept, file.path)) {
                delete kept[file.path];
                t.syncSoon();
            }
            t._files.set(file.path, fresh);
            if (t._active === file.path) t._editorPath = null;
            t.drawTabs();
            t.drawTree();
            t.drawFile();
            if (t._active === file.path) actionNote(t._btnSave, `Showing ${nameOf(file.path)} as it is on disk.`, 'info');
        },
        /**
         * The window came back: files open with no changes are read again if they changed on disk, and a file with
         * changes says so.
         */
        async checkOnDisk() {
            const t = this;
            const data = t._data;
            for (const file of [...t._files.values()]) {
                if (file.saved === null || file.saved === undefined || file.saving) continue;
                const read = await webui.proxy.explorer.read(file.path, () => undefined);
                if (!read || t._data !== data || t._files.get(file.path) !== file || file.saving) continue;
                if (read.hash === file.hash) continue;
                const dirty = file.path === t._active && t._editorPath === file.path ? t._editor.dirty : t.isDirty(file);
                if (dirty) {
                    file.changedUnder = true;
                } else {
                    t._files.set(file.path, { path: file.path, ...read, saved: lf(read.text) });
                    if (file.path === t._active) t._editorPath = null;
                }
            }
            if (t._data === data && t._active) t.drawFile();
        },
        /* ---- Language features ---- */

        /** Where the caret is in the file shown, to come back to. */
        currentPlace() {
            const t = this;
            if (!t._active || t._editorPath !== t._active) return null;
            const head = t._editor.selections.at(-1)?.head || { line: 0, ch: 0 };
            return { path: t._active, line: head.line, ch: head.ch };
        },
        /** Opens a file at a place, remembering where it came from for Alt+Left. */
        async goToPlace(place, { remember = true } = {}) {
            const t = this;
            if (!place?.path) return false;
            const from = t.currentPlace();
            if (remember && from && !(from.path === place.path && from.line === place.line && from.ch === place.ch)) {
                t._back.push(from);
                if (t._back.length > 50) t._back.shift();
                t._forward = [];
            }
            if (t._active !== place.path) {
                if (t._renderMode === 'preview') t._renderMode = 'raw';
                await t.open(place.path);
            }
            if (t._active !== place.path || t._editorPath !== place.path) return false;
            const start = { line: place.line, ch: place.ch };
            const end = { line: place.endLine ?? place.line, ch: place.endCh ?? place.ch };
            t._editor.goTo(start, end);
            return true;
        },
        /** Alt+Left goes back to where Go to Definition or a list came from, Alt+Right forward again. */
        async goBack(step) {
            const t = this;
            const [from, to] = step < 0 ? [t._back, t._forward] : [t._forward, t._back];
            const place = from.pop();
            if (!place) return;
            const here = t.currentPlace();
            if (here) to.push(here);
            await t.goToPlace(place, { remember: false });
        },
        /** The language server's state for the file shown: a note by the editor when it isn't running. */
        showLanguage(status) {
            const t = this;
            const note = t._languageNote;
            note.replaceChildren();
            note.hidden = !status || status.state === 'running';
            if (note.hidden) return;
            const text = webui.create('span');
            text.textContent = status.message || `The ${status.language} language server isn't running.`;
            note.append(text);
            if (status.state === 'untrusted') {
                const trust = webui.create('button', { type: 'button', class: 'trust-language' });
                trust.textContent = 'Trust and Start';
                trust.addEventListener('click', async () => {
                    const trusted = await webui.proxy.confirmTrustProject({
                        title: 'Trust this project?',
                        about: `A language server reads the project and can run its code, such as build scripts. Trust this project to start ${status.language}'s in it, and to run its scripts.`,
                        confirm: 'Trust',
                    });
                    if (trusted) t._editor.openLanguage();
                });
                note.append(trust);
            } else if (status.state === 'missing' || status.state === 'failed') {
                const open = webui.create('button', { type: 'button', class: 'open-languages' });
                open.textContent = 'Open Languages';
                open.addEventListener('click', () => document.querySelector('app-plugins-drawer')?.open?.(undefined, { languages: true }));
                note.append(open);
            }
        },
        showPanel(which) {
            const t = this;
            const problems = which === 'problems';
            t._problemsTab.setAttribute('aria-selected', `${problems}`);
            t._referencesTab.setAttribute('aria-selected', `${!problems}`);
            t._problemsList.hidden = !problems;
            t._referencesList.hidden = problems;
        },
        /** A row for a place in the Problems or References list. */
        placeRow(place, text, className = '') {
            const row = webui.create('button', { type: 'button', class: `place ${className}`.trim() });
            Object.assign(row.dataset, { path: place.path, line: `${place.line}`, ch: `${place.ch}`, endLine: `${place.endLine ?? place.line}`, endCh: `${place.endCh ?? place.ch}` });
            const where = webui.create('span', { class: 'where' });
            where.textContent = `${place.path}:${place.line + 1}:${place.ch + 1}`;
            const what = webui.create('span', { class: 'what' });
            what.textContent = text;
            row.append(where, what);
            return row;
        },
        /** The open project's errors and warnings, by file, errors first. */
        drawProblems() {
            const t = this;
            const order = { error: 0, warning: 1, info: 2, hint: 3 };
            const rows = [];
            let count = 0;
            for (const [path, list] of webui.proxy?.lsp?.allDiagnostics?.() || []) {
                const sorted = [...list].sort((a, b) => order[a.severity] - order[b.severity] || a.line - b.line || a.ch - b.ch);
                for (const item of sorted) {
                    count++;
                    const label = item.severity === 'error' ? 'Error' : item.severity === 'warning' ? 'Warning' : 'Note';
                    rows.push(t.placeRow({ path, ...item }, `${label}: ${item.message}${item.source ? ` (${item.source})` : ''}`, item.severity));
                }
            }
            if (!rows.length) {
                const none = webui.create('p', { class: 'none' });
                none.textContent = 'No problems found.';
                rows.push(none);
            }
            t._problemsList.replaceChildren(...rows);
            t._problemsTab.textContent = count ? `Problems (${count})` : 'Problems';
            t._panel.hidden = !count && t._referencesTab.hidden;
        },
        /** Lists places a language server found, such as a symbol's references, to open each. */
        showReferences({ title, locations = [], outside = 0 }) {
            const t = this;
            const heading = webui.create('p', { class: 'references-title' });
            heading.textContent = `${title}: ${locations.length}${outside ? `, and ${outside} outside this project` : ''}`;
            const rows = locations.map(place => t.placeRow(place, ''));
            t._referencesList.replaceChildren(heading, ...rows);
            t._referencesTab.hidden = false;
            t._referencesTab.textContent = `References (${locations.length})`;
            t._panel.hidden = false;
            t.showPanel('references');
        },
        /**
         * A rename's changes to files other than the one shown: each is opened in a tab with the changes as unsaved
         * changes, to review and save.
         */
        async applyRenameEdits(files) {
            const t = this;
            const data = t._data;
            let changed = 0;
            const failed = [];
            for (const [path, edits] of Object.entries(files || {})) {
                if (!t._files.has(path) && !await t.readFile(path, { quiet: true })) {
                    failed.push(path);
                    continue;
                }
                if (t._data !== data) return;
                const file = t._files.get(path);
                if (file.saved === null || file.saved === undefined) {
                    failed.push(path);
                    continue;
                }
                const text = applyEdits(t.currentText(file), edits);
                if (text === null) {
                    failed.push(path);
                    continue;
                }
                file.draft = text === file.saved ? undefined : text;
                if (t._active === path && t._editorPath === path) t._editor.setValue(text, path, file.saved);
                const state = t.state();
                if (!state.open.includes(path)) state.open.push(path);
                t.keepDraft(file);
                changed++;
            }
            t.keepState();
            t.drawTabs();
            t.drawTree();
            const done = changed ? `Renamed in ${changed} other file${changed === 1 ? '' : 's'}, open in tabs with the changes to review and save.` : '';
            const missed = failed.length ? ` ${failed.join(', ')} couldn't be changed.` : '';
            actionNote(t._btnSave, `${done}${missed}`.trim(), failed.length ? 'warning' : 'success');
        },
        shadowTemplate: `
<style type="text/css">
:host {
display:flex;
flex-direction:column;
gap:var(--padding, 0.5rem);
height:100%;
min-height:420px;
}
webui-split-panes {
flex:1 1 auto;
min-height:0;
}
.side, .main {
display:flex;
flex-direction:column;
gap:var(--padding, 0.5rem);
height:100%;
min-height:0;
box-sizing:border-box;
}
.main {
padding-left:var(--padding, 0.5rem);
}
.side {
padding-right:var(--padding, 0.5rem);
}
.tools {
display:flex;
flex-wrap:wrap;
gap:4px;
align-items:center;
}
button {
font:inherit;
color:inherit;
background:color-mix(in srgb, currentColor 8%, transparent);
border:1px solid color-mix(in srgb, currentColor 25%, transparent);
border-radius:var(--corners, 4px);
padding:2px 10px;
cursor:pointer;
}
button:disabled {
opacity:0.55;
cursor:default;
}
button[aria-pressed="true"] {
background:color-mix(in srgb, currentColor 28%, transparent);
}
input.filter, input.rename {
font:inherit;
color:inherit;
background:color-mix(in srgb, currentColor 6%, transparent);
border:1px solid color-mix(in srgb, currentColor 30%, transparent);
border-radius:var(--corners, 4px);
padding:2px 6px;
}
input.filter {
flex:1 1 10em;
min-width:6em;
}
input.rename {
flex:1 1 auto;
min-width:4em;
}
label.hide {
display:inline-flex;
gap:4px;
align-items:center;
white-space:nowrap;
}
.tree {
flex:1 1 auto;
overflow:auto;
min-height:0;
}
.files-pane, .search-pane {
display:flex;
flex-direction:column;
gap:var(--padding, 0.5rem);
flex:1 1 auto;
min-height:0;
}
.files-pane[hidden], .search-pane[hidden] {
display:none;
}
.side-modes, .search-options {
display:flex;
gap:2px;
}
.side-modes button[aria-pressed="true"], .search-options button[aria-pressed="true"] {
background:color-mix(in srgb, var(--color-info, #3a76f0) 35%, transparent);
}
.search-query {
flex:1 1 8em;
min-width:0;
font:inherit;
}
.search-summary {
font-size:0.9em;
opacity:0.85;
}
.search-results {
flex:1 1 auto;
overflow:auto;
min-height:0;
}
.search-file-name {
font-weight:bold;
padding:4px 2px 2px;
overflow-wrap:anywhere;
}
.search-results .place {
display:flex;
gap:8px;
width:100%;
text-align:start;
border:0;
background:none;
padding:1px 4px;
font-family:var(--code-font, monospace);
font-size:0.85em;
}
.search-results .place:hover {
background:color-mix(in srgb, currentColor 8%, transparent);
}
.line-number {
flex:0 0 auto;
min-width:3ch;
text-align:right;
opacity:0.6;
}
.line-text {
white-space:pre;
overflow:hidden;
text-overflow:ellipsis;
}
.line-text mark {
background:color-mix(in srgb, var(--color-warning, #e9b949) 45%, transparent);
color:inherit;
}
.row {
display:flex;
gap:6px;
align-items:center;
padding:2px 6px;
border-radius:var(--corners, 4px);
cursor:pointer;
white-space:nowrap;
}
.row webui-icon {
flex:0 0 auto;
font-size:1.05em;
}
.row:hover {
background-color:color-mix(in srgb, currentColor 8%, transparent);
}
.row[aria-selected="true"] {
background-color:color-mix(in srgb, var(--color-info, #3a76f0) 20%, transparent);
}
.row:focus-visible {
outline:2px solid var(--color-info, #3a76f0);
outline-offset:-2px;
}
.row.ignored .name, .row.ignored webui-icon {
opacity:0.5;
}
.row .name {
overflow:hidden;
text-overflow:ellipsis;
}
.row .where {
opacity:0.65;
font-size:0.85em;
overflow:hidden;
text-overflow:ellipsis;
}
.mark {
margin-left:auto;
font-size:0.8em;
font-weight:bold;
padding:0 4px;
}
.mark.added { color:var(--color-success, #3c9); }
.mark.modified { color:var(--color-warning, #e9b949); }
.mark.deleted { color:var(--color-danger, #e55); }
.unsaved {
font-size:0.8em;
}
.tree-empty, .empty {
opacity:0.8;
padding:0.5em;
}
.tabs {
display:flex;
flex-wrap:wrap;
gap:2px;
border-bottom:1px solid color-mix(in srgb, currentColor 20%, transparent);
}
.tab {
display:flex;
gap:6px;
align-items:center;
padding:3px 4px 3px 10px;
border-radius:var(--corners, 4px) var(--corners, 4px) 0 0;
cursor:pointer;
white-space:nowrap;
}
.tab[aria-selected="true"] {
background-color:color-mix(in srgb, var(--color-info, #3a76f0) 20%, transparent);
}
.close-tab {
border:none;
background:none;
padding:0 6px;
}
.file-bar {
display:flex;
flex-wrap:wrap;
gap:6px;
align-items:center;
}
.file-bar[hidden], .file-tools[hidden], .script-tools[hidden], .params[hidden], button[hidden] {
display:none;
}
.file-tools, .script-tools {
display:flex;
flex-direction:column;
gap:6px;
padding:4px 0;
}
.params {
display:flex;
flex-wrap:wrap;
gap:6px 12px;
}
.param {
display:inline-flex;
align-items:center;
gap:6px;
}
.param input[type="text"] {
min-width:10em;
font:inherit;
}
.command-row {
display:flex;
flex-wrap:wrap;
align-items:center;
gap:6px;
}
.command {
flex:1 1 16em;
padding:2px 6px;
border-radius:var(--corners, 4px);
background:color-mix(in srgb, currentColor 10%, transparent);
font-family:var(--code-font, monospace);
white-space:pre-wrap;
overflow-wrap:anywhere;
}
.file-path {
flex:1 1 auto;
overflow:hidden;
text-overflow:ellipsis;
white-space:nowrap;
opacity:0.85;
}
.render-toggle {
display:inline-flex;
gap:2px;
}
.render-toggle[hidden] {
display:none;
}
.view {
position:relative;
flex:1 1 auto;
min-height:0;
display:flex;
flex-direction:column;
}
.view > * {
flex:1 1 auto;
min-height:0;
}
.view > [hidden] {
display:none;
}
.note {
flex:0 0 auto;
opacity:0.85;
}
iframe.rendered {
width:100%;
border:1px solid color-mix(in srgb, currentColor 20%, transparent);
border-radius:var(--corners, 4px);
}
.icon-preview {
display:flex;
flex-direction:column;
gap:1rem;
}
.language-note {
display:flex;
flex-wrap:wrap;
gap:var(--padding, 0.5rem);
align-items:center;
opacity:0.9;
}
.language-note[hidden], .ide-panel[hidden], .panel-list[hidden], .panel-tabs button[hidden] {
display:none;
}
.ide-panel {
flex:0 0 auto;
display:flex;
flex-direction:column;
gap:4px;
border-top:1px solid color-mix(in srgb, currentColor 20%, transparent);
padding-top:4px;
}
.panel-tabs {
display:flex;
gap:4px;
}
.panel-tabs button[aria-selected="true"] {
font-weight:bold;
}
.panel-list {
max-height:10em;
overflow:auto;
display:flex;
flex-direction:column;
}
.panel-list .place {
display:flex;
gap:1em;
text-align:left;
background:transparent;
border:0;
color:inherit;
font:inherit;
padding:1px 4px;
cursor:pointer;
}
.panel-list .place:hover, .panel-list .place:focus-visible {
background:color-mix(in srgb, currentColor 10%, transparent);
}
.panel-list .where {
flex:0 0 auto;
font-family:var(--font-family-mono, monospace);
opacity:0.8;
}
.panel-list .place.error .what { color:var(--color-danger, inherit); }
.panel-list .none, .references-title {
margin:2px 4px;
opacity:0.8;
}
.icon-preview .icon-row {
display:flex;
gap:1rem;
align-items:end;
}
</style>
<div class="tools">
<webui-toggle-icon class="files-view" label="View" icon-on="square" icon-off="table-columns" title-on="Showing the files or the file, one at a time. Click to show them side by side." title-off="Showing the files and the file side by side. Click to show one at a time."></webui-toggle-icon>
</div>
<webui-split-panes fill min="200" ratio="0.28" show="end" start-label="Files" end-label="File">
<div slot="start" class="side">
<div class="side-modes" role="group" aria-label="Show">
<button type="button" data-mode="files" aria-pressed="true">Files</button>
<button type="button" data-mode="search" aria-pressed="false" title="Search every file of the project (Ctrl+Shift+F)">Search</button>
</div>
<div class="search-pane" hidden>
<div class="tools search-row" data-action-row>
<input type="search" class="search-query" aria-label="Search every file" placeholder="Search every file" spellcheck="false">
<span class="search-options">
<button type="button" data-option="case" aria-pressed="false" title="Match case">Aa</button>
<button type="button" data-option="word" aria-pressed="false" title="Match whole words">ab</button>
<button type="button" data-option="regex" aria-pressed="false" title="Use a regular expression">.*</button>
</span>
</div>
<div class="search-summary" role="status"></div>
<div class="search-results"></div>
</div>
<div class="files-pane">
<div class="tools" data-action-row>
<button type="button" class="new-file" title="Make a new file in the selected folder">New File</button>
<button type="button" class="new-folder" title="Make a new folder in the selected folder">New Folder</button>
<button type="button" class="refresh" title="List the folders again, for changes made outside Task Proxy">Refresh</button>
</div>
<div class="tools">
<input type="search" class="filter" aria-label="Find files by name" placeholder="Find files by name">
<label class="hide"><input type="checkbox" class="hide-ignored"> Hide ignored</label>
</div>
<div class="tree" role="tree" aria-label="Project files"></div>
</div>
</div>
<div slot="end" class="main">
<div class="tabs" role="tablist" aria-label="Open files"></div>
<div class="file-bar" data-action-row hidden>
<span class="file-path"></span>
<span class="render-toggle" hidden><button type="button" data-mode="raw" aria-pressed="true">Raw</button><button type="button" data-mode="preview" aria-pressed="false">Preview</button></span>
<button type="button" class="revert" disabled>Revert</button>
<button type="button" class="save" disabled>Save</button>
<button type="button" class="run-script" hidden>Run</button>
</div>
<div class="file-tools" hidden>
<app-ai-action class="file-ai" integration="files" label="Write with AI"></app-ai-action>
</div>
<div class="script-tools" hidden>
<div class="params" aria-label="Parameters"></div>
<div class="command-row" data-action-row>
<code class="command" aria-label="Command"></code>
<label class="full-path-label"><input type="checkbox" class="full-path"> Full path</label>
<button type="button" class="clear-params" disabled>Clear Params</button>
<button type="button" class="copy-command">Copy Command</button>
</div>
</div>
<div class="view">
<div class="note" hidden></div>
<div class="empty">Choose a file to open it.</div>
<app-code-editor hidden></app-code-editor>
<iframe class="rendered" sandbox="" referrerpolicy="no-referrer" title="Drawn preview" hidden></iframe>
<div class="icon-preview" hidden></div>
<webui-file-preview nodownload noframes hidden></webui-file-preview>
</div>
<div class="language-note" data-action-row hidden></div>
<div class="ide-panel" hidden>
<div class="panel-tabs" role="tablist" aria-label="Problems and references">
<button type="button" role="tab" class="problems-tab" aria-selected="true">Problems</button>
<button type="button" role="tab" class="references-tab" aria-selected="false" hidden>References</button>
</div>
<div class="panel-list problems-list" role="tabpanel"></div>
<div class="panel-list references-list" role="tabpanel" hidden></div>
</div>
</div>
</webui-split-panes>
`
    });
}
