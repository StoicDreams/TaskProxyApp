"use strict";
{
    const globalScope = 'global';
    const projectScope = 'project';
    // The data field holds every project value, including tokens, so it is not readable by name.
    const projectRootGetVars = ['id', 'path', 'current_page', 'docs', 'navigation', 'variables']
    const projectRootSetVars = []
    const AsyncFunction = (async () => { }).constructor;
    const patKeys = ['git_pat', 'github_pat'];
    // Output kept per terminal, by characters, so switching terminals can replay it.
    const maxTerminalOutput = 2 * 1024 * 1024;
    const terminalStates = new Map();
    /** This screen, so it can ignore its own changes when Rust sends them to every screen. */
    const screenId = crypto.randomUUID();
    /** What Rust last had of app and project data, so a sync sends only what changed since. */
    const syncedCopy = { app: null, project: null };
    /** Language servers' errors and warnings by file, for the project at `lspDiagnostics.root` (services/lsp.rs). */
    const lspDiagnostics = Object.assign(new Map(), { root: '' });
    const isAppKey = key => key.startsWith('app-') || key.startsWith('session-') || ['page-path', 'page-title', 'page-subtitle'].includes(key);
    /**
     * App state each screen keeps for itself, such as the page it shows and how its panels are set. Rust keeps and
     * saves them like the rest, but a screen ignores another screen's.
     */
    const screenKeys = ['page-path', 'page-title', 'page-subtitle', 'app-nav-routes', 'app-terminals-filter', 'app-terminal-refresh', 'app-terminal-cleared', 'app-home-state'];
    const isScreenKey = key => screenKeys.includes(key) || key.startsWith('session-');
    /** Session data the desktop saves with its app data, since the loader keeps session data only while it may store data. */
    const savedSessionKeys = ['session-theme', 'session-theme-colors'];
    const copyOf = value => value === undefined ? undefined : JSON.parse(JSON.stringify(value));
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    /**
     * Each synced copy's values as JSON, by key, so a sync turns only the values now into JSON, not the copy's too.
     * Kept by the copy's `data` object, so a copy replaced elsewhere starts afresh.
     */
    const syncedJson = new WeakMap();
    function jsonOf(data) {
        let known = syncedJson.get(data);
        if (!known) syncedJson.set(data, known = new Map());
        return known;
    }
    /**
     * What changed from `before` to `after`: values set and removed in their `data`, and other fields given whole.
     * `json` is each value of `after` as JSON, for the copy made from it.
     */
    function patchFrom(before, after, skipFields = []) {
        const set = {}, remove = [], fields = {}, json = new Map();
        const was = before?.data || {}, now = after?.data || {};
        const wasJson = jsonOf(was);
        Object.entries(now).forEach(([key, value]) => {
            if (value === undefined) return;
            const text = JSON.stringify(value);
            json.set(key, text);
            let old = wasJson.get(key);
            if (old === undefined && key in was) wasJson.set(key, old = JSON.stringify(was[key]));
            if (text !== old) set[key] = text === undefined ? value : JSON.parse(text);
        });
        Object.keys(was).forEach(key => { if (now[key] === undefined) remove.push(key); });
        Object.entries(after || {}).forEach(([key, value]) => {
            if (key !== 'data' && !skipFields.includes(key) && !same(value, before?.[key])) fields[key] = copyOf(value);
        });
        return Object.keys(set).length || remove.length || Object.keys(fields).length ? { set, remove, fields, json } : null;
    }
    function applyPatch(target, patch) {
        target.data ??= {};
        // What is known of these values as JSON no longer holds.
        const known = syncedJson.get(target.data);
        (patch.remove || []).forEach(key => { delete target.data[key]; known?.delete(key); });
        Object.entries(patch.set || {}).forEach(([key, value]) => { target.data[key] = copyOf(value); known?.delete(key); });
        Object.entries(patch.fields || {}).forEach(([key, value]) => {
            if (!['data', 'id', 'path'].includes(key)) target[key] = copyOf(value);
        });
    }
    /**
     * Sends what changed in app data or the open project's since the last sync, which Rust passes to every other
     * screen. What was sent counts as synced at once, so changes made meanwhile go in the next patch.
     */
    function sendPatch(scope, data, errHandler) {
        const isProject = scope === 'project';
        const base = isProject ? (syncedCopy.project?.id === data.id ? syncedCopy.project : null) : syncedCopy.app;
        const found = patchFrom(base, data, isProject ? ['id', 'path'] : []);
        if (!found) return Promise.resolve(isProject ? 'Project data synced' : 'App Data Synced');
        const { json, ...patch } = found;
        // The synced copy is the last one with this change made to it, rather than a copy of all of the data, which
        // took time that grew with every value kept, drafts included.
        let sent;
        if (base) {
            sent = { ...base, ...patch.fields, data: { ...base.data } };
            patch.remove.forEach(key => delete sent.data[key]);
            Object.assign(sent.data, patch.set);
        } else {
            sent = copyOf(data);
        }
        syncedJson.set(sent.data, json);
        syncedCopy[scope] = sent;
        const sending = isProject
            ? tauri.core.invoke('patch_project_data', { id: data.id, patch, screen: screenId })
            : tauri.core.invoke('patch_app_data', { patch, screen: screenId });
        return sending
            .then(rev => {
                // Rust drops a change for a project that is no longer open, as when the computer opened another while a
                // browser still showed this one. It isn't synced, so it is sent again next time, and said.
                if (isProject && rev === 0) {
                    if (syncedCopy[scope] === sent) syncedCopy[scope] = base;
                    return errHandler(`Changes to ${data.name || 'this project'} weren't saved, because another project is open on the computer now. Open it again to save them.`);
                }
                return isProject ? 'Project data synced' : 'App Data Synced';
            })
            .catch(err => {
                // Sent again with the next sync.
                if (syncedCopy[scope] === sent) syncedCopy[scope] = base;
                // A browser that may only look keeps its changes to itself, and the computer says so for each one.
                if (remote && `${err}`.includes('This browser can\'t do that')) return isProject ? 'Project data synced' : 'App Data Synced';
                return errHandler(err);
            });
    }
    /** Applies a change another screen made, which Rust sent to every screen. */
    function applyDataChange(change) {
        if (!change || change.screen === screenId) return;
        if (change.scope === 'app') {
            if (!webui.taskProxyData) return;
            if (syncedCopy.app) applyPatch(syncedCopy.app, change);
            const shared = {
                set: Object.fromEntries(Object.entries(change.set || {}).filter(([key]) => !isScreenKey(key))),
                remove: (change.remove || []).filter(key => !isScreenKey(key)),
                fields: change.fields,
            };
            applyPatch(webui.taskProxyData, shared);
            // App state shows through webui data, as it does when the app starts.
            Object.entries(shared.set).forEach(([key, value]) => {
                if (isAppKey(key) && !ignoreAppDataFields.includes(key)) webui.setData(key, copyOf(value));
            });
            shared.remove.forEach(key => { if (isAppKey(key)) webui.setData(key, undefined); });
        } else if (change.scope === 'project') {
            if (!webui.projectData?.id || webui.projectData.id !== change.id) return;
            applyPatch(webui.projectData, change);
            if (syncedCopy.project?.id === change.id) applyPatch(syncedCopy.project, change);
            if (change.fields?.navigation) webui.setData('app-nav-routes', webui.projectData.navigation);
        }
        document.dispatchEvent(new CustomEvent('app-data-changed', { detail: change }));
    }
    const worker = new Worker("worker.min.js");
    const tauri = window.__TAURI__;
    delete window.__TAURI__;
    /**
     * Set when the app runs in a browser on www.taskproxy.com, connected to this computer by Remote Connections:
     * `{deviceName, desktopName}`. The page shown is each screen's own, so a browser starts on the route the
     * website's frame restored, not the computer's, and never changes the computer's. The computer decides what a
     * browser may do, command by command.
     */
    const remote = window.__taskProxyRemote ? Object.freeze({ ...window.__taskProxyRemote }) : null;
    let remoteStartPage = remote ? `${location.pathname}${location.search}` : null;
    let firstLoad = true;
    let isLoading = {};
    // For a call with no button to say it by, such as one the app makes on its own. Calls from a button pass their own.
    const defaultErrHandler = msg => appAlert(msg);
    const cache = {};
    let isLoadingDialog = null;
    async function showLoading(msg, during) {
        if (typeof msg === 'function') {
            during = msg;
        }
        let content = typeof msg === 'string' ? msg : 'Loading, please wait!';
        if (isLoadingDialog) {
            if (typeof during === 'function') {
                during();
            }
            return;
        }
        isLoadingDialog = webui.dialog({ isLoading: true, content });
        if (typeof during === 'function') {
            if (during.constructor == AsyncFunction) {
                await during();
            } else {
                during();
            }
            hideLoading();
        }
    }
    function hideLoading() {
        if (!isLoadingDialog) return;
        isLoadingDialog.close();
        isLoadingDialog = null;
    }
    const messages = {};
    const pendingWorkerRequests = new Map();
    async function promptForGitToken() {
        return new Promise((resolve) => {
            webui.dialog({
                title: 'Git Authentication Required',
                content: `
                    <p>Your Personal Access Token (PAT) is missing or invalid.</p>
                    <webui-flex column gap="var(--padding)">
                        <webui-input-text name="gitToken" label="Personal Access Token (PAT)"></webui-input-text>
                        <webui-toggle-icon name="isGlobal" label="Save to Global Scope (Defaults to Project)" theme-on="primary"></webui-toggle-icon>
                    </webui-flex>
                `,
                confirm: 'Save & Retry',
                cancel: 'Cancel',
                onconfirm: async (data, content) => {
                    const formData = Object.fromEntries(data);
                    const token = (formData.gitToken || '').trim();
                    const isGlobal = formData.isGlobal === true || formData.isGlobal === 'true';
                    if (!token) {
                        content.alert('Token cannot be empty.', 'danger');
                        return false;
                    }
                    if (isGlobal) {
                        webui.deleteProjectData('git_pat');
                        if (webui.projectData.variables) {
                            webui.projectData.variables = webui.projectData.variables.filter(v => v.split('|')[0] !== 'git_pat');
                        }
                        await webui.proxy.saveProjectData();

                        webui.setGlobalData('git_pat', token);
                        await webui.proxy.saveAppData();
                    } else {
                        webui.setProjectData('git_pat', token);
                        if (!webui.projectData.variables) webui.projectData.variables = [];
                        if (!webui.projectData.variables.some(v => v.split('|')[0] === 'git_pat')) {
                            webui.projectData.variables.push('git_pat|secret|');
                            webui.projectData.variables.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
                        }
                        await webui.proxy.saveProjectData();
                    }
                    resolve(true);
                    return true;
                },
                // Cancel, Escape, and the close button reject the dialog's promise.
            }).catch(() => resolve(false));
        });
    }
    // A command for a project that is not open never asks for a token, since the prompt saves to the open project.
    const plural = (count, one, many) => count === 1 ? `1 ${one}` : `${count} ${many}`;
    // Each kind has its own color, and its number matches its icon.
    const gitStatusMarkers = [
        { key: 'changes', icon: 'code-commit', theme: 'info', title: count => plural(count, 'changed file', 'changed files') },
        { key: 'behind', icon: 'download', theme: 'danger', title: count => `${plural(count, 'commit', 'commits')} behind the remote` },
        { key: 'ahead', icon: 'upload', theme: 'success', title: count => `${plural(count, 'commit', 'commits')} ahead of the remote` },
    ];
    // The result of the CI runs, such as GitHub Actions, for the commit a repo last pushed.
    const ciMarkers = {
        running: { icon: 'spinner', theme: 'info', title: 'is running for the last push' },
        success: { icon: 'check', theme: 'success', title: 'passed for the last push' },
        failure: { icon: 'xmark', theme: 'danger', title: 'failed for the last push' },
    };
    function ciStatusHtml(ci) {
        const marker = ciMarkers[ci?.state];
        if (!marker) return '';
        const title = webui.escapeHtml(`${ci.service || 'CI'} ${marker.title}`);
        return `<span class="git-ci git-ci-${ci.state}" title="${title}" style="display:inline-flex;align-items:center;color:var(--color-${marker.theme});"><webui-icon icon="${marker.icon}" theme="${marker.theme}" aria-hidden="true"></webui-icon></span>`;
    }
    /** Each entry's git status, from `status`, with its CI result, from `ci`, added as `ci`. */
    function withCiStatus(status, ci) {
        const combined = { ...(status || {}) };
        Object.entries(ci || {}).forEach(([key, value]) => combined[key] = { ...combined[key], ci: value });
        return combined;
    }
    /**
     * A project or repo name for an html-options dropdown, with icons for its CI result, changed files, and commits
     * behind and ahead of the remote. Each count is a badge on its icon. The name is shown as text.
     */
    /** A project's CI result and its changed files and commits ahead and behind, as icons with counts, or ''. */
    function gitStatusMarkersHtml(status) {
        const shown = gitStatusMarkers
            .filter(marker => status?.[marker.key] > 0)
            .map(marker => {
                const count = status[marker.key];
                // The number shows as a badge over the icon's top right, which takes less room than beside it.
                return `<span class="git-${marker.key}" title="${marker.title(count)}" style="display:inline-flex;align-items:center;color:var(--color-${marker.theme});"><webui-icon icon="${marker.icon}" theme="${marker.theme}" count="${count}" aria-hidden="true"></webui-icon></span>`;
            });
        const ci = ciStatusHtml(status?.ci);
        if (ci) shown.unshift(ci);
        if (shown.length === 0) return '';
        return `<span class="git-status" style="display:inline-flex;align-items:center;gap:0;margin-left:auto;flex-shrink:0;">${shown.join('')}</span>`;
    }
    function gitStatusHtml(name, status) {
        // The list widens to fit a name and its counts on one line. In a narrow picker a long name wraps, and the
        // counts move below it when there is no room beside it.
        const label = `<span class="git-name" style="flex:1 1 auto;min-width:0;overflow-wrap:anywhere;text-align:start;">${webui.escapeHtml(`${name}`)}</span>`;
        const markers = gitStatusMarkersHtml(status);
        if (!markers) return label;
        return `<span class="git-option" style="display:flex;flex-wrap:wrap;align-items:center;column-gap:1em;flex:1 1 auto;min-width:0;">${label}${markers}</span>`;
    }
    const invokeGit = async (command, args = {}, errHandler = defaultErrHandler) => {
        try {
            const result = await tauri.core.invoke(command, args);
            return result || undefined;
        } catch (err) {
            if (typeof err === 'string' && err.includes('Credentials Missing/Invalid') && !args.project) {
                const tokenSaved = await promptForGitToken();
                if (tokenSaved) {
                    return await invokeGit(command, args, errHandler);
                } else {
                    if (errHandler) errHandler("Git operation cancelled: Authentication required.");
                    return undefined;
                }
            }
            if (errHandler) {
                errHandler(err);
            }
            return undefined;
        }
    };
    class Tauri {
        /**
         * Opens an address in the computer's browser. Rust opens it, since the opener plugin hands the browser an
         * AppImage's environment, which stops it opening at all. A remote browser opens links itself.
         */
        openUrl = remote ? tauri.opener.openUrl : (url => tauri.core.invoke('open_url', { url }).catch(defaultErrHandler));
        /** This browser, when the app runs over Remote Connections: `{deviceName, desktopName}`. Null on the computer. */
        remote = remote;
        constructor() {
            const t = this;
            worker.onmessage = (event) => {
                if (!event.isTrusted) return;
                let data = JSON.parse(event.data);
                if (data.id && pendingWorkerRequests.has(data.id)) {
                    const { resolve, reject, timer } = pendingWorkerRequests.get(data.id);
                    clearTimeout(timer);
                    pendingWorkerRequests.delete(data.id);
                    if (data.message && data.message.ok) {
                        resolve(data.message.msg);
                    } else {
                        reject(data.message ? data.message.msg : 'Unknown error');
                    }
                }
            };
        }
        getVersion(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('get_version', {}).catch(errHandler);
        }
        /**
         * Favorite scripts, the icons in the bottom drawer (wc/favorites.js, services/favorites.rs). The list itself is
         * app data, `app-favorite-scripts`; Rust reads each script from its project, fills it, and runs it there.
         */
        favorites = {
            /** The open project's scripts to choose from: the page's blocks, when `page` is its id, and its files. */
            candidates: (page, err) => tauri.core.invoke('favorite_candidates', { page: page || null }).catch(err ?? defaultErrHandler),
            /** A favorite's script as it is now, from the project it came from. Quiet unless given a handler. */
            script: (project, source, err) => tauri.core.invoke('favorite_script', { project, source }).catch(err ?? (() => undefined)),
            /** Runs a favorite in its project. Resolves to its run. */
            run: (favorite, err) => tauri.core.invoke('run_favorite', { favorite }).catch(err ?? defaultErrHandler),
        };
        /**
         * How much of the computer scripts may use (services/performance.rs). The choices are app data,
         * app-script-performance; this only says what the computer offers: { threads, canLimitThreads, hasIdlePriority }.
         */
        performance = {
            info: err => tauri.core.invoke('script_performance_info').catch(err ?? defaultErrHandler),
        };
        /**
         * The open project's files, for the File Explorer (wc/file-explorer.js, services/explorer.rs). Paths are relative
         * to the project's root, with `/` between folders.
         */
        explorer = {
            /** A folder's entries, `''` for the root: `[{name, path, dir, size, modified, ignored, link}]`, folders first. */
            list: (dir, err) => tauri.core.invoke('explorer_list', { dir: dir || '' }).catch(err ?? defaultErrHandler),
            /** `{text, binary, large, size, hash, eol}`: text only for UTF-8 files up to 20 MB. */
            read: (path, err) => tauri.core.invoke('explorer_read', { path }).catch(err ?? defaultErrHandler),
            /** Writes exactly `contents`, refused with "Changed on disk" when the file isn't the one `baseHash` was read from, unless `force`. Resolves to the new hash. */
            save: (path, contents, baseHash, force, err) => tauri.core.invoke('explorer_save', { path, contents, baseHash, force: !!force }).catch(err ?? defaultErrHandler),
            /** Makes an empty file, or a folder with `dir`. Resolves to true once made. */
            create: (path, dir, err) => tauri.core.invoke('explorer_create', { path, dir: !!dir }).then(() => true).catch(err ?? defaultErrHandler),
            /** Renames or moves within the project. Resolves to true once moved. */
            rename: (from, to, err) => tauri.core.invoke('explorer_rename', { from, to }).then(() => true).catch(err ?? defaultErrHandler),
            /** Moves to the system's trash. Resolves to true once moved. */
            remove: (path, err) => tauri.core.invoke('explorer_delete', { path }).then(() => true).catch(err ?? defaultErrHandler),
            /**
             * Searches every file of the project, leaving out what .gitignore leaves out: `{matches: [{path, line, ch,
             * endCh, before, text, after}], truncated}`. `options` are `{caseSensitive, regex, wholeWord}`.
             */
            search: (query, options = {}, err) => tauri.core.invoke('explorer_search', { query, caseSensitive: !!options.caseSensitive, regex: !!options.regex, wholeWord: !!options.wholeWord }).catch(err ?? defaultErrHandler),
            /** Shows it in the system's file manager. */
            reveal: (path, err) => tauri.core.invoke('explorer_reveal', { path }).then(() => true).catch(err ?? defaultErrHandler),
        };
        /**
         * Highlighting for the code editor (wc/code-editor.js, services/highlight.rs). Quiet: a failure leaves the text
         * plain, which is still usable.
         */
        highlight = {
            /** Opens a document by id with its text. Resolves to the syntax's name. */
            open: (docId, path, text) => tauri.core.invoke('highlight_open', { docId, path, text }).catch(() => undefined),
            /** Lines `fromLine..toLine` were replaced with `lines`. Resolves to whether Rust took the edit; one refused closes the document there. */
            edit: (docId, fromLine, toLine, lines) => tauri.core.invoke('highlight_edit', { docId, fromLine, toLine, lines }).then(() => true).catch(() => false),
            /** The tokens of lines `from..to`, each line's runs of `[length, class]`. */
            lines: (docId, from, to) => tauri.core.invoke('highlight_lines', { docId, from, to }).catch(() => undefined),
            /** What the document defines, from its highlighting, as language servers' symbols are. */
            symbols: (docId) => tauri.core.invoke('highlight_symbols', { docId }).catch(() => undefined),
            close: (docId) => tauri.core.invoke('highlight_close', { docId }).catch(() => undefined),
        };
        /**
         * Language servers for the code editor (services/lsp.rs): completion, hover, definitions and the rest, from the
         * language packs installed in the Plugins tool's Languages tab. Quiet: without a server, the editor still edits.
         */
        lsp = {
            /** Opens a file of the open project with its server. Resolves to its status `{pack, language, state, message, features, ...}`, or null when no pack covers it. */
            open: (path, text) => tauri.core.invoke('lsp_open', { path, text }).catch(() => undefined),
            /** Resolves to false when the server doesn't have the file, which is then opened again. */
            change: (path, fromLine, toLine, lines) => tauri.core.invoke('lsp_change', { path, fromLine, toLine, lines }).catch(() => false),
            close: (path) => tauri.core.invoke('lsp_close', { path }).catch(() => undefined),
            saved: (path) => tauri.core.invoke('lsp_saved', { path }).catch(() => undefined),
            /** Asks `kind` at a place. Rejects with the server's message, for the caller to show by what was asked. */
            request: (path, kind, line, ch, extra) => tauri.core.invoke('lsp_request', { path, kind, line, ch, extra: extra ?? null }),
            /** The errors and warnings found in a file of the open project, as `[{line, ch, endLine, endCh, severity, message, source, code}]`. */
            diagnostics: (path) => lspDiagnostics.get(path) || [],
            /** Every file of the open project with errors or warnings, as `[[path, diagnostics]]`. */
            allDiagnostics: () => [...lspDiagnostics.entries()].filter(([, list]) => list.length),
            /** Calls `callback` with `{root, pack, language, state, message}` when a server stops. */
            onStatus: (callback) => tauri.event.listen('lsp-status', event => callback(event.payload ?? {})),
        };
        /** Language packs (services/languages.rs), which say which language server runs for which files. */
        languages = {
            installed: (err) => tauri.core.invoke('language_installed').catch(err ?? defaultErrHandler),
            catalog: (err) => tauri.core.invoke('language_catalog').catch(err ?? defaultErrHandler),
            install: (id, err) => tauri.core.invoke('language_install', { id }).catch(err ?? defaultErrHandler),
            remove: (id, err) => tauri.core.invoke('language_remove', { id }).then(() => true).catch(err ?? defaultErrHandler),
        };
        /**
         * A project's icon: an image in its repo, chosen in Settings and saved in its .taskproxy/Project.json
         * (services/project_icons.rs). Icons come back as data URIs.
         */
        projectIcons = {
            /** Every saved project's icon, as `[{path, icon}]`. Quiet, since the dropdown shows names without them. */
            all: () => tauri.core.invoke('get_project_icons').catch(() => []),
            /**
             * A project's images that could be its icon, and the one it uses: `{images, icon}`. `project` is a saved
             * project's path, or leave it out for the open project.
             */
            images: (err, project) => tauri.core.invoke('get_project_images', { project: project || null }).catch(err ?? defaultErrHandler),
            /**
             * Sets a project's icon, the saved project at `project` or the open one, or clears it with an empty one.
             * Resolves to its data URI, null, or false when refused.
             */
            set: async (icon, err, project) => {
                const result = await tauri.core.invoke('set_project_icon', { icon: icon || null, project: project || null }).catch(error => {
                    (err ?? defaultErrHandler)(error);
                    return false;
                });
                if (result !== false) document.dispatchEvent(new CustomEvent('app-project-icons-changed'));
                return result;
            },
        };
        /**
         * Copies text to the system clipboard through Rust, as images are, since the webview's own clipboard is
         * unreliable on Wayland. A remote browser copies it itself. Resolves to true once copied.
         */
        async copyText(text, errHandler) {
            errHandler ??= defaultErrHandler;
            try {
                if (remote) await navigator.clipboard.writeText(`${text}`);
                else await tauri.core.invoke('copy_text', { text: `${text}` });
                return true;
            } catch (error) {
                errHandler(error?.message || error);
                return undefined;
            }
        }
        /**
         * Copies formatted text as HTML, with `text` for apps that only paste plain text. Resolves to true once copied.
         */
        async copyHtml(html, text, errHandler) {
            errHandler ??= defaultErrHandler;
            try {
                if (remote) {
                    await navigator.clipboard.write([new ClipboardItem({
                        'text/html': new Blob([`${html}`], { type: 'text/html' }),
                        'text/plain': new Blob([`${text}`], { type: 'text/plain' }),
                    })]);
                } else {
                    await tauri.core.invoke('copy_html', { html: `${html}`, text: `${text}` });
                }
                return true;
            } catch (error) {
                errHandler(error?.message || error);
                return undefined;
            }
        }
        /**
         * Saves an exported page (services/page_export.rs), `bytes` a Uint8Array of the file, `kind` pdf, html, md, or
         * txt, named after `title`, where the user chooses in the save dialog. A remote browser downloads it instead.
         * Resolves to the file's name, null when no file was chosen, or undefined when it couldn't be saved.
         */
        async exportSave(bytes, title, kind, errHandler) {
            errHandler ??= defaultErrHandler;
            try {
                if (remote) {
                    const link = document.createElement('a');
                    link.href = URL.createObjectURL(new Blob([bytes]));
                    link.download = `${`${title || ''}`.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '-').trim() || 'Page'}.${kind}`;
                    link.click();
                    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
                    return link.download;
                }
                return await tauri.core.invoke('export_save', bytes, { headers: exportHeaders(title, kind) }) ?? null;
            } catch (error) {
                errHandler(error?.message || error);
                return undefined;
            }
        }
        /** Copies an exported page as a file, to paste where files go. Resolves to true once copied. */
        async exportCopyFile(bytes, title, kind, errHandler) {
            errHandler ??= defaultErrHandler;
            try {
                if (remote) throw 'A file can only be copied on the computer running Task Proxy. Save it instead.';
                await tauri.core.invoke('export_copy_file', bytes, { headers: exportHeaders(title, kind) });
                return true;
            } catch (error) {
                errHandler(error?.message || error);
                return undefined;
            }
        }
        /**
         * Copies an image, a Blob or an <img>, to the system clipboard through Rust (services/clipboard.rs), since
         * WebKitGTK's own copy leaves nothing to paste on Wayland. Resolves to true once copied.
         */
        async copyImage(image, errHandler) {
            errHandler ??= defaultErrHandler;
            try {
                if (image instanceof Blob) {
                    const bytes = new Uint8Array(await (await imageForClipboard(image)).arrayBuffer());
                    await tauri.core.invoke('copy_image', bytes);
                    return true;
                }
                const src = image?.currentSrc || image?.src || '';
                // Rust downloads images from other websites and the file server, which would taint a canvas here.
                if (/^https?:/i.test(src)) {
                    await tauri.core.invoke('copy_image_url', { url: src });
                    return true;
                }
                const bytes = new Uint8Array(await (await pngOfImage(image)).arrayBuffer());
                await tauri.core.invoke('copy_image', bytes);
                return true;
            } catch (error) {
                errHandler(error?.message || error);
                return undefined;
            }
        }
        loading = {
            show: showLoading,
            hide: hideLoading
        }
        worker = {
            send: (toRun, data, timeout = 60000) => {
                let msg = { id: webui.uuid(), run: toRun, data: data };
                let json = JSON.stringify(msg);
                return new Promise((resolve, reject) => {
                    const timer = setTimeout(() => {
                        if (pendingWorkerRequests.has(msg.id)) {
                            pendingWorkerRequests.delete(msg.id);
                            reject('Message never returned');
                        }
                    }, timeout);
                    pendingWorkerRequests.set(msg.id, { resolve, reject, timer });
                    worker.postMessage(json);
                });
            }
        }
        git = {
            /**
             * Makes a commit, which Rust runs: its Run Before Commit script, the commit, then a sync when asked. `args`
             * are { project, repo, message, files, excluded, ignored, syncAfter, script: { path, content }, queue }.
             */
            commitEnqueue: (args, errHandler) => tauri.core.invoke('commit_enqueue', args).catch(errHandler ?? defaultErrHandler),
            commitJobs: () => tauri.core.invoke('commit_jobs', {}),
            commitCancel: (id) => tauri.core.invoke('commit_cancel', { id }),
            onCommitJobs: (callback) => tauri.event.listen('commit-jobs-changed', callback),
            getChanges: (path, err, project) => invokeGit('get_git_changes', project ? { path, project } : { path }, err),
            getChangeStats: (repo, err) => invokeGit('get_git_change_stats', { repo }, err),
            getFileDiff: (repo, file, err) => invokeGit('get_git_file_diff', { repo, file }, err),
            getRepos: (err) => invokeGit('get_git_repos', {}, err),
            /** Changed files and commits ahead and behind, by repo, for the open project. */
            getRepoStatus: (err) => invokeGit('get_git_repo_status', {}, err),
            statusHtml: gitStatusHtml,
            statusMarkersHtml: gitStatusMarkersHtml,
            withCiStatus,
            /** Changed files and commits ahead and behind, by project path, for every saved project. */
            getProjectStatus: (err) => {
                // The open project's repo choice is sent along, since a new choice may not have been synced yet.
                let currentRepo = webui.projectData?.path ? webui.getProjectData('selectedGitRepo') : undefined;
                if (currentRepo && typeof currentRepo === 'object') currentRepo = currentRepo.value;
                return invokeGit('get_project_git_status', typeof currentRepo === 'string' ? { currentRepo } : {}, err);
            },
            // Runs in the background, so it never asks for a token or reports a failure.
            fetchProjectRemotes: () => tauri.core.invoke('fetch_project_remotes').catch(() => undefined),
            /**
             * The CI result, such as GitHub Actions, for the commit each project's repo last pushed, by project path.
             * It asks Git servers over the network, so it runs in the background and never asks for a token.
             */
            getProjectCiStatus: () => {
                let currentRepo = webui.projectData?.path ? webui.getProjectData('selectedGitRepo') : undefined;
                if (currentRepo && typeof currentRepo === 'object') currentRepo = currentRepo.value;
                return tauri.core.invoke('get_project_ci_status', typeof currentRepo === 'string' ? { currentRepo } : {}).catch(() => undefined);
            },
            /** The CI result for the commit each repo in the open project last pushed, by repo. */
            getRepoCiStatus: () => tauri.core.invoke('get_git_repo_ci_status').catch(() => undefined),
            getBranches: (repo, err) => invokeGit('get_git_branches', { repo }, err),
            switchBranch: (repo, branch, err) => invokeGit('git_switch_branch', { repo, branch }, err),
            createBranch: (repo, branch, baseBranch, err) => invokeGit('git_create_branch', { repo, branch, baseBranch }, err),
            /** Deletes a branch. A local one with commits no other branch has is refused, unless `force`. */
            deleteBranch: (repo, branch, err, force) => invokeGit('git_delete_branch', { repo, branch, force: !!force }, err),
            mergeBranch: (repo, branch, err) => invokeGit('git_merge_branch', { repo, branch }, err),
            pull: (repo, err, project) => invokeGit('git_pull', project ? { repo, project } : { repo }, err),
            pullOverwrite: (repo, err) => invokeGit('git_pull_overwrite', { repo }, err),
            push: (repo, err, project) => invokeGit('git_push', project ? { repo, project } : { repo }, err),
            sync: (repo, err, project) => invokeGit('git_sync', project ? { repo, project } : { repo }, err),
            getRemoteStatus: (repo, err) => invokeGit('get_git_remote_status', { repo }, err),
            fetch: (repo, err) => invokeGit('git_fetch', { repo }, err),
            // For automatic refreshes, which should not interrupt the user about credentials.
            fetchQuiet: (repo) => tauri.core.invoke('git_fetch', { repo }).catch(() => undefined),
            stash: (repo, message, err) => invokeGit('git_stash', { repo, message }, err),
            stashPop: (repo, err) => invokeGit('git_stash_pop', { repo }, err),
            restoreFile: (repo, file, err) => invokeGit('git_restore_file', { repo, file }, err),
            /** Discards every change in a repo, except `kept`: the files, by their path in the repo, always left out of commits. */
            restoreAll: (repo, err, kept) => invokeGit('git_restore_all', { repo, kept: kept || [] }, err),
            deleteFile: (repo, file, err) => invokeGit('git_delete_file', { repo, file }, err),
            // The Ignore tab's .gitignore files. Each takes the repo's folder and the file's path from its root.
            listGitignores: (repo, err) => invokeGit('git_list_gitignores', { repo }, err),
            // Not through invokeGit, which reads an empty file as nothing, so an empty .gitignore would look like a failure.
            readGitignore: (repo, file, err) => tauri.core.invoke('git_read_gitignore', { repo, file }).catch(e => { if (err) err(e); return undefined; }),
            saveGitignore: (repo, file, contents, err) => invokeGit('git_save_gitignore', { repo, file, contents }, err),
            checkIgnored: (repo, path, err) => invokeGit('git_check_ignored', { repo, path }, err),
        }
        /**
         * AI drafts (services/ai.rs): providers set up in Settings under AI write commit messages, code reviews, page
         * segments, scripts, and import suggestions for the user to review. API keys stay in Rust.
         *
         * Integrations are turned on in app data `app-ai-integrations`. Instructions and default models are kept at two
         * scopes: global in app data (`app-ai-instructions`, `app-ai-models`), and the project's own in its data, as
         * `_ai: {instructions, models}`. Each holds `shared` (or `default` for models) and one entry per integration.
         */
        ai = {
            integrations: ['git', 'review', 'pages', 'scripts', 'files', 'markdown'],
            /** Providers, without keys, their models, and each integration's built-in instructions. */
            settings: (err) => tauri.core.invoke('ai_settings').catch(err ?? defaultErrHandler),
            /** Saves providers. A provider's `apiKey` left out keeps it, and an empty one removes it. */
            saveSettings: (settings, err) => tauri.core.invoke('ai_save_settings', { settings }).catch(err ?? defaultErrHandler),
            /** Reads a provider's models from its server again. Rejects with why it couldn't. */
            refreshModels: (providerId) => tauri.core.invoke('ai_models', { providerId }),
            /** Sends a short prompt to a model, resolving to its reply. Rejects with why it failed. */
            test: (model) => tauri.core.invoke('ai_test', { model }),
            /** A draft: `{integration, model, request, context, repo, files, requestId}`. Rejects with why it failed. */
            write: async (request) => {
                await this.ai.confirmTrust(request.model);
                return tauri.core.invoke('ai_write', { request: { ...request, instructions: this.ai.instructionsFor(request.integration) } });
            },
            /** A code review: `{repo, scope: 'changes'|'project', files, focus, model, requestId}`. */
            review: async (request) => {
                await this.ai.confirmTrust(request.model);
                return tauri.core.invoke('ai_review', { request: { ...request, instructions: this.ai.instructionsFor('review') } });
            },
            /**
             * A command provider, such as Claude Code, runs in the project's folder, where the project's own files can
             * set what it does, so Rust only runs one in a trusted project. This asks first, as a page script does,
             * and rejects with 'Cancelled.' when the user doesn't trust it. Providers that can't be read reject with why,
             * since whether to ask can't be known, and asking nothing would only end in Rust refusing.
             */
            confirmTrust: async (model) => {
                let failed = null;
                const view = await this.ai.settings(err => { failed = err ?? 'no reason was given'; return null; });
                if (!view) throw `Your AI providers couldn't be read, so nothing was sent: ${failed ?? 'no settings came back'}`;
                const provider = view?.providers?.find(p => p.id === model?.provider);
                if (provider?.kind !== 'command') return;
                const trusted = await this.confirmTrustProject({
                    title: `Let ${provider.name} Work in This Project?`,
                    about: `${provider.name} runs as a command in this project's folder, where the project's own files, such as its settings for that tool, can change what it does, with everything your user account can do. Only continue if you trust this project.`,
                    confirm: 'Trust Project & Continue',
                });
                if (!trusted) throw 'Cancelled.';
            },
            cancel: (requestId) => tauri.core.invoke('ai_cancel', { requestId }).catch(() => false),
            onProgress: (callback) => tauri.event.listen('ai-progress', event => callback(event.payload ?? {})),
            onSettingsChanged: (callback) => tauri.event.listen('ai-settings-changed', event => callback(event.payload ?? {})),
            newRequestId: () => `ai-${crypto.randomUUID()}`,
            /** Whether an integration is turned on in Settings. */
            isOn: (integration) => !!(webui.getData('app-ai-integrations') || {})[integration],
            /** Instructions and default models at one scope, `global` or `project`: `{instructions: {}, models: {}}`. */
            scope(scope) {
                if (scope === 'project') {
                    const own = webui.projectData?.data?._ai || {};
                    return { instructions: { ...(own.instructions || {}) }, models: { ...(own.models || {}) } };
                }
                return {
                    instructions: { ...(webui.getData('app-ai-instructions') || {}) },
                    models: { ...(webui.getData('app-ai-models') || {}) },
                };
            },
            /** Sets one instruction block or default model at a scope. Empty text, or a null model, clears it. */
            setScope(scope, kind, key, value) {
                const empty = value === null || value === undefined || (typeof value === 'string' && !value.trim());
                if (scope === 'project') {
                    if (!webui.projectData?.id) return;
                    const own = (webui.projectData.data ??= {})._ai ??= {};
                    const part = own[kind] ??= {};
                    if (empty) delete part[key];
                    else part[key] = value;
                    webui.proxy.syncProjectData();
                    // A project's own default moves every model picker showing it.
                    if (kind === 'models') document.dispatchEvent(new CustomEvent('app-ai-defaults-changed'));
                    return;
                }
                const dataKey = kind === 'models' ? 'app-ai-models' : 'app-ai-instructions';
                const part = { ...(webui.getData(dataKey) || {}) };
                if (empty) delete part[key];
                else part[key] = value;
                webui.setData(dataKey, part);
            },
            /**
             * The instructions sent with an integration's request, after the built-in ones: the shared instructions, then
             * the integration's. For each, the project's are used when it has any, in place of the global ones, as a
             * project's Git token is; otherwise the global ones are.
             */
            instructionsFor(integration) {
                const ai = webui.proxy.ai;
                const global = ai.scope('global').instructions;
                const project = ai.scope('project').instructions;
                const has = text => typeof text === 'string' && !!text.trim();
                return ['shared', integration].map(block => has(project[block]) ? project[block] : global[block]).filter(has);
            },
            /** The model an integration starts on: the project's for it, the project's default, then the same globally. */
            defaultModel(integration) {
                const ai = webui.proxy.ai;
                const global = ai.scope('global').models;
                const project = ai.scope('project').models;
                return [project[integration], project.default, global[integration], global.default].find(model => model?.provider && model?.model) || null;
            },
        };
        /**
         * Installed WebAssembly plugins, such as Jira. Plugins describe their screens as data, which app-plugin-page
         * draws, so no plugin code runs in this window. A plugin only reaches what its plugin.json declares.
         */
        plugins = {
            list: (err) => tauri.core.invoke('plugin_list').catch(err ?? defaultErrHandler),
            /** The plugins Stoic Dreams publishes. Quiet on failure, since the catalog is optional to the page. */
            catalog: (err) => tauri.core.invoke('plugin_catalog').catch(err ?? (() => undefined)),
            /** Installs or updates a catalog plugin, after the backend checks its signatures. */
            installCatalog: (id, err) => tauri.core.invoke('plugin_install_catalog', { id }).catch(err ?? defaultErrHandler),
            /** Asks the user for a folder holding plugin.json and plugin.wasm, as a plugin's build writes them. */
            pickFolder: () => tauri.dialog.open({ directory: true, multiple: false, title: 'Choose a plugin folder' }).catch(() => undefined),
            /** The manifest in a plugin folder, read without installing, so its permissions can be shown first. */
            inspectFolder: (folder, err) => tauri.core.invoke('plugin_inspect_folder', { folder }).catch(err ?? defaultErrHandler),
            installFolder: (folder, err) => tauri.core.invoke('plugin_install_folder', { folder }).catch(err ?? defaultErrHandler),
            remove: (id, err) => tauri.core.invoke('plugin_remove', { id }).then(() => true).catch(err ?? defaultErrHandler),
            setEnabled: (id, enabled, err) => tauri.core.invoke('plugin_set_enabled', { id, enabled }).then(() => true).catch(err ?? defaultErrHandler),
            /** The plugin's declared variables, for its settings form. Secret values are never sent here. */
            settings: (id, err) => tauri.core.invoke('plugin_settings', { id }).catch(err ?? defaultErrHandler),
            /** Saves settings. A key left out keeps its value, and an empty value removes it. */
            saveSettings: (id, values, err) => tauri.core.invoke('plugin_save_settings', { id, values }).then(() => true).catch(err ?? defaultErrHandler),
            /** Has the open project use one of the plugin's sign-ins, or none with null. */
            useSignIn: (id, signIn, err) => tauri.core.invoke('plugin_use_sign_in', { id, signIn }).then(() => true).catch(err ?? defaultErrHandler),
            /** Turns a plugin with no settings on or off for the open project. */
            useInProject: (id, used, err) => tauri.core.invoke('plugin_use_in_project', { id, used }).then(() => true).catch(err ?? defaultErrHandler),
            render: (id, page, params, err) => tauri.core.invoke('plugin_render', { id, page, params }).catch(err ?? defaultErrHandler),
            /** request is { page, pageParams, action, params, form }. */
            action: (id, request, err) => tauri.core.invoke('plugin_action', { id, request }).catch(err ?? defaultErrHandler),
            /** A card from each plugin that has something to say about the selected repo's branch. */
            branchInfo: () => tauri.core.invoke('plugin_branch_info').catch(() => undefined),
            hostAction: (id, action, err) => tauri.core.invoke('plugin_host_action', { id, action }).catch(err ?? defaultErrHandler),
            /** Each plugin's notifications, as [{ id, name, items }] or [{ id, name, error }]. */
            notifications: () => tauri.core.invoke('plugin_notifications').catch(() => undefined),
            notificationRead: (id, notification, err) => tauri.core.invoke('plugin_notification_read', { id, notification }).then(() => true).catch(err ?? defaultErrHandler),
            /** Shows plugins' notifications in the Alerts panel, and keeps them current. */
            get alerts() { return pluginAlerts; },
            /** Rebuilds the Plugins part of the nav from the enabled plugins' pages. */
            refreshNav: refreshPluginNav,
            /** Calls `callback` with `{ id }` when a plugin is installed, updated, removed, or turned on or off. */
            onChanged: (callback) => tauri.event.listen('plugins-changed', event => callback(event.payload ?? {})),
        }
        projects = {
            isLoaded: false,
            waiting: [],
            /** Called each time a project has loaded, for as long as the page using it lasts. */
            loaded: new Set(),
            setLoaded(isLoaded) {
                this.isLoaded = isLoaded;
                if (isLoaded) {
                    this.waiting.splice(0).forEach(handler => this.call(handler));
                    [...this.loaded].forEach(handler => this.call(handler));
                }
            },
            /** Calls `handler` each time a project has loaded. Returns what stops it. */
            onLoaded(handler) {
                this.loaded.add(handler);
                return () => this.loaded.delete(handler);
            },
            /**
             * Runs what waits for a loaded project. One that fails, at once or later, is reported alone: the project
             * still loaded, and the others still run. Said in the app's alerts, since nothing on screen asked for it.
             */
            call(handler) {
                const report = ex => {
                    console.error(ex);
                    appAlert(`${ex?.message ?? ex}`, 'danger');
                };
                try {
                    Promise.resolve(handler()).catch(report);
                } catch (ex) {
                    report(ex);
                }
            },
            runWhenLoaded(handler) {
                if (this.isLoaded) {
                    this.call(handler);
                } else {
                    this.waiting.push(handler);
                }
            }
        }
        /**
         * The MyFi account Task Proxy is signed in to, approved in the user's browser on StoicDreams.com. The session
         * stays in the backend and the OS keychain, so the window only ever sees the account's id and name.
         */
        myfi = {
            /** { id, displayName, offline }, or null when signed out. offline means it is the saved account. */
            account: () => tauri.core.invoke('myfi_account').catch(() => null),
            /** Opens the approval page in the browser, and resolves with { code, url }: the code it should show. */
            signInStart: (err) => tauri.core.invoke('myfi_sign_in_start').catch(err ?? defaultErrHandler),
            /** Resolves with the account once approved, or null when cancelled. Rejects with why the sign-in ended. */
            signInWait: () => tauri.core.invoke('myfi_sign_in_wait'),
            signInCancel: () => tauri.core.invoke('myfi_sign_in_cancel').catch(() => { }),
            signOut: (err) => tauri.core.invoke('myfi_sign_out').then(() => true).catch(err ?? defaultErrHandler),
        }
        /**
         * Remote Connections: using this computer's Task Proxy from a browser on www.taskproxy.com, signed in to the same
         * account. Each of the first group resolves with the panel's status: { enabled, name, desktopId,
         * reachability: { reachable, error }, approved: [{ key, name, code, added, level, connected, route }],
         * waiting: [{ key, name, code, asked }], refused: [{ key, name, code, refused }], keepAwake, awake, awakeError }.
         */
        remoteConnections = {
            status: (err) => tauri.core.invoke('remote_status').catch(err ?? defaultErrHandler),
            /** Turns it on under a name for this computer, renames the computer when it is on, or turns it off. */
            setEnabled: (enabled, name, err) => tauri.core.invoke('remote_set_enabled', { enabled: !!enabled, name: name ?? null }).catch(err ?? defaultErrHandler),
            /** What an approved browser may do: view, work or commit. */
            setLevel: (key, level, err) => tauri.core.invoke('remote_browser_level', { key, level }).catch(err ?? defaultErrHandler),
            disconnect: (key, err) => tauri.core.invoke('remote_browser_disconnect', { key }).catch(err ?? defaultErrHandler),
            /** Lets a browser that was refused ask to connect again. */
            allow: (key, err) => tauri.core.invoke('remote_browser_allow', { key }).catch(err ?? defaultErrHandler),
            /** Whether the computer is kept awake while Remote Connections is on. */
            settings: (keepAwake, err) => tauri.core.invoke('remote_settings', { settings: { keepAwake: !!keepAwake } }).catch(err ?? defaultErrHandler),
            /** The latest things browsers did, newest first: [{ at, browser, browserName, cmd, ok, error }]. */
            log: (err) => tauri.core.invoke('remote_log').catch(err ?? defaultErrHandler),
            /**
             * These three also work from a connected browser, and resolve with { approved: [{ key, name, code, added,
             * current }], waiting: [{ key, name, code, asked }] }. current marks the browser asking.
             */
            browsers: (err) => tauri.core.invoke('remote_browsers').catch(err ?? defaultErrHandler),
            approve: (key, err) => tauri.core.invoke('remote_browser_approve', { key }).catch(err ?? defaultErrHandler),
            remove: (key, err) => tauri.core.invoke('remote_browser_remove', { key }).catch(err ?? defaultErrHandler),
            /** Calls back with { notice: { text, severity } or null } whenever what the panel shows changes. */
            onChanged: (callback) => tauri.event.listen('remote-changed', event => callback(event.payload ?? {})),
        }
        /** The Task Manager: the user's own processes, read only while it is open. */
        taskManager = {
            /** Lists processes, with the ports each listens on when `ports` is set, which takes longer to read. */
            list: (ports, errHandler) => tauri.core.invoke('list_processes', { ports: !!ports }).catch(errHandler ?? defaultErrHandler),
            /**
             * Asks a process to stop, or with `force` ends it at once, and with `children` everything it started.
             * `started` names the run, so a process that ended and whose pid was reused is never stopped.
             */
            stop: (pid, started, children, force) => tauri.core.invoke('stop_process', { pid, started, children: !!children, force: !!force }),
            /** Lets go of the process list while the Task Manager is closed. */
            close: () => tauri.core.invoke('close_task_manager', {}).catch(() => { }),
        }
        terminal = {
            /**
             * Starts a run in Rust, which keeps its state, output, and the queue. `project` is the path of a saved
             * project to run in, when it is not the open one, as for a queued commit.
             */
            run: (args) => tauri.core.invoke('run_script', args),
            runs: () => tauri.core.invoke('get_runs', {}),
            /** Output after batch `since` of run `run`, or everything kept, for a screen catching up. */
            output: (id, projectId, run, since) => tauri.core.invoke('get_run_output', { terminalId: id, projectId, run, since }),
            // projectId names the project a script runs in, when it is not the open one, as in All Running.
            stop: (id, projectId) => tauri.core.invoke('stop_run', projectId ? { terminalId: id, projectId } : { terminalId: id }),
            killAll: () => tauri.core.invoke('kill_all_scripts', {}),
            clear: (id, projectId) => tauri.core.invoke('clear_run_output', projectId ? { terminalId: id, projectId } : { terminalId: id }),
            remove: (id, projectId) => tauri.core.invoke('remove_run', projectId ? { terminalId: id, projectId } : { terminalId: id }),
            removeFinishedPageScripts: () => tauri.core.invoke('remove_finished_page_scripts', {}),
            /** Typed input, including control keys such as Ctrl+C, for a script running in a terminal. */
            write: (id, data, projectId) => tauri.core.invoke('write_terminal_input', projectId ? { terminalId: id, data, projectId } : { terminalId: id, data }),
            resize: (id, cols, rows, projectId) => tauri.core.invoke('resize_terminal', projectId ? { terminalId: id, cols, rows, projectId } : { terminalId: id, cols, rows }),
            onData: (callback) => tauri.event.listen('terminal-data', callback),
            onRunChanged: (callback) => tauri.event.listen('run-changed', callback),
            getPowerShellStatus: (errHandler) => tauri.core.invoke('get_powershell_status', {}).catch(errHandler ?? defaultErrHandler),
            autoInstallPowerShell: (errHandler) => tauri.core.invoke('auto_install_powershell', {}).catch(errHandler ?? defaultErrHandler)
        }
        async addProject(name, errHandler) {
            errHandler ??= defaultErrHandler;
            let result = await tauri.core.invoke('add_project', { name: name }).catch(errHandler);
            if (!result) return;
            let projects = await webui.proxy.getProjects().catch(errHandler) || [];
            projects.forEach(p => { if (p && p.path) p.path = p.path.replace(/\\/g, '/'); });
            webui.setData('app-projects', projects);
            return result;
        }
        async addProjectsMulti(errHandler) {
            errHandler ??= defaultErrHandler;
            let result = await tauri.core.invoke('add_projects_multi', {}).catch(errHandler);
            if (!result) return;
            let projects = await webui.proxy.getProjects().catch(errHandler) || [];
            projects.forEach(p => { if (p && p.path) p.path = p.path.replace(/\\/g, '/'); });
            webui.setData('app-projects', projects);
            return result;
        }
        checkUpdate(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('check_update', {}).catch(errHandler);
        }
        installUpdate(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('install_update', {}).catch(errHandler);
        }
        /**
         * Renames a saved project, then reloads the project list. A rename that fails goes to `errHandler`; a list that
         * couldn't be reloaded after it worked goes to `reloadErrHandler` (default `errHandler`), keeps the list it had,
         * and still resolves to the rename's result.
         */
        async renameProject(path, newName, errHandler, reloadErrHandler) {
            errHandler ??= defaultErrHandler;
            reloadErrHandler ??= errHandler;
            let result = await tauri.core.invoke('rename_project', { path: path, newName: newName }).catch(errHandler);
            if (!result) return;
            let reloadFailed = false;
            // Said on its own, so it says the rename worked as well.
            let projects = await webui.proxy.getProjects(err => {
                reloadFailed = true;
                reloadErrHandler(`The project was renamed, but the project list couldn't be reloaded: ${err}`);
            });
            if (!reloadFailed && Array.isArray(projects)) webui.setData('app-projects', projects);
            return result;
        }
        /** Removes a saved project, then reloads the project list, with errors handled as renameProject does. */
        async removeProject(path, errHandler, reloadErrHandler) {
            errHandler ??= defaultErrHandler;
            reloadErrHandler ??= errHandler;
            let result = await tauri.core.invoke('remove_project', { path: path }).catch(errHandler);
            if (!result) return;
            let reloadFailed = false;
            // Said on its own, so it says the project was removed as well.
            let projects = await webui.proxy.getProjects(err => {
                reloadFailed = true;
                reloadErrHandler(`The project was removed, but the project list couldn't be reloaded: ${err}`);
            });
            if (!reloadFailed && Array.isArray(projects)) webui.setData('app-projects', projects);
            return result;
        }
        deleteSecurityKey(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('delete_securitykey', {}).catch(errHandler);
        }
        getAppData(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('get_app_data', {}).catch(errHandler)
        }
        getProjectFile(filePath, errHandler) {
            errHandler ??= defaultErrHandler;
            let cleanPath = (filePath || '').replace(/\\/g, '/');
            return tauri.core.invoke('get_project_file', { filePath: cleanPath }).catch(errHandler);
        }
        /** A file's size in bytes, for the file preview. */
        getProjectFileSize(filePath, errHandler) {
            errHandler ??= defaultErrHandler;
            let cleanPath = (filePath || '').replace(/\\/g, '/');
            return tauri.core.invoke('get_project_file_size', { filePath: cleanPath }).catch(errHandler);
        }
        /**
         * An address the window can load a project file from, for previews. The backend streams it, so a video
         * loads a piece at a time instead of being sent whole (see services/file_server.rs).
         */
        async projectFileUrl(filePath, errHandler) {
            const base = await this.fileServerBase(errHandler);
            if (!base) return undefined;
            return `${base}/${encodeURIComponent((filePath || '').replace(/\\/g, '/'))}`;
        }
        /**
         * An address for one of a saved project's images, from its path in that project, when the project isn't the
         * open one. The file server serves only images that could be the project's icon from other projects.
         */
        async projectImageUrl(project, filePath, errHandler) {
            const base = await this.fileServerBase(errHandler);
            if (!base) return undefined;
            const encode = path => encodeURIComponent((path || '').replace(/\\/g, '/'));
            return `${base}/~project/${encode(project)}/${encode(filePath)}`;
        }
        /** The start of every project file's address on the file server, which pages use to show the project's images. */
        async fileServerBase(errHandler) {
            errHandler ??= defaultErrHandler;
            cache.fileServerBase ??= await tauri.core.invoke('get_file_server_base').catch(err => { errHandler(err); return undefined; });
            return cache.fileServerBase;
        }
        /**
         * Imports a folder of the open project's markdown files as pages, under a new folder named `parent` or at the top
         * of the navigation (services/page_import.rs), then saves the navigation with them. Resolves to
         * `{navigation, pages, skipped}`. `overrides`, by file, give a page its own `{title, subtitle, navPath}`.
         */
        async importPageFolder(folder, parent, errHandler, overrides) {
            errHandler ??= defaultErrHandler;
            if (!webui.projectData?.id) return;
            const projectId = webui.projectData.id;
            const result = await tauri.core.invoke('import_page_folder', {
                folder: folder || '', parent: parent || null, navigation: webui.projectData.navigation || [],
                // Sent only with AI suggestions to use, so an import without them asks just what it did before.
                ...(overrides ? { overrides } : {}),
            }).catch(errHandler);
            if (!result || webui.projectData?.id !== projectId) return;
            webui.projectData.navigation = result.navigation;
            // A navigation that couldn't be saved is not an import: errHandler has said why. Saved, the backend
            // answers with text; whatever errHandler returns, such as an alert's own result, is not a save.
            let saveFailed = false;
            const saved = await this.saveProjectData(err => { saveFailed = true; return errHandler(err); });
            if (saveFailed || typeof saved !== 'string') return;
            return result;
        }
        /** What importing a folder would make, page by page, without writing anything: `[{file, title, subtitle, navPath, excerpt}]`. */
        planPageFolder(folder, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('plan_page_folder', { folder: folder || '' }).catch(errHandler);
        }
        /** One of the open project's markdown files as page segments, with its links rewritten for a page. */
        importPageFile(file, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('import_page_file', { file: (file || '').replace(/\\/g, '/') }).catch(errHandler);
        }
        searchProjectFiles(filter, display, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('search_project_files', { filter: filter, display: display }).catch(errHandler);
        }
        saveProjectFile(filePath, contents, errHandler) {
            errHandler ??= defaultErrHandler;
            let cleanPath = (filePath || '').replace(/\\/g, '/');
            return tauri.core.invoke('save_project_file', { filePath: cleanPath, contents: contents }).catch(errHandler);
        }
        getProjectData(project, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('get_project_data', { project: project }).catch(errHandler);
        }
        async getProjects(errHandler) {
            errHandler ??= defaultErrHandler;
            const interceptKeychainError = (err) => {
                if (typeof err === 'string' && err.includes('Failed to retrieve security key')) {
                    return [];
                }
                return errHandler(err);
            };
            if (firstLoad) {
                firstLoad = false;
                isLoading.projects = true;
                let projects = await tauri.core.invoke('load_projects', {}).catch(interceptKeychainError);
                delete isLoading.projects;
                return projects;
            } else {
                let counter = 0;
                while (counter++ < 1000 && isLoading.projects) {
                    await webui.wait(10);
                }
                return await tauri.core.invoke('get_projects', {}).catch(interceptKeychainError);
            }
        }
        async getScripts(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('get_scripts', {}).catch(errHandler);
        }
        hasSecurityKey(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('has_securitykey', {}).catch(errHandler);
        }
        saveAppData(errHandler) {
            errHandler ??= defaultErrHandler;
            // A remote browser sends its change, and the computer saves it with the rest.
            if (remote) return this.syncAppData(errHandler);
            syncedCopy.app = copyOf(webui.taskProxyData);
            return tauri.core.invoke('save_app_data', { data: webui.taskProxyData }).catch(errHandler);
        }
        /** Update the backend's copy, and every other screen's, without writing to disk, for changes that happen often. */
        syncAppData(errHandler) {
            errHandler ??= defaultErrHandler;
            if (!webui.taskProxyData) return;
            return sendPatch('app', webui.taskProxyData, errHandler);
        }
        /** Saves the open project, or data, a project that is no longer open, without making it the open one. */
        saveProjectData(errHandler, data) {
            errHandler ??= defaultErrHandler;
            // A remote browser sends changes to the open project, and the computer saves them with the rest.
            if (remote) {
                if (data && data !== webui.projectData) return Promise.resolve();
                if (webui.projectData?.navigation) webui.setData('app-nav-routes', webui.projectData.navigation);
                return this.syncProjectData(errHandler);
            }
            if (data && data !== webui.projectData) {
                if (!data.id) return;
                return tauri.core.invoke('save_project_data', { data }).catch(errHandler);
            }
            if (!webui.projectData || !webui.projectData.id) {
                return;
            }
            webui.setData('app-nav-routes', webui.projectData.navigation);
            syncedCopy.project = copyOf(webui.projectData);
            return tauri.core.invoke('save_project_data', { data: webui.projectData }).catch(errHandler);
        }
        initEmojiSearch(supportedEmojis, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('init_emoji_search', { supportedEmojis: supportedEmojis }).catch(errHandler);
        }
        searchEmojis(query, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('search_emojis', { query: query }).catch(errHandler);
        }
        setSecurityKey(secKey, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('set_securitykey', { securityKey: secKey }).catch(errHandler);
        }
        closeProject(errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('clear_current_project', {}).catch(errHandler);
        }
        /** Pick up changes made to shared project files on disk, such as by a git pull. */
        async reloadProjectFiles(errHandler) {
            errHandler ??= defaultErrHandler;
            if (!webui.projectData || !webui.projectData.id) return;
            await this.syncProjectData(errHandler);
            const projectId = webui.projectData.id;
            const reloaded = await tauri.core.invoke('reload_project_files', {}).catch(errHandler);
            if (!reloaded || webui.projectData.id !== projectId) return;
            webui.projectData.navigation = reloaded.navigation;
            webui.projectData.variables = reloaded.variables;
            // Rust read these, so it has them already.
            if (syncedCopy.project?.id === projectId) {
                syncedCopy.project.navigation = copyOf(reloaded.navigation);
                syncedCopy.project.variables = copyOf(reloaded.variables);
            }
            webui.setData('app-nav-routes', reloaded.navigation);
        }
        /** A page script filled with its values, masked, for showing. `pageValues` are those typed or set on the page. */
        pageScriptPreview(script, pageValues, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('page_script_preview', { script, pageValues: pageValues || {} }).catch(errHandler);
        }
        /** Runs a page script in the open project, filled with its values by Rust. Resolves to its run. */
        runPageScript(terminalId, script, pageValues, errHandler) {
            errHandler ??= defaultErrHandler;
            return tauri.core.invoke('run_page_script', { terminalId, script, pageValues: pageValues || {} }).catch(errHandler);
        }
        /** Page scripts come from the repository, so ask before running any from a new project. */
        confirmProjectScript(script) {
            const path = webui.projectData?.path;
            return this.confirmTrustProject({
                title: 'Run Script From This Project?',
                content: `
                    <p>This script comes from the files in <strong>${webui.escapeForHTML(path ?? '')}</strong> and can do anything your user account can do. Only continue if you trust this project.</p>
                    <pre style="max-height:40vh;overflow:auto;">${webui.escapeForHTML(script)}</pre>
                `,
                confirm: 'Trust Project & Run',
            });
        }
        /**
         * Resolves true when the open project is trusted, asking first when it isn't: `{title, about (text) or content
         * (HTML), confirm}`. Trusting it lets page scripts and command providers run in it.
         */
        confirmTrustProject({ title, about, content, confirm }) {
            const path = webui.projectData?.path;
            const trusted = webui.getData('app-trusted-projects') || [];
            if (!path || trusted.includes(path)) return Promise.resolve(true);
            return new Promise(resolve => {
                webui.dialog({
                    title,
                    content: content ?? `<p>${webui.escapeForHTML(about ?? '')}</p><p><strong>${webui.escapeForHTML(path)}</strong></p>`,
                    confirm,
                    cancel: 'Cancel',
                    onconfirm: () => {
                        const nowTrusted = [...trusted, path];
                        webui.setData('app-trusted-projects', nowTrusted);
                        // Rust checks trust before it runs a page script, so it must have this first.
                        webui.taskProxyData.data['app-trusted-projects'] = nowTrusted;
                        resolve(Promise.resolve(webui.proxy.syncAppData()).then(() => true, () => true));
                        return true;
                    },
                    // Cancel, Escape, and the close button reject the dialog's promise.
                }).catch(() => resolve(false));
            });
        }
        /** Update the backend's copy of the open project, and every other screen's, without writing to disk. */
        syncProjectData(errHandler) {
            errHandler ??= defaultErrHandler;
            if (!webui.projectData || !webui.projectData.id) {
                return;
            }
            return sendPatch('project', webui.projectData, errHandler);
        }
        terminalHelpers = {
            _listenersAttached: false,
            /** What runAndWait waits for, by run number. */
            _waits: new Map(),
            /**
             * A copy of the runs Rust keeps for a project (`services/runs.rs`), which the `run-changed` and
             * `terminal-data` events keep current. Which terminal is shown is this screen's own. Kept out of webui
             * data because every setData clones and compares its value, which grows with the amount of output.
             */
            getState(projectId) {
                const id = projectId ?? webui.projectData?.id ?? '';
                if (!terminalStates.has(id)) {
                    terminalStates.set(id, {
                        activeId: 'live',
                        allScripts: [],
                        terminals: {
                            'live': this.newTerminal('live', { name: 'Live Command' })
                        }
                    });
                }
                return terminalStates.get(id);
            },
            /** Output is kept as the text the script wrote, colors and cursor movement included. */
            newTerminal(id, fields) {
                return { id: id, name: id, status: 'Ready', script: '', output: [], outputSize: 0, interactive: false, isLive: id === 'live', run: 0, rev: 0, seq: 0, cleared: 0, ...fields };
            },
            /** The size of the terminal view, so scripts start at the width they will be shown at. */
            viewSize: null,
            setViewSize(size) {
                if (size && size.cols > 0 && size.rows > 0) this.viewSize = { cols: size.cols, rows: size.rows };
            },
            appendOutput(term, data) {
                term.output.push(data);
                term.outputSize += data.length;
                if (term.outputSize <= maxTerminalOutput) return;
                while (term.output.length > 1 && term.outputSize - term.output[0].length > maxTerminalOutput) {
                    term.outputSize -= term.output.shift().length;
                }
                // Start the kept output on a new line, so a replay never begins inside a color code.
                const first = term.output[0];
                const cut = Math.max(0, first.length - (maxTerminalOutput - (term.outputSize - first.length)));
                const lineStart = first.indexOf('\n', cut);
                const trimmed = lineStart === -1 ? '' : first.substring(lineStart + 1);
                term.outputSize -= first.length - trimmed.length;
                term.output[0] = trimmed;
            },
            /** Brings this screen's copy of a run up to date. An update older than the copy is ignored. */
            applyRun(info) {
                if (!info?.id) return null;
                const state = this.getState(info.projectId);
                let term = state.terminals[info.id];
                if (term && term.rev > info.rev) return term;
                term ??= state.terminals[info.id] = this.newTerminal(info.id);
                const newRun = term.run !== info.run;
                const cleared = term.cleared !== info.cleared;
                Object.assign(term, {
                    name: info.name, status: info.status, exitCode: info.exitCode ?? null, stopped: !!info.stopped,
                    startedAt: info.startedAt, endedAt: info.endedAt ?? null, isPageScript: !!info.isPageScript,
                    isLive: !!info.isLive, script: info.script ?? '', args: info.args || [], interactive: !!info.interactive,
                    projectId: info.projectId, projectName: info.projectName, run: info.run, rev: info.rev, cleared: info.cleared,
                });
                if (newRun) term.seq = 0;
                if (newRun || cleared) this._clearCopy(term, info.projectId);
                if (!term.isPageScript && !term.isLive && !state.allScripts.includes(term.id)) state.allScripts.push(term.id);
                if (term.status === 'Finished') {
                    const resolve = this._waits.get(term.run);
                    this._waits.delete(term.run);
                    resolve?.(term.stopped ? null : term.exitCode);
                }
                webui.setData('app-terminal-refresh', Date.now());
                return term;
            },
            _clearCopy(term, projectId) {
                term.output = [];
                term.outputSize = 0;
                webui.setData('app-terminal-cleared', { terminalId: term.id, projectId: this.otherProject(projectId), tick: Date.now() });
            },
            _removeCopy(projectId, terminalId) {
                const state = this.getState(projectId);
                const term = state.terminals[terminalId];
                if (!term || term.isLive || term.status === 'Running') return;
                delete state.terminals[terminalId];
                if (state.activeId === terminalId) state.activeId = 'live';
                webui.setData('app-terminal-refresh', Date.now());
            },
            /**
             * Fetches the output this screen is missing, such as after it reloads, or when a batch was missed.
             * Batches that arrive meanwhile are covered by fetching again.
             */
            async catchUp(term, projectId) {
                if (term._catchingUp) {
                    term._catchUpAgain = true;
                    return;
                }
                term._catchingUp = true;
                try {
                    do {
                        term._catchUpAgain = false;
                        const run = term.run;
                        const missing = await webui.proxy.terminal.output(term.id, projectId, run, term.seq || null).catch(() => null);
                        if (!missing || missing.run !== term.run || run !== term.run) continue;
                        if (missing.reset) {
                            term.output = [];
                            term.outputSize = 0;
                            if (missing.data) this.appendOutput(term, missing.data);
                            term.seq = missing.seq;
                            webui.setData('app-terminal-cleared', { terminalId: term.id, projectId: this.otherProject(projectId), tick: Date.now() });
                        } else if (missing.seq > term.seq) {
                            if (missing.data) this.appendOutput(term, missing.data);
                            term.seq = missing.seq;
                            if (missing.data) document.dispatchEvent(new CustomEvent('term-data', { detail: { projectId, terminalId: term.id, data: missing.data } }));
                        }
                    } while (term._catchUpAgain);
                } finally {
                    term._catchingUp = false;
                }
            },
            /**
             * Asks Rust to stop a run: Ctrl+C for a script in a terminal, forced after a few seconds if it keeps running.
             * `errHandler` says why it couldn't, such as by the Stop button pressed.
             */
            async stopScript(id, projectId, errHandler) {
                const term = this.getState(projectId).terminals[id];
                if (!term || term.status !== 'Running') return;
                await webui.proxy.terminal.stop(id, this.otherProject(projectId)).catch(errHandler || (err => appAlert(err)));
            },
            /**
             * Runs a script in a terminal of the open project, resolving with Started, or Queued when `useQueue` has it
             * wait for what is running. `displayScript` is what the Terminal Manager shows. Page scripts pass a copy
             * with injected values masked, since what runs can contain secrets.
             */
            async runScript(id, scriptContent, args, inSeparateWindow, useQueue, isPageScript, displayScript) {
                return (await this._start(id, scriptContent, args, inSeparateWindow, useQueue, isPageScript, displayScript)).result;
            },
            /** `project`, as `{ id, path, name }`, runs it in another saved project, kept with that project's terminals. */
            async _start(id, scriptContent, args, inSeparateWindow, queue, isPageScript, displayScript, project) {
                this.ensureListeners();
                const other = project && this.otherProject(project.id) ? project : null;
                const run = () => webui.proxy.terminal.run({
                    terminalId: id, scriptContent, args: args || [], inSeparateWindow: !!inSeparateWindow,
                    cols: this.viewSize?.cols ?? null, rows: this.viewSize?.rows ?? null,
                    ...(other ? { project: other.path } : {}),
                    queue: !!queue, isPageScript: !!isPageScript, ...(displayScript !== undefined ? { displayScript } : {}),
                });
                let started;
                try {
                    started = await run();
                } catch (err) {
                    // Rust runs a project's own script files only once the project is trusted: asked here, then again.
                    if (other || !/before running its scripts/.test(`${err}`)) throw err;
                    if (!await webui.proxy.confirmProjectScript(scriptContent)) throw 'Cancelled: the project isn\'t trusted to run its scripts.';
                    started = await run();
                }
                if (started?.run) this.applyRun(started.run);
                return started || { result: 'Started', run: null };
            },
            /**
             * Runs a script now and resolves with its exit code once it ends, or null when it was stopped.
             * Throws when it cannot start, such as when the same terminal is already running a script.
             */
            async runAndWait(id, scriptContent, displayScript, project) {
                const started = await this._start(id, scriptContent, [], false, false, false, displayScript, project);
                const info = started.run;
                if (!info) return null;
                const term = this.getState(info.projectId).terminals[info.id];
                if (term?.run === info.run && term.status === 'Finished') return term.stopped ? null : term.exitCode;
                return new Promise(resolve => this._waits.set(info.run, resolve));
            },
            /**
             * How a terminal's last run went: `state` is Running, Finished, or Failed, and `elapsed` is how long it ran,
             * or has run so far, in milliseconds. Null when it has not run. A run fails when it was stopped or exited
             * with an error code. One whose exit code is unknown, such as in its own window, counts as finished.
             */
            runStatus(term, now = Date.now()) {
                if (!term?.startedAt) return null;
                const running = term.status === 'Running';
                const failed = !running && (term.stopped || (Number.isInteger(term.exitCode) && term.exitCode !== 0));
                return {
                    state: running ? 'Running' : failed ? 'Failed' : 'Finished',
                    elapsed: Math.max(0, (running ? now : term.endedAt ?? now) - term.startedAt),
                };
            },
            /** A duration in milliseconds as hours, minutes, seconds, and milliseconds, as in 00:23:45.473. */
            formatElapsed(ms) {
                ms = Math.max(0, Math.floor(ms || 0));
                const pad = (value, size = 2) => `${value}`.padStart(size, '0');
                const hours = Math.floor(ms / 3600000);
                return `${pad(hours)}:${pad(Math.floor(ms / 60000) % 60)}:${pad(Math.floor(ms / 1000) % 60)}.${pad(ms % 1000, 3)}`;
            },
            /** Forget a terminal and its output, on every screen. Running scripts and the live terminal are kept. */
            removeTerminal(id, projectId) {
                let state = this.getState(projectId);
                const term = state.terminals[id];
                if (!term || term.isLive || term.status === 'Running') return false;
                delete state.terminals[id];
                if (state.activeId === id) state.activeId = 'live';
                if (term.run) webui.proxy.terminal.remove(id, this.otherProject(projectId)).catch(() => { });
                return true;
            },
            /** Forget every page script that is not running, on every screen. Returns how many were removed. */
            removeFinishedPageScripts() {
                let state = this.getState();
                const ids = Object.values(state.terminals)
                    .filter(term => term.isPageScript && !term.isLive && term.status !== 'Running')
                    .map(term => term.id);
                ids.forEach(id => {
                    delete state.terminals[id];
                    if (state.activeId === id) state.activeId = 'live';
                });
                if (ids.length) webui.proxy.terminal.removeFinishedPageScripts().catch(() => { });
                return ids.length;
            },
            /** Listens for run updates and output, and loads the runs Rust already has, such as after a reload. */
            ensureListeners() {
                if (this._listenersAttached || !webui.proxy?.terminal) return;
                this._listenersAttached = true;
                webui.proxy.terminal.onRunChanged((event) => {
                    const { projectId, terminalId, run } = event.payload || {};
                    if (run) this.applyRun(run);
                    else this._removeCopy(projectId, terminalId);
                });
                webui.proxy.terminal.onData((event) => {
                    const data = event.payload;
                    const term = this.getState(data.projectId).terminals[data.terminalId];
                    if (!term || typeof data.data !== 'string' || data.run !== term.run || data.seq <= term.seq) return;
                    // A batch is missing, so fetch everything after the last one this screen has.
                    if (data.seq !== term.seq + 1 || term._catchingUp) return this.catchUp(term, data.projectId);
                    term.seq = data.seq;
                    this.appendOutput(term, data.data);
                    document.dispatchEvent(new CustomEvent('term-data', { detail: data }));
                });
                Promise.resolve(webui.proxy.terminal.runs()).then(runs => {
                    (runs || []).forEach(info => {
                        const term = this.applyRun(info);
                        if (term && term.run === info.run && !term.seq) this.catchUp(term, info.projectId);
                    });
                }).catch(() => { });
            },
            /**
             * The Terminal Manager's views, for its switch: the live terminal, saved scripts, this project's page
             * scripts, what is running in this project, what is running in every project, and what has finished in
             * every project.
             */
            filters: ['Live', 'Saved', 'Page', 'Running', 'All Running', 'Finished'],
            /** The views that list running scripts, and that a run opens the Terminal Manager on. */
            runningFilters: ['Running', 'All Running'],
            /** How many scripts are running, in every project, for the Terminals button's count. */
            runningCount() {
                let count = 0;
                for (const state of terminalStates.values()) {
                    count += Object.values(state.terminals).filter(term => term.status === 'Running').length;
                }
                return count;
            },
            /** The project id to send with a terminal command, which is only needed for a project that is not open. */
            otherProject(projectId) {
                return projectId && projectId !== (webui.projectData?.id ?? '') ? projectId : undefined;
            },
            /** A dropdown value for a terminal: its id, or for another project's terminal, `<project id>::<id>`. */
            terminalValue(id, projectId) {
                return this.otherProject(projectId) ? `${projectId}::${id}` : id;
            },
            /** A dropdown value as `{ id, projectId }`, where projectId is undefined for the open project. */
            parseTerminalValue(value) {
                const at = `${value ?? ''}`.indexOf('::');
                if (at === -1) return { id: value, projectId: undefined };
                return { id: value.substring(at + 2), projectId: value.substring(0, at) };
            },
            /**
             * The Terminal Manager's script list for one of its `filters`. Live has none, since it is the live terminal.
             * In the running views, `watching`, as `{ id, projectId }`, stays listed after it finishes, so a script being
             * watched does not vanish from the list the moment it ends.
             */
            async getDropdownOptions(state, filter, watching) {
                const options = [];
                // A saved script is shown by its file's name, with its path as the tooltip, since a path is cut off.
                const fileName = path => path.split(/[\\/]/).filter(Boolean).pop() || path;
                const add = (id, display, projectId, title) => {
                    const value = this.terminalValue(id, projectId);
                    if (!options.some(option => option.value === value)) options.push({ id: value, value, display, title: title || display });
                };
                const shortName = term => term.id === 'live' ? 'Live Command' : term.isPageScript ? term.name : fileName(term.name);
                const nameOf = (term, projectId) => {
                    const name = shortName(term);
                    return this.otherProject(projectId) ? `${term.projectName || 'Another project'}: ${name}` : name;
                };
                const titleOf = (term, projectId) => {
                    const name = term.id === 'live' ? 'Live Command' : term.name;
                    return this.otherProject(projectId) ? `${term.projectName || 'Another project'}: ${name}` : name;
                };
                const isWatched = (term, projectId) => watching?.id === term.id
                    && (this.otherProject(watching.projectId) ?? '') === (this.otherProject(projectId) ?? '');
                const listed = (term, projectId) => term.status === 'Running' || isWatched(term, projectId);
                if (filter === 'Saved') {
                    state.allScripts = await webui.proxy.getScripts() || [];
                    state.allScripts.forEach(path => {
                        if (path.indexOf('taskproxy_tmp_') !== -1) return;
                        add(path, `${fileName(path)} (${state.terminals[path]?.status ?? 'Ready'})`, undefined, path);
                    });
                } else if (filter === 'Page') {
                    Object.values(state.terminals).forEach(term => {
                        if (term.isPageScript) add(term.id, `${term.name} (${term.status})`);
                    });
                } else if (filter === 'Running') {
                    Object.values(state.terminals).forEach(term => {
                        if (listed(term)) add(term.id, `${nameOf(term)} (${term.status})`, undefined, titleOf(term));
                    });
                } else if (filter === 'All Running') {
                    for (const [projectId, projectState] of terminalStates) {
                        Object.values(projectState.terminals).forEach(term => {
                            if (listed(term, projectId)) add(term.id, `${nameOf(term, projectId)} (${term.status})`, projectId, titleOf(term, projectId));
                        });
                    }
                } else if (filter === 'Finished') {
                    // Every run that has ended, in every project, the latest first, saying whether it failed.
                    const ended = [];
                    for (const [projectId, projectState] of terminalStates) {
                        Object.values(projectState.terminals).forEach(term => {
                            const run = this.runStatus(term);
                            if (run && (run.state !== 'Running' || isWatched(term, projectId))) ended.push({ term, projectId, run });
                        });
                    }
                    ended.sort((a, b) => (b.term.endedAt ?? Infinity) - (a.term.endedAt ?? Infinity));
                    ended.forEach(({ term, projectId, run }) => add(term.id, `${nameOf(term, projectId)} (${run.state})`, projectId, titleOf(term, projectId)));
                }
                return options;
            },
            /** Empties a terminal's output, on every screen. */
            clearOutput(id, projectId) {
                let state = this.getState(projectId);
                const term = state.terminals[id];
                if (!term) return;
                this._clearCopy(term, projectId);
                if (term.run) webui.proxy.terminal.clear(id, this.otherProject(projectId)).catch(() => { });
            }
        }
    }
    /**
     * How a drawer that remembers its state, such as the Tools drawer docked on the right, is kept. The web UI keeps
     * data-state in the browser's session storage, which a restarted app doesn't have, so the app keeps it in its own
     * data, which lasts across restarts.
     */
    const drawerStateKey = drawer => `app-drawer-${drawer.classList[0] || 'drawer'}`;
    const drawerStateAttrs = drawer => (drawer.dataset.state || '').split('|').filter(Boolean);
    const drawersWithState = () => [...document.querySelectorAll('webui-drawer[data-state]')];
    /** The values to keep for a drawer's state attributes, as the web UI saves them. */
    function drawerStateValues(drawer) {
        const state = {};
        drawerStateAttrs(drawer).forEach(attr => {
            const own = typeof drawer.stateValue === 'function' ? drawer.stateValue(attr) : undefined;
            const value = own !== undefined ? own : drawer.attributes[attr]?.value;
            if (value && value !== 'undefined') state[attr] = value;
        });
        return state;
    }
    /** Puts back a drawer's state from the app's data, where it was saved. Nothing saved leaves the drawer as it is. */
    function restoreDrawerState() {
        drawersWithState().forEach(drawer => {
            const saved = webui.getData(drawerStateKey(drawer));
            if (!saved || typeof saved !== 'object') return;
            drawerStateAttrs(drawer).forEach(attr => {
                if (saved[attr]) {
                    drawer.setAttribute(attr, saved[attr]);
                } else {
                    drawer.removeAttribute(attr);
                }
            });
        });
    }
    /** Keeps a drawer's state in the app's data whenever it changes. Watch only after restoring, or the defaults would replace it. */
    function watchDrawerState() {
        drawersWithState().forEach(drawer => {
            const save = () => {
                const state = drawerStateValues(drawer);
                if (!same(state, webui.getData(drawerStateKey(drawer)) || {})) webui.setData(drawerStateKey(drawer), state);
            };
            new MutationObserver(save).observe(drawer, { attributes: true, attributeFilter: drawerStateAttrs(drawer) });
        });
    }
    const ignoreAppDataFields = ['app-api', 'app-name', 'app-company-singular', 'app-company-possessive', 'app-domain', 'app-not-found-html', 'app-data-endpoint', 'app-content-endpoint', 'webui-version', 'app-projects', 'page-path']
    runWhenWebUIReady(async () => {
        webui.isclosing = (msg) => {
            webui.dialog({ content: msg, isLoading: true });
        };
        webui._appSettings.isDesktopApp = true;
        webui.proxy = new Tauri();
        // Closing: what this window changed and hasn't sent yet, such as a setting changed a moment ago or a draft
        // still being typed, is sent before Rust saves, then Rust is told it can (services wait for close_ready).
        tauri.event.listen('webui-isclosing', async event => {
            webui.isclosing(event.payload);
            try {
                window.dispatchEvent(new CustomEvent('taskproxy-closing'));
                await Promise.allSettled([webui.proxy.syncAppData(() => undefined), webui.proxy.syncProjectData(() => undefined)]);
            } finally {
                tauri.core.invoke('close_ready').catch(() => undefined);
            }
        });
        // Rust keeps the runs, so a window that reloads still shows what is running and what it wrote.
        webui.proxy.terminalHelpers.ensureListeners();
        // A failure has already been shown. Carrying on with blank data could overwrite what was saved.
        // Asked together, since neither waits on the other.
        let [data, version] = await Promise.all([webui.proxy.getAppData(), webui.proxy.getVersion()]);
        if (!data) return;
        if (version) data.data['app-version'] = `v${version}`;
        webui.taskProxyData = data;
        syncedCopy.app = copyOf(data);
        tauri.event.listen('data-changed', event => applyDataChange(event.payload));
        // A language server's errors and warnings, kept for the open project's files. The editor and Files' Problems
        // list hear of each change through `app-lsp-diagnostics` on the document.
        tauri.event.listen('lsp-diagnostics', event => {
            const { root, path, diagnostics } = event.payload ?? {};
            const open = `${webui.projectData?.path ?? ''}`.replace(/\\/g, '/');
            if (!path || `${root ?? ''}`.replace(/\\/g, '/') !== open) return;
            lspDiagnostics.root = open;
            lspDiagnostics.set(path, Array.isArray(diagnostics) ? diagnostics : []);
            document.dispatchEvent(new CustomEvent('app-lsp-diagnostics', { detail: { path } }));
        });
        webui.proxy.projects.onLoaded(() => {
            if (!lspDiagnostics.size || lspDiagnostics.root === `${webui.projectData?.path ?? ''}`.replace(/\\/g, '/')) return;
            lspDiagnostics.clear();
            document.dispatchEvent(new CustomEvent('app-lsp-diagnostics', { detail: {} }));
        });
        // Terminal state used to be stored here, along with all of its output.
        let keysDeleted = 'app-terminal-state' in webui.taskProxyData.data;
        delete webui.taskProxyData.data['app-terminal-state'];
        const globalVarKeys = (webui.taskProxyData.variables || []).map(v => v.split('|')[0]);
        Object.keys(webui.taskProxyData.data).forEach(key => {
            const isAppKey = key.startsWith("app-") || key.startsWith("session-") || ["page-path", "page-title", "page-subtitle", "webui-version"].includes(key);
            const isGlobalVar = globalVarKeys.includes(key);
            if (!isAppKey && !isGlobalVar) {
                delete webui.taskProxyData.data[key];
                keysDeleted = true;
            }
        });
        if (keysDeleted) {
            webui.proxy.saveAppData();
        }
        refreshPluginNav();
        pluginAlerts.start();
        // A plugin installed, updated, removed, or turned on or off, here or on another screen. Its pages and cards
        // listen for the window's plugins-changed event to draw again with the code now installed.
        webui.proxy.plugins.onChanged(change => {
            refreshPluginNav();
            window.dispatchEvent(new CustomEvent('plugins-changed', { detail: { id: change.id } }));
        });
        // AI commit messages kept from before a restart are saved by the Git Controller's code as their projects open,
        // so it loads now when any are waiting, rather than only once a Git Controller is drawn.
        if (Object.keys(webui.taskProxyData.data['app-ai-pending-commit-messages'] || {}).length) {
            document.querySelector('webui-app')?.setAttribute('preload', 'app:git-manager');
        }
        webui.projectData = { navigation: [], data: {} };
        webui.projectData.data ??= {};
        webui.projectData.navigation ??= [];
        const getData = webui.getData.bind(webui);
        const setData = webui.setData.bind(webui);
        webui.getData = function (key) {
            let ks = key.indexOf('.') !== -1 ? key.split('.') : [null, key];
            const scope = ks[0];
            key = ks[1];
            const isAppKey = key.startsWith("app-") || key.startsWith("session-") || ["page-path", "page-title", "page-subtitle"].includes(key);
            // Tokens are read with getProjectData or getGlobalData, never by page content.
            if (patKeys.includes(key)) return undefined;
            if (scope !== projectScope && scope !== globalScope && (isAppKey || getData('app-env-page-enabled'))) {
                // Check Page Data
                let value = getData(key);
                if (value !== undefined) return value;
            }
            if (scope !== globalScope && (isAppKey || getData('app-env-project-enabled'))) {
                // Check Project Data. Project fields need the scope, or they would hide variables of the same name.
                let value = scope === projectScope && projectRootGetVars.indexOf(key) !== -1 ? webui.projectData[key] : webui.projectData.data[key];
                if (value !== undefined) return value;
            }
            if (!isAppKey && !getData('app-env-global-enabled')) return undefined;
            // Return Global Data
            return webui.taskProxyData.data[key];
        }
        webui.setData = function (key, value) {
            let ks = key.indexOf('.') !== -1 ? key.split('.') : [null, key];
            const scope = ks[0];
            key = ks[1];
            if (scope === projectScope) {
                webui.setProjectData(key, value);
            } else if (scope === globalScope) {
                webui.setGlobalData(key, value);
            }
            setData(key, value);
        }
        restoreDrawerState();
        watchDrawerState();
        /**
         * The value of a variable, for injecting into scripts. Unlike getData, this never falls back
         * to framework settings such as app-name, which a script's $name must not pick up.
         */
        webui.getVariable = function (key) {
            if (patKeys.includes(key)) return undefined;
            if (/^(app|session|page)-/.test(webui.toSnake(key, '-'))) return undefined;
            if (getData('app-env-page-enabled')) {
                let value = webui.getNestedData(key, window.appData);
                if (value !== undefined) return value;
            }
            if (getData('app-env-project-enabled')) {
                let value = webui.projectData.data[key];
                if (value !== undefined) return value;
            }
            return getData('app-env-global-enabled') ? webui.taskProxyData.data[key] : undefined;
        }
        webui.getProjectData = function (key) {
            if (projectRootGetVars.indexOf(key) !== -1) {
                return webui.projectData[key];
            }
            return webui.projectData.data[key];
        }
        webui.getGlobalData = function (key) {
            return webui.taskProxyData.data[key];
        }
        webui.setProjectData = function (key, value) {
            if (projectRootSetVars.indexOf(key) !== -1) {
                webui.projectData[key] = value;
                return;
            }
            webui.projectData.data[key] = value;
        }
        webui.setGlobalData = function (key, value) {
            webui.taskProxyData.data[key] = value;
            if (!webui.taskProxyData.variables) webui.taskProxyData.variables = [];
            if (!webui.taskProxyData.variables.some(v => v.split('|')[0] === key)) {
                webui.taskProxyData.variables.push(`${key}|secret|`);
                webui.taskProxyData.variables.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
            }
        }
        webui.deleteProjectData = function(key) {
            delete webui.projectData.data[key];
        }
        webui.deleteGlobalData = function(key) {
            delete webui.taskProxyData.data[key];
            if (!webui.taskProxyData.variables) webui.taskProxyData.variables = [];
            webui.taskProxyData.variables = webui.taskProxyData.variables.filter(v => v.split('|')[0] !== key);
        }
        renameThemes(data.data);
        Object.entries(data.data).forEach(([key, value]) => {
            if (ignoreAppDataFields.indexOf(key) !== -1 || patKeys.includes(key)) return;
            // Global variables are read from webui.taskProxyData. Copying them into page data would hide a
            // project value of the same name until the page changed.
            const isAppKey = key.startsWith("app-") || key.startsWith("session-") || ["page-path", "page-title", "page-subtitle"].includes(key);
            if (!isAppKey) return;
            webui.setData(key, value);
        });
        // Variables work until a scope is switched off, including on a new install.
        ['app-env-page-enabled', 'app-env-project-enabled', 'app-env-global-enabled'].forEach(key => {
            if (data.data[key] === undefined) setData(key, true);
        });
        webui.watchAppDataChanges(queueAppDataChanges);
        // The theme and its adjusted colors (webui-theme-selector) are session data, which the loader keeps in the
        // browser only while it may store data, so they are saved with the app's data too, and restored from it above.
        // A remote browser's theme is its own, so it never replaces the computer's.
        webui.watchSessionDataChanges((changes, sessionData) => {
            if (remote || !savedSessionKeys.includes(changes.property)) return;
            const value = sessionData[changes.property];
            if (same(value, webui.taskProxyData.data[changes.property])) return;
            if (value === undefined) delete webui.taskProxyData.data[changes.property];
            else webui.taskProxyData.data[changes.property] = copyOf(value);
            webui.proxy.syncAppData();
        });
        let currentProject = webui.getData('app-current-project');
        if (currentProject) {
            await queueProjectChange(() => loadProject({
                name: currentProject.display,
                path: currentProject.value
            }));
        }
        hideLoading();
    });
    let queueId = '';
    const syncQueueTimeout = 500;
    /** Pages that were removed, and where their work is done now, for a project last left on one. */
    const MOVED_PAGES = { '/docs': '/files', '/script-manager': '/files' };
    async function handlePagePath(pagePath, forceReload = false) {
        let navTo = pagePath === '/root' ? '/' : (MOVED_PAGES[pagePath] ?? pagePath);
        if (forceReload) {
            webui.navigateTo('_reloading');
            await webui.wait(50);
        } else if (location.pathname === navTo) {
            return;
        }
        webui.navigateTo(navTo);
    }
    async function queueAppDataChanges(changes, appData) {
        handleChanges(changes);
        handleUpdatedAppData(appData, changes);
    }
    async function handleChanges(changes) {
        switch (changes.property) {
            case 'page-path':
                // A project reload passes through this page on its way back, and it is never a page to reopen on.
                if (changes.newValue === '/_reloading') break;
                // A remote browser's page is its own, and it must not move the computer's.
                if (remote) break;
                let project = webui.getData('app-current-project');
                webui.projectData.currentPage = changes.newValue == '/root' ? '/' : changes.newValue;
                webui.proxy.syncProjectData();
                break;
            case 'app-current-project':
                if (changes.newValue && changes.newValue.value) {
                    // Until the new project loads, what waits for a loaded project waits for it, not the last one.
                    if (changes.newValue.value.replace(/\\/g, '/') !== cache.currentProjectPath) webui.proxy.projects.setLoaded(false);
                    cache.wantedProjectPath = changes.newValue.value.replace(/\\/g, '/');
                    await queueProjectChange(() => loadProject({
                        name: changes.newValue.display,
                        path: changes.newValue.value.replace(/\\/g, '/')
                    }));
                } else {
                    cache.wantedProjectPath = null;
                    await queueProjectChange(closeProject);
                }
                break;
        }

    }
    /** Project changes run one at a time, so a quick switch cannot interleave with the last. */
    let projectChanges = Promise.resolve();
    function queueProjectChange(change) {
        projectChanges = projectChanges.then(change, change);
        return projectChanges;
    }
    async function closeProject() {
        await webui.proxy.saveProjectData();
        cache.currentProjectPath = null;
        webui.proxy.projects.setLoaded(false);
        webui.projectData = { id: null, path: null, currentPage: '/', navigation: [], data: {} };
        webui.setData('app-nav-routes', []);
        await webui.proxy.closeProject();
        refreshPluginNav();
        // Only the global AI defaults and instructions apply now.
        document.dispatchEvent(new CustomEvent('app-ai-defaults-changed'));
        handlePagePath('/', true);
    }
    async function loadProject(project) {
        if (project && project.path) {
            project.path = project.path.replace(/\\/g, '/');
        }
        if (cache.currentProjectPath === project.path) return;
        cache.currentProjectPath = project.path;
        webui.proxy.projects.setLoaded(false);
        showLoading('Saving Project!');
        try {
            await webui.proxy.saveProjectData();
            hideLoading();
            showLoading('Loading Project!');
            webui.setData('app-nav-routes', []);
            let projectData = await webui.proxy.getProjectData(project);
            // Selecting a project that failed to load tries again.
            if (!projectData) cache.currentProjectPath = null;
            webui.projectData = projectData || { id: null, path: null, currentPage: '/', navigation: [], data: {} };
            syncedCopy.project = projectData ? copyOf(projectData) : null;
            if (webui.projectData && webui.projectData.path) {
                webui.projectData.path = webui.projectData.path.replace(/\\/g, '/');
            }
            // With another project asked for meanwhile, what waits for a loaded project waits for that one.
            const newest = cache.wantedProjectPath === undefined || cache.wantedProjectPath === project.path;
            webui.proxy.projects.setLoaded(newest && !!webui.projectData.id);
            // Plugins' settings belong to projects, so their pages and notifications change with the project.
            refreshPluginNav();
            webui.setData('app-nav-routes', webui.projectData.navigation);
            // The project's own default AI models now apply.
            document.dispatchEvent(new CustomEvent('app-ai-defaults-changed'));
            // A remote browser opens the route the frame restored the first time, and a project's home after that.
            let startPage = remote ? (remoteStartPage || '/') : (webui.projectData.currentPage || '/');
            remoteStartPage = null;
            setTimeout(() => {
                handlePagePath(startPage, true);
            }, 300);
        } catch (ex) {
            cache.currentProjectPath = null;
            // What waits for a loaded project runs for the one still open, rather than piling up, unless another project
            // was asked for meanwhile, whose own load runs it.
            const newest = cache.wantedProjectPath === undefined || cache.wantedProjectPath === project.path;
            webui.proxy.projects.setLoaded(newest && !!webui.projectData?.id);
            // Opening a project redraws the whole app, so why it failed goes in the app's alerts.
            appAlert(ex);
            handlePagePath('/', true);
        } finally {
            hideLoading();
        }
    }
    /** Signals that only tell this screen's components to draw again: nothing to keep, so never sent to Rust. */
    const signalKeys = ['app-terminal-refresh'];
    async function handleUpdatedAppData(appData, changes) {
        if (signalKeys.includes(changes?.property)) return;
        let myId = webui.uuid();
        let oldId = queueId;
        queueId = myId;
        // A cleared value, such as the current project after it is removed, is gone from appData, so copying what is
        // there would keep the old one, and the app would reopen it on its next start.
        const cleared = changes?.property;
        if (cleared && (cleared.startsWith('app-') || cleared.startsWith('session-')) && (appData[cleared] === undefined || appData[cleared] === null)) {
            delete webui.taskProxyData.data[cleared];
        }
        Object.keys(appData).forEach((key) => {
            if (signalKeys.includes(key)) return;
            if (
                key.startsWith("app-") ||
                key.startsWith("session-") ||
                ["page-path", "page-title", "page-subtitle"].includes(key)
            ) {
                webui.taskProxyData.data[key] = appData[key];
            }
        });
        if (oldId === '') {
            await syncAppData();
            setTimeout(() => {
                if (queueId === '' || queueId !== myId) return;
                queueId = '';
            }, syncQueueTimeout);
        } else {
            setTimeout(async () => {
                if (queueId !== '' && queueId !== myId) return;
                await syncAppData();
                if (queueId === '' || queueId !== myId) return;
                queueId = '';
            }, syncQueueTimeout);
        }
    }
    /**
     * A nav folder for each enabled plugin that the open project is set up for, with its pages. A project is set up
     * for a plugin by giving it settings, such as a sign-in, or, for a plugin with none, by turning it on there, so
     * no project's nav shows plugins it does not use. Setting one up is done in the Plugins drawer.
     */
    function pluginNav(plugins) {
        const escape = text => webui.escapeForHTML(`${text ?? ''}`);
        return (plugins || [])
            .filter(plugin => plugin.enabled && plugin.manifest)
            .map(plugin => {
                const manifest = plugin.manifest;
                const pages = (manifest.pages || []).filter(page => !page.hidden);
                const route = { name: escape(manifest.name), icon: manifest.icon || 'puzzle-piece', children: [] };
                if (plugin.configured === true) {
                    route.children = pages.map(page => ({
                        name: escape(page.name),
                        icon: page.icon || manifest.icon || 'puzzle-piece',
                        url: `/plugin/${manifest.id}/${page.id}`
                    }));
                }
                return route;
            })
            .filter(route => route.children.length);
    }
    async function refreshPluginNav() {
        const plugins = await webui.proxy.plugins.list(() => undefined);
        webui.setData('session-plugin-nav', pluginNav(plugins));
        // A plugin turned on, off, or set up changes which notifications there are.
        pluginAlerts.refresh();
        return plugins;
    }
    /**
     * Plugins' notifications, in the Alerts panel the bell opens. They are asked for every two minutes. New ones
     * pop up, except those found when the app starts, which only join the list. One the plugin stops listing, as
     * when it was read in Jira, is removed, and closing one tells the plugin to mark it read.
     */
    const pluginAlerts = {
        /** Each shown notification's alert, by `<plugin id>:<notification id>`. */
        shown: new Map(),
        timer: null,
        started: false,
        refreshing: null,
        queued: null,
        intervalMs: 2 * 60 * 1000,
        start() {
            if (this.timer) return;
            this.timer = setInterval(() => this.refresh(), this.intervalMs);
            this.refresh();
        },
        refresh() {
            // One refresh at a time, so a notification is never shown twice. One asked for while another is under
            // way runs after it, since that one may have read the notifications before they changed.
            if (this.refreshing) {
                const next = () => { this.queued = null; return this.refresh(); };
                this.queued ??= this.refreshing.then(next, next);
                return this.queued;
            }
            this.refreshing = this._refresh().finally(() => { this.refreshing = null; });
            return this.refreshing;
        },
        async _refresh() {
            if (!webui.proxy?.plugins) return;
            const lists = await webui.proxy.plugins.notifications();
            if (!Array.isArray(lists)) return;
            // The Alerts panel loads with the page, which can be after the first check when the app starts.
            for (let tries = 0; typeof webui.addAlert !== 'function' && tries < 100; tries++) {
                await new Promise(resolve => setTimeout(resolve, 100));
            }
            const popup = this.started;
            this.started = true;
            const listed = new Set(lists.map(list => list.id));
            for (const list of lists) {
                // A plugin that failed keeps what it showed, rather than clearing it until it works again.
                if (list.error || !Array.isArray(list.items)) {
                    if (list.error) console.warn(`${list.name} notifications`, list.error);
                    continue;
                }
                const current = new Set();
                for (const item of list.items) {
                    if (!item?.id) continue;
                    const key = `${list.id}:${item.id}`;
                    current.add(key);
                    if (this.shown.has(key)) continue;
                    const theme = ['info', 'success', 'warning', 'danger'].includes(item.theme) ? item.theme : 'info';
                    const alert = await webui.addAlert?.(notificationNode(list, item), theme, { popup });
                    // Web UI alerts from before webui.addAlert cannot say when one is closed, so none are shown.
                    if (!alert?.addEventListener) continue;
                    this.shown.set(key, alert);
                    alert.addEventListener('close', () => {
                        if (this.shown.get(key) !== alert) return;
                        this.shown.delete(key);
                        webui.proxy.plugins.notificationRead(list.id, item.id);
                    });
                }
                this.dismiss(key => key.startsWith(`${list.id}:`) && !current.has(key));
            }
            // A plugin turned off, or removed.
            this.dismiss(key => !listed.has(key.slice(0, key.indexOf(':'))));
        },
        dismiss(gone) {
            for (const [key, alert] of [...this.shown]) {
                if (!gone(key)) continue;
                this.shown.delete(key);
                // Another notification may share this alert, when both read the same.
                if (![...this.shown.values()].includes(alert)) alert.dismiss?.();
            }
        },
    };
    /** A notification as an alert's content: its title, when, and text, with its issues as links to their pages. */
    function notificationNode(list, item) {
        const box = document.createElement('div');
        box.className = 'plugin-notification';
        box.dataset.plugin = list.id;
        const head = document.createElement('div');
        const title = document.createElement('strong');
        appendLinked(title, `${item.title ?? ''}`, list.id, item.links);
        head.appendChild(title);
        const meta = document.createElement('small');
        meta.className = 'plugin-muted';
        meta.textContent = [list.name, item.time].filter(Boolean).join(' · ');
        box.append(head, meta);
        if (item.text) {
            const text = document.createElement('div');
            appendLinked(text, `${item.text}`, list.id, item.links);
            box.appendChild(text);
        }
        return box;
    }
    /** Adds text, with each place a link's text appears as a link to that plugin page. */
    function appendLinked(parent, text, pluginId, links) {
        const usable = (Array.isArray(links) ? links : []).filter(link => link?.text && link.page);
        let rest = text;
        while (rest) {
            let found = null;
            for (const link of usable) {
                const at = rest.indexOf(link.text);
                if (at !== -1 && (!found || at < found.at)) found = { at, link };
            }
            if (!found) {
                parent.append(rest);
                return;
            }
            if (found.at > 0) parent.append(rest.slice(0, found.at));
            const anchor = makeButton(document.createElement('a'), `Open ${found.link.text}`);
            anchor.className = 'plugin-link';
            anchor.textContent = found.link.text;
            anchor.addEventListener('click', ev => {
                ev.preventDefault();
                ev.stopPropagation();
                const query = new URLSearchParams();
                Object.entries(found.link.params || {}).forEach(([key, value]) => {
                    if (value !== undefined && value !== null && value !== '') query.set(key, typeof value === 'string' ? value : JSON.stringify(value));
                });
                const search = query.toString();
                document.querySelector('webui-drawer.shared.open')?.classList.remove('open');
                webui.navigateTo(`/plugin/${encodeURIComponent(pluginId)}/${encodeURIComponent(found.link.page)}${search ? `?${search}` : ''}`);
            });
            parent.appendChild(anchor);
            rest = rest.slice(found.at + found.link.text.length);
        }
    }
    async function syncAppData() {
        // Syncing happens on its own, so a failure goes in the app's alerts.
        if (webui.taskProxyData) await sendPatch('app', webui.taskProxyData, msg => appAlert(msg));
    }
    async function runWhenWebUIReady(action) {
        // Only waiting for the framework retries. Repeating the action would stack up its side effects.
        if (typeof webui === 'undefined' || typeof webui.dialog !== 'function') {
            setTimeout(() => runWhenWebUIReady(action), 10);
            return;
        }
        try {
            // The loading dialog is only there to look at, so the app still starts if it cannot open.
            try {
                await showLoading('Loading App!');
            } catch (ex) {
                console.warn('The loading dialog could not open', ex);
            }
            await action();
        } catch (ex) {
            console.error('Task Proxy failed to start', ex);
            // Starting up, nothing else is on screen yet.
            appAlert(`Task Proxy failed to start: ${ex}`);
        } finally {
            hideLoading();
        }
    }
}

/** The text between the parentheses of a script's param block, if it has one. */
function findParamBlock(script) {
    const start = script.match(/^\s*(?:(?:<#[\s\S]*?#>|#[^\n]*|\[[^\]\n]*\])\s*)*param\s*\(/i);
    if (!start) return null;
    let depth = 1;
    let quote = null;
    for (let i = start[0].length; i < script.length; ++i) {
        const c = script[i];
        if (quote) {
            if (c === quote) quote = null;
        } else if (c === '"' || c === "'") {
            quote = c;
        } else if (c === '#') {
            while (i < script.length && script[i] !== '\n') ++i;
        } else if (c === '(') {
            ++depth;
        } else if (c === ')' && --depth === 0) {
            return script.substring(start[0].length, i);
        }
    }
    return null;
}
/**
 * A script file's parameters, from its param block, as `[{ name, isSwitch }]`. Each parameter's name is the first
 * variable outside of its attributes and default value.
 */
function parseScriptParams(script) {
    const block = findParamBlock(script);
    if (block === null) return [];
    let params = [];
    let depth = 0;
    let quote = null;
    let hasName = false;
    let attributes = '';
    for (let i = 0; i < block.length; ++i) {
        const c = block[i];
        if (quote) {
            if (c === quote) quote = null;
        } else if (c === '"' || c === "'") {
            quote = c;
        } else if (c === '#') {
            while (i < block.length && block[i] !== '\n') ++i;
        } else if ('([{'.includes(c)) {
            ++depth;
            if (!hasName) attributes += c;
        } else if (')]}'.includes(c)) {
            --depth;
            if (!hasName) attributes += c;
        } else if (depth === 0 && c === ',') {
            hasName = false;
            attributes = '';
        } else if (depth === 0 && c === '$' && !hasName) {
            const name = block.substring(i + 1).match(/^[a-zA-Z0-9_]+/);
            if (name) {
                hasName = true;
                if (!params.find(p => p.name === name[0])) {
                    params.push({ name: name[0], isSwitch: /\[\s*switch\s*\]/i.test(attributes) });
                }
            }
        } else if (!hasName) {
            attributes += c;
        }
    }
    return params;
}
/**
 * A page script's parameters: the variables it sets, as `$name = 'default'`, which Rust fills from the page, project,
 * and global values (services/page_scripts.rs). App state is never filled, so it is left out.
 */
function pageScriptParams(script) {
    const names = [];
    for (const found of `${script || ''}`.matchAll(/\$([a-zA-Z_][a-zA-Z0-9_]*)\s*=(?!=)/g)) {
        const name = found[1];
        const snake = webui.toSnake(name, '-');
        if (/^(app|session|page)-/.test(snake)) continue;
        if (['null', 'true', 'false', '_'].includes(name.toLowerCase())) continue;
        if (!names.includes(name)) names.push(name);
    }
    return names.map(name => ({ name, isSwitch: false }));
}
/**
 * The Tools panel (wc/tools.js) that holds a tool element, such as app-terminals, when it is one of its tabs. A tool
 * asked to open shows its tab there, and Tools has it draw itself into the tab with `showTool(content, header, ready)`.
 */
function toolsPanelOf(tool) {
    return tool?.closest?.('app-tools') || null;
}
/**
 * Puts a tool's header and body where it is shown: a Tools tab's content, at once, or a drawer, which is closed
 * first when it shows something else, and opened once filled. `ready` runs once the body is in place.
 */
function showTool(target, header, body, ready) {
    if (!target) return;
    if (target.localName !== 'webui-drawer') {
        if (header) header.removeAttribute('slot');
        // A tool sizes its body to fill a drawer below its header. In a tab, the tab's content has the height and
        // scrolls, so the body takes its own height and leaves scrolling to it, which also gives a split pane that
        // fills what scrolls it a height that holds still.
        if (body?.style) {
            body.style.removeProperty('height');
            body.style.removeProperty('overflow-y');
        }
        target.replaceChildren(...[header, body].filter(Boolean));
        ready?.();
        return;
    }
    if (target.classList.contains('open')) {
        target.classList.remove('open');
        setTimeout(() => showTool(target, header, body, ready), 500);
        return;
    }
    target.replaceChildren(...[header, body].filter(Boolean));
    setTimeout(() => {
        target.classList.add('open');
        ready?.();
    }, 100);
}
/** Themes renamed so their names are Task Proxy's own, with the name each had before. */
const renamedThemes = { mocha: 'velvet', latte: 'meringue', 'rose-dawn': 'blush', owl: 'nightjar' };
/** Saved app data with a renamed theme, and the colors adjusted for it, following the rename. */
function renameThemes(saved) {
    if (!saved || typeof saved !== 'object') return;
    if (renamedThemes[saved['session-theme']]) saved['session-theme'] = renamedThemes[saved['session-theme']];
    const colors = saved['session-theme-colors'];
    if (!colors || typeof colors !== 'object') return;
    Object.entries(renamedThemes).forEach(([before, after]) => {
        if (!(before in colors)) return;
        colors[after] ??= colors[before];
        delete colors[before];
    });
}
/**
 * Says what an action did, or why it failed, in a webui-alert by what started it, such as the button pressed. The
 * alert goes after the row the button is in: its nearest ancestor marked data-action-row, or else its parent. One
 * alert is kept per row and reused, so pressing the button again replaces what it says. `text` is plain text.
 * When what started it is no longer in the page, such as a dialog that closed or a list drawn again, the message goes
 * to the app's alerts instead. It returns nothing, so it can be an error handler: a `.catch(err => actionNote(...))`
 * resolves to undefined, which callers read as failed.
 */
function actionNote(anchor, text, variant = 'info') {
    if (!anchor?.isConnected) {
        appAlert(text, variant);
        return;
    }
    const row = anchor.closest?.('[data-action-row]') || anchor.parentElement || anchor;
    // Buttons straight in the page each keep their own alert, rather than sharing the page's.
    const holder = row === document.body || row === document.documentElement ? anchor : row;
    let note = holder._actionNote;
    if (!note?.isConnected) {
        if (!text) return;
        // Styled here, since it can be inside a component whose own styles the app's CSS doesn't reach. In a row of
        // buttons it takes a line of its own.
        note = webui.create('webui-alert', { class: 'action-note', style: 'flex:0 1 auto;width:100%;box-sizing:border-box;margin-top:calc(0.5 * var(--padding, 8px));' });
        holder._actionNote = note;
        // Nothing can sit between a table's cells or rows, so in a table the alert goes at the end of the cell.
        const inTable = /^(TR|THEAD|TBODY|TFOOT|TABLE)$/.test(row.tagName);
        const cell = /^(TD|TH)$/.test(row.tagName) ? row : inTable ? anchor.closest('td, th') : null;
        if (cell) cell.append(note);
        // Anchored on the table's own rows, it goes after the table.
        else if (inTable) (anchor.closest('table') || row).after(note);
        // A row at the top of a shadow root, or the page itself, has the alert straight after the button instead.
        else holder.after(note);
    }
    setNote(note, text, variant);
}
/**
 * Shows plain text in the app's alerts, for a message with nothing on screen near what it is about, such as an action
 * whose dialog has closed, or something the app did on its own. The text is escaped, since it can hold anything, such
 * as file names from a repo in an error. It returns nothing, so it can be an error handler.
 */
function appAlert(text, variant) {
    if (text === undefined || text === null || text === '') return;
    webui.alert(webui.escapeForHTML(`${text}`), variant);
}
/**
 * Shows plain text in a webui-alert with a variant (success, info, warning, or danger), or hides it with no text. For
 * a component that draws itself again after an action, and keeps one alert to show what the action did. It returns
 * nothing, so it can be an error handler.
 */
function setNote(note, text, variant = 'info') {
    if (!note) return;
    if (!text) {
        note.removeAttribute('show');
        note.textContent = '';
        return;
    }
    note.setAttribute('variant', variant);
    note.textContent = `${text}`;
    note.setAttribute('show', 'true');
}
/** Clears what actionNote said by this button, as when it runs again. */
function clearActionNote(anchor) {
    if (anchor?.isConnected) actionNote(anchor, '');
}
/**
 * Options for a webui-select of files or folders, each shown by its name with its whole path as its tooltip, since a
 * path is cut off in the list. Names that two paths share add their folder. `fields` adds to each option, by path.
 */
function fileOptions(paths, fields = () => ({})) {
    const nameOf = path => path.split(/[\\/]/).filter(Boolean).pop() || path;
    const counts = new Map();
    paths.forEach(path => counts.set(nameOf(path), (counts.get(nameOf(path)) || 0) + 1));
    return paths.map(path => {
        const name = nameOf(path);
        const folder = path.substring(0, path.lastIndexOf(name)).replace(/[\\/]+$/, '');
        const display = counts.get(name) > 1 && folder ? `${name} (${folder})` : name;
        return { id: path, value: path, display, title: path, ...fields(path) };
    });
}
/**
 * Keeps a webui-split-panes as the user last left it, in app data under `key`: its ratio as `<key>-split`, and,
 * with a View toggle (a webui-toggle-icon), whether it shows one pane at a time as `<key>-single`.
 */
function rememberSplit(split, toggle, key) {
    const ratio = Number(webui.getData(`${key}-split`));
    if (ratio > 0 && ratio < 1) split.setAttribute('ratio', `${ratio}`);
    split.addEventListener('change', ev => {
        if (ev.target === split && typeof ev.detail?.ratio === 'number') webui.setData(`${key}-split`, ev.detail.ratio);
    });
    if (!toggle) return;
    const single = () => webui.getData(`${key}-single`) === true;
    split.toggleAttribute('single', single());
    customElements.whenDefined('webui-toggle-icon').then(() => {
        if (typeof toggle.setValue !== 'function') customElements.upgrade(toggle);
        toggle.setValue(single());
    });
    toggle.addEventListener('click', () => {
        // The toggle flips itself as it is clicked, so its new value is read once it has.
        setTimeout(() => {
            webui.setData(`${key}-single`, toggle.value === true);
            split.toggleAttribute('single', single());
        }, 0);
    });
}
/**
 * Text as a PowerShell single-quoted string, which nothing inside can end early or expand. PowerShell reads curly
 * single quotes as quotes too, so they are doubled as well.
 */
function quotePowerShell(text) {
    return `'${`${text ?? ''}`.replace(/['\u2018\u2019\u201A\u201B]/g, '$&$&')}'`;
}
/**
 * Lets keyboard and screen reader users use an element that responds to clicks: it is announced as a button,
 * Tab reaches it, and Enter or Space clicks it. Its title, or the label given here, names it.
 */
function makeButton(el, label) {
    if (!el.hasAttribute('role')) el.setAttribute('role', 'button');
    if (!el.hasAttribute('tabindex')) el.setAttribute('tabindex', '0');
    if (label) el.setAttribute('aria-label', label);
    if (el._isButton) return el;
    el._isButton = true;
    el.addEventListener('keydown', ev => {
        if (ev.target !== el || ev.altKey || ev.ctrlKey || ev.metaKey) return;
        if (ev.key === 'Enter' || ev.key === ' ') {
            ev.preventDefault();
            el.click();
        }
    });
    return el;
}
/** An <img> drawn as a PNG, for images the window already holds, such as data and blob addresses. */
async function pngOfImage(img) {
    if (!img.complete) await img.decode();
    const canvas = document.createElement('canvas');
    canvas.width = img.naturalWidth || img.width || 300;
    canvas.height = img.naturalHeight || img.height || 150;
    canvas.getContext('2d').drawImage(img, 0, 0, canvas.width, canvas.height);
    return new Promise((resolve, reject) => canvas.toBlob(png => png ? resolve(png) : reject(new Error('The image could not be read.')), 'image/png'));
}
/** An image Blob in a format Rust reads: PNG, JPEG, WebP, and GIF go as they are, and anything else as a PNG. */
/** An exported page's title and kind, as services/page_export.rs reads them. A header holds only ASCII. */
function exportHeaders(title, kind) {
    return { 'x-export-title': encodeURIComponent(`${title || ''}`), 'x-export-kind': `${kind}` };
}
async function imageForClipboard(blob) {
    if (/^image\/(png|jpeg|webp|gif)$/.test(blob.type)) return blob;
    const bitmap = await createImageBitmap(blob);
    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    canvas.getContext('2d').drawImage(bitmap, 0, 0);
    return new Promise((resolve, reject) => canvas.toBlob(png => png ? resolve(png) : reject(new Error('The image could not be read.')), 'image/png'));
}
/**
 * Right-clicking an image offers Copy image, which copies through Rust. The webview's own menu offers a Copy Image
 * that leaves nothing to paste on Wayland. Shift with the right click still opens the webview's menu.
 */
(() => {
    let menu;
    const close = () => { menu?.remove(); menu = undefined; };
    document.addEventListener('contextmenu', ev => {
        close();
        if (ev.shiftKey) return;
        const img = ev.composedPath().find(node => node instanceof HTMLImageElement);
        if (!img || !(img.currentSrc || img.src)) return;
        ev.preventDefault();
        menu = document.createElement('div');
        menu.className = 'app-image-menu';
        menu.setAttribute('role', 'menu');
        const copy = document.createElement('button');
        copy.type = 'button';
        copy.setAttribute('role', 'menuitem');
        copy.textContent = 'Copy image';
        copy.addEventListener('click', async () => {
            close();
            // The menu has closed, so this goes in the app's alerts.
            if (await webui.proxy.copyImage(img)) appAlert('Copied the image.', 'success');
        });
        menu.append(copy);
        menu.style.left = `${Math.min(ev.clientX, window.innerWidth - 160)}px`;
        menu.style.top = `${Math.min(ev.clientY, window.innerHeight - 50)}px`;
        document.body.append(menu);
        copy.focus();
    }, true);
    document.addEventListener('mousedown', ev => { if (menu && !ev.composedPath().includes(menu)) close(); }, true);
    document.addEventListener('keydown', ev => { if (ev.key === 'Escape') close(); }, true);
    window.addEventListener('blur', close);
    window.addEventListener('scroll', close, true);
})();
/**
 * Resolves once webui.proxy exists. Unlike webui.wait, it never gives up, since the app can take longer to start
 * than webui.wait allows on a slow connection, and code that ran on without the proxy would throw.
 */
function whenProxyReady() {
    return new Promise(resolve => {
        // The loader declares webui as a global, not a window property, so typeof is the safe check before it loads.
        const check = () => typeof webui !== 'undefined' && webui.proxy ? resolve(webui.proxy) : setTimeout(check, 50);
        check();
    });
}
/**
 * A project file's address on the file server, for a relative `src` written in the project file at `from` (a folder
 * relative to the project's root), or null when it isn't relative or leaves the project.
 */
function projectMediaUrl(src, from, base) {
    if (!src || /^([a-zA-Z][a-zA-Z0-9+.-]*:|[\/\\#{])/.test(src)) return null;
    const path = src.split(/[?#]/)[0];
    const parts = `${from || ''}`.split('/').filter(Boolean);
    for (const part of path.replace(/\\/g, '/').split('/')) {
        if (part === '' || part === '.') continue;
        if (part === '..') {
            if (!parts.length) return null;
            parts.pop();
        } else {
            try { parts.push(decodeURIComponent(part)); } catch { parts.push(part); }
        }
    }
    return parts.length ? `${base}/${encodeURIComponent(parts.join('/'))}` : null;
}

/** Video and audio, which are never text, so they go straight to the preview. */
const mediaFileName = /\.(mp4|m4v|mov|webm|mkv|avi|wmv|mpe?g|ogv|3gp|3g2|mp3|m4a|wav|flac|aac|ogg|oga|opus|weba|aiff?)$/i;
function isMediaFile(name) {
    return mediaFileName.test(`${name ?? ''}`);
}
/** Text files that show something when drawn, which the preview can show drawn or as written. */
function fileRenderKind(name, text) {
    if (/\.(md|markdown)$/i.test(name)) return 'markdown';
    if (/\.html?$/i.test(name)) return 'html';
    if (/\.svg$/i.test(name)) return 'svg';
    if (/\.webui$/i.test(name) && `${text ?? ''}`.startsWith('WEBUI-ICON-')) return 'icon';
    return '';
}
/**
 * A page for the sandboxed preview frame. The frame runs no scripts and the page allows none, so nothing in a
 * project's file can reach Task Proxy. Markdown and HTML are also sanitized, Web UI components show as their
 * content, and only images and videos inside the file or on websites load.
 */
function filePreviewDocument(kind, text) {
    const policy = "default-src 'none'; img-src data: https:; media-src https:; style-src 'unsafe-inline' https://cdn.myfi.ws; font-src data: https://cdn.myfi.ws";
    const style = `
        :root { color-scheme: light dark; font-family: system-ui, sans-serif; line-height: 1.5; }
        /* The page paints its own background to go with its text: left transparent, a dark scheme's light text
           showed on whatever was behind the frame, which was white. */
        html { background: Canvas; color: CanvasText; }
        body { margin: 0; padding: 1rem; overflow-wrap: anywhere; }
        img, svg, video { max-width: 100%; height: auto; }
        pre { overflow: auto; padding: 0.5rem; background: color-mix(in srgb, currentColor 8%, transparent); }
        code { font-family: ui-monospace, monospace; }
        table { border-collapse: collapse; }
        th, td { border: 1px solid color-mix(in srgb, currentColor 25%, transparent); padding: 0.25rem 0.5rem; }
        [class^="webui-"], webui-page-segment, webui-paper, webui-flex, webui-grid, webui-cards, webui-card, webui-tabs,
        webui-content, webui-alert, webui-quote, webui-code, webui-data { display: block; }
        webui-page-segment, webui-paper, webui-card, webui-alert { padding: 0.5rem 1rem; margin: 0.5rem 0;
            border: 1px solid color-mix(in srgb, currentColor 20%, transparent); border-radius: 6px; }
        webui-data { display: none; }
        .svg { display: grid; place-items: center; min-height: calc(100vh - 2rem);
            background: repeating-conic-gradient(#8882 0 25%, transparent 0 50%) 0 0 / 20px 20px; }`;
    let body;
    switch (kind) {
        case 'markdown':
            body = sanitizeProjectHtml(webui.parseMarkdown(`${text ?? ''}`));
            break;
        case 'html':
            body = sanitizeProjectHtml(`${text ?? ''}`);
            break;
        case 'svg': {
            // As an image, an SVG's scripts and links never run.
            const bytes = new TextEncoder().encode(`${text ?? ''}`);
            let binary = '';
            for (let at = 0; at < bytes.length; at += 0x8000) binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
            const data = btoa(binary);
            body = `<div class="svg"><img alt="" src="data:image/svg+xml;base64,${data}"></div>`;
            break;
        }
        default:
            body = '';
    }
    return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}"><style>${style}</style></head><body>${body}</body></html>`;
}
/**
 * Draws a Web UI icon file (`.webui`) in `container` at four sizes and three looks. Only the icon's paths are used,
 * set as attributes by the icon component, never as markup. `text` gives the file's text when each icon is drawn,
 * so one replaced in the meantime draws the newer file.
 */
function drawIconPreview(container, text) {
    const sizes = ['1.5rem', '3rem', '6rem', '10rem'];
    // An icon name would load another icon over this one, so the looks are themes alone.
    const looks = ['', 'primary', 'success'];
    const rows = looks.map(look => {
        const row = document.createElement('div');
        row.className = 'icon-row';
        sizes.forEach(size => {
            const icon = webui.create('webui-icon', look ? { theme: look } : {});
            icon.style.fontSize = size;
            const draw = () => icon.setIconDefinition?.(text());
            customElements.whenDefined('webui-icon').then(() => setTimeout(draw, 50));
            row.appendChild(icon);
        });
        return row;
    });
    container.replaceChildren(...rows);
}
/**
 * Clean HTML built from project files before it reaches the DOM. Those files come from
 * repositories, and scripts running in this window could reach every app command.
 *
 * With `mediaBase` (the file server's address) and `mediaFrom` (the folder of the file the HTML came from), images,
 * video and audio given a relative address load that project file, as they would beside the file in the repo.
 */
function sanitizeProjectHtml(dirty, { mediaBase, mediaFrom } = {}) {
    if (typeof dirty !== 'string') return '';
    // Tags whose content is parsed differently than it reads, which lets markup that looked like text become
    // markup once the result is parsed again, are dropped with the rest.
    const blockedTags = new Set(['script', 'iframe', 'object', 'embed', 'base', 'head', 'link', 'meta', 'applet', 'frame', 'frameset', 'style', 'animate', 'animatetransform', 'animatemotion', 'set', 'noscript', 'noembed', 'noframes', 'xmp', 'plaintext', 'listing', 'form', 'portal']);
    const urlAttributes = new Set(['href', 'xlink:href', 'src', 'action', 'formaction', 'data', 'poster', 'background']);
    const unsafeUrl = /^(javascript|vbscript|data:text\/html)/;
    const mediaTags = new Set(['img', 'video', 'audio', 'source']);
    // Web UI writes data-* attributes into the app's data. A project's content may set its own values, never the
    // app's own state (app-*, session-*) such as which projects are trusted, nor the page shown.
    const appKey = /(^|[\s|:,;])(app|session)-|(^|[\s|:,;])page-path\b/i;
    const writesData = new Set(['data-bind', 'data-trigger', 'data-default', 'data-state', 'data-subscribe', 'data-toggleclass', 'data-setattr', 'data-toggleattr']);
    const clean = (node) => {
        Array.from(node.childNodes).forEach(child => {
            if (child.nodeType === Node.COMMENT_NODE) {
                child.remove();
                return;
            }
            if (child.nodeType !== Node.ELEMENT_NODE) return;
            if (blockedTags.has(child.localName.toLowerCase())) {
                child.remove();
                return;
            }
            Array.from(child.attributes).forEach(attr => {
                const name = attr.name.toLowerCase();
                const value = attr.value.replace(/[\s\x00-\x1f]+/g, '').toLowerCase();
                const appData = /^data-(app|session)-/.test(name) || name === 'data-page-path' || (writesData.has(name) && appKey.test(attr.value));
                if (name.startsWith('on') || name === 'srcdoc' || appData || (urlAttributes.has(name) && unsafeUrl.test(value))) {
                    child.removeAttribute(attr.name);
                }
            });
            if (mediaBase && mediaTags.has(child.localName.toLowerCase())) {
                ['src', 'poster'].forEach(name => {
                    const url = projectMediaUrl(child.getAttribute(name), mediaFrom, mediaBase);
                    if (url) child.setAttribute(name, url);
                });
            }
            // Template content is not part of childNodes, and components stamp it out later.
            if (child.content) clean(child.content);
            clean(child);
        });
    };
    // What is cleaned is parsed again where it is used, and markup can change meaning on a second parse. Cleaning
    // until the result stays the same means what is used is what was checked.
    let html = dirty.replace(/\0/g, '');
    for (let pass = 0; pass < 4; pass++) {
        const doc = new DOMParser().parseFromString(html, 'text/html');
        clean(doc.body);
        const next = doc.body.innerHTML;
        if (next === html) return next;
        html = next;
    }
    return '';
}
/**
 * Project text, such as a page, with the app's own values left out of its {PLACEHOLDERS}: a page may show its
 * project's and the global variables, but never app state such as which projects are trusted, which a page could
 * send away in an image's address.
 */
function withoutAppTokens(text) {
    return `${text ?? ''}`.replace(/\{((?:APP|SESSION)_[A-Z0-9_]*|PAGE_PATH)\}/g, '&#123;$1&#125;');
}

