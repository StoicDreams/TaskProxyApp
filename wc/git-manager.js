"use strict"
{
    const autoFetchInterval = 60000;
    /** Stored with the project's data, since only fields known to the backend are saved. */
    function getIgnoredFiles() {
        webui.projectData.data._gitIgnoreFiles ??= [];
        return webui.projectData.data._gitIgnoreFiles;
    }
    /** Unsent commit messages by repo, kept with the project's local data so switching projects keeps each one. */
    function getCommitMessages() {
        webui.projectData.data._gitCommitMessages ??= {};
        return webui.projectData.data._gitCommitMessages;
    }
    /**
     * The script each repo runs before a commit, and the values chosen for each script's parameters.
     * Kept with the project's local data, so they last across pages, projects, and restarts.
     */
    function getBeforeCommit() {
        const settings = webui.projectData.data._gitBeforeCommit ??= {};
        settings.scripts ??= {};
        settings.values ??= {};
        return settings;
    }
    const beforeCommitTerminal = 'Before Commit';
    /** The open project, kept so work that outlasts a project switch can tell it is no longer open. */
    function currentOrigin() {
        const path = webui.projectData?.path;
        const name = webui.getData('app-current-project')?.display || `${path ?? ''}`.split('/').filter(Boolean).pop() || 'Project';
        return { path, name, id: webui.projectData?.id, data: webui.projectData };
    }
    function isElsewhere(origin) {
        return webui.projectData?.path !== origin.path;
    }
    const isOn = toggle => toggle.value === true || toggle.value === 'true';
    /** The Git Controllers on the page, so a commit that outlasts one reports to whichever shows its repo. */
    const liveManagers = new Set();
    /**
     * The commits Rust runs (`services/commit_queue.rs`): those waiting or running, the running ones first and then
     * the queue in order, and the last few that ended, the latest first. Kept current by `commit-jobs-changed`,
     * whichever screen made them. Each has `origin`, the project it was made in, as the code below reads it.
     */
    let commitJobs = { rev: -1, active: [], finished: [] };
    /** The project data each commit made here was written in, so its sent message can be cleared from it. */
    const originData = new Map();
    let listeningForJobs = false;
    function withOrigin(job) {
        const data = originData.get(job.id) ?? (job.projectPath === webui.projectData?.path ? webui.projectData : null);
        return { ...job, origin: { path: job.projectPath, name: job.projectName, id: job.projectId, data } };
    }
    /** Listens for commit jobs, and loads those Rust already has, such as after the window reloads. */
    function listenForJobs() {
        if (listeningForJobs || !webui.proxy?.git?.onCommitJobs) return;
        listeningForJobs = true;
        webui.proxy.git.onCommitJobs(event => setJobs(event.payload));
        Promise.resolve(webui.proxy.git.commitJobs()).then(jobs => setJobs(jobs, true)).catch(() => { });
    }
    /** Takes in the latest jobs, and reports each change to a job since the last. Older updates are ignored. */
    function setJobs(payload, initial) {
        if (!payload || payload.rev < commitJobs.rev) return;
        const before = new Map(commitJobs.active.map(job => [job.id, job]));
        const ended = new Set(commitJobs.finished.map(job => job.id));
        commitJobs = { rev: payload.rev, active: (payload.active || []).map(withOrigin), finished: (payload.finished || []).map(withOrigin) };
        if (!initial) {
            commitJobs.active.forEach(job => jobProgressed(before.get(job.id), job));
            commitJobs.finished.filter(job => !ended.has(job.id)).forEach(job => jobEnded(before.get(job.id), job));
        }
        showJobs();
    }
    const jobFor = (path, repo) => commitJobs.active.find(job => job.projectPath === path && job.repo === repo);
    /** Shows what a job is doing as it goes: its script in the Terminals panel, and its notes. */
    function jobProgressed(last, job) {
        if (job.note && job.note.text !== last?.note?.text) report(job, job.note.text, job.note.theme);
        if (job.state === 'script' && last?.state !== 'script') showJobScript(job);
        if (job.state === 'committing' && last?.state === 'script') {
            // The script can change files, such as minified copies and version numbers, so show what it changed.
            const view = viewFor(job);
            if (view) {
                document.querySelector('webui-drawer.shared')?.classList.remove('open');
                view.loadRepoChanges(new Set(job.excluded));
            }
        }
    }
    /** Opens the Terminals panel on a commit's script, when the Git Controller shows its repo. */
    async function showJobScript(job) {
        if (!viewFor(job)) return;
        const helpers = webui.proxy.terminalHelpers;
        const state = helpers.getState(helpers.otherProject(job.projectId));
        state.activeId = beforeCommitTerminal;
        // Opened once the script runs, so the panel lists it.
        for (let waited = 0; waited < 3000 && state.terminals[beforeCommitTerminal]?.status !== 'Running'; waited += 50) {
            await webui.wait(50);
        }
        if (viewFor(job) && jobFor(job.projectPath, job.repo)?.state === 'script') {
            document.querySelector('app-terminals')?.openDrawer({ run: true });
        }
    }
    /** Says how a job ended, and clears its sent message once it committed. */
    function jobEnded(last, job) {
        originData.delete(job.id);
        // The screen that cancelled a queued commit says so itself.
        if (job.outcome?.state === 'Cancelled') return;
        if (job.outcome) report(job, job.outcome.text, job.outcome.theme);
        if (job.committed) {
            document.dispatchEvent(new CustomEvent('app-git-changes'));
            forgetMessage(job);
            viewFor(job)?.loadRepoChanges();
        } else if (last?.state === 'script') {
            viewFor(job)?.loadRepoChanges(new Set(job.excluded));
        }
    }
    /**
     * Takes a queued commit out of the queue, or stops the script a running one waits on. Resolves to whether it did
     * either, false when the commit had already gone past both, or undefined when it couldn't ask, after `problem`
     * says why by the button pressed.
     */
    function cancelJob(job, problem) {
        return webui.proxy.git.commitCancel(job.id).catch(err => {
            problem(err);
            return undefined;
        });
    }
    const ALREADY_FINISHED = 'That commit had already finished, so there was nothing to cancel.';
    /** When Rust found nothing to stop: the commit was being made, past its script, or had just ended. */
    const PAST_CANCELLING = 'That commit was already being made or had finished, so there was nothing to cancel.';
    function showJobs() {
        liveManagers.forEach(t => {
            t.showCommitState();
            t.showQueue();
        });
    }
    /** The Git Controller showing the commit's repo, if one is. */
    function viewFor(job) {
        if (isElsewhere(job.origin)) return null;
        for (const t of liveManagers) {
            if (t.isConnected && t._repos.value === job.repo) return t;
        }
        return null;
    }
    /** Shows a message in the Git Controller showing the commit's repo, or else as an app alert naming the project. */
    function report(job, message, type) {
        const view = viewFor(job);
        if (view) {
            view.setAlert(message, type);
        } else if (type !== 'info') {
            appAlert(`${job.origin.name}: ${message}`, type);
        }
    }
    /** Clears the sent message from the project it was written in, unless another has been typed since. */
    function forgetMessage(job) {
        const view = viewFor(job);
        if (view) {
            if (view._message.value.trim() === job.message) view.clearMessage();
            return;
        }
        const elsewhere = isElsewhere(job.origin);
        const messages = (elsewhere ? job.origin.data : webui.projectData)?.data?._gitCommitMessages;
        if (!messages || `${messages[job.repo] ?? ''}`.trim() !== job.message) return;
        delete messages[job.repo];
        if (elsewhere) {
            webui.proxy.saveProjectData(undefined, job.origin.data);
        } else {
            webui.proxy.syncProjectData();
        }
    }
    /**
     * Splits PowerShell text into the parts outside strings and comments, so brackets and commas
     * inside them are not mistaken for code. Each part is [text, isCode].
     */
    function scanPowerShell(text) {
        const parts = [];
        let code = '';
        let i = 0;
        const flush = () => { if (code) parts.push([code, true]); code = ''; };
        while (i < text.length) {
            const c = text[i];
            if (c === '<' && text[i + 1] === '#') {
                const end = text.indexOf('#>', i + 2);
                const stop = end === -1 ? text.length : end + 2;
                flush(); parts.push([text.substring(i, stop), false]); i = stop;
            } else if (c === '#') {
                const end = text.indexOf('\n', i);
                const stop = end === -1 ? text.length : end;
                flush(); parts.push([text.substring(i, stop), false]); i = stop;
            } else if (c === "'" || c === '"' || '‘’‚‛“”„'.includes(c)) {
                const single = c === "'" || '‘’‚‛'.includes(c);
                let j = i + 1;
                while (j < text.length) {
                    const d = text[j];
                    if (!single && d === '`') { j += 2; continue; }
                    if (single ? (d === "'" || '‘’‚‛'.includes(d)) : (d === '"' || '“”„'.includes(d))) {
                        // A doubled quote is an escaped quote.
                        if (text[j + 1] === d) { j += 2; continue; }
                        break;
                    }
                    j++;
                }
                // Strings count as code, with their text kept, so defaults can be read.
                code += text.substring(i, Math.min(j + 1, text.length));
                i = j + 1;
            } else {
                code += c; i++;
            }
        }
        flush();
        return parts;
    }
    /** The text inside the script's own param( ... ), not one belonging to a function in the script. */
    function findParamBlock(text) {
        const code = scanPowerShell(text).map(([part, isCode]) => isCode ? part : ' '.repeat(part.length)).join('');
        let depth = 0;
        for (let i = 0; i < code.length; i++) {
            const c = code[i];
            if (c === '{') depth++;
            else if (c === '}') depth--;
            else if (depth === 0 && /[pP]/.test(c) && /^param\s*\(/i.test(code.substring(i, i + 40)) && !/[\w$-]/.test(code[i - 1] || ' ')) {
                const open = code.indexOf('(', i);
                let parens = 0;
                for (let j = open; j < code.length; j++) {
                    if (code[j] === '(') parens++;
                    else if (code[j] === ')' && --parens === 0) return code.substring(open + 1, j);
                }
                return null;
            }
        }
        return null;
    }
    /** Splits on commas that are not inside brackets. */
    function splitTopLevel(text) {
        const pieces = [];
        let depth = 0, start = 0;
        for (let i = 0; i < text.length; i++) {
            const c = text[i];
            if ('([{'.includes(c)) depth++;
            else if (')]}'.includes(c)) depth--;
            else if (c === ',' && depth === 0) { pieces.push(text.substring(start, i)); start = i + 1; }
        }
        pieces.push(text.substring(start));
        return pieces.map(piece => piece.trim()).filter(Boolean);
    }
    /** Reads a literal default value, such as 'text', 5, or $true. Anything else is shown as written. */
    function readDefault(text) {
        if (text === undefined) return undefined;
        const value = text.trim();
        if (/^\$true$/i.test(value)) return true;
        if (/^\$false$/i.test(value)) return false;
        const single = value.match(/^['‘’‚‛]([\s\S]*)['‘’‚‛]$/);
        if (single) return single[1].replace(/(['‘’‚‛])\1/g, '$1');
        const double = value.match(/^["“”„]([\s\S]*)["“”„]$/);
        if (double) return double[1];
        return value;
    }
    /** Descriptions from the script's comment-based help, by lower case parameter name. */
    function readParameterHelp(text) {
        const help = {};
        const pattern = /^\s*\.PARAMETER\s+(\w+)\s*\n([\s\S]*?)(?=^\s*\.[A-Z]+\b|#>|$(?![\s\S]))/gim;
        let match;
        while ((match = pattern.exec(text)) !== null) {
            help[match[1].toLowerCase()] = match[2].replace(/\s+/g, ' ').trim();
        }
        return help;
    }
    /**
     * The parameters a script takes, read from its param block: name, kind (switch, bool, choice, number,
     * list, or text), choices, default, whether it is mandatory, and its help.
     */
    function readScriptParameters(text) {
        const block = findParamBlock(text || '');
        if (block === null) return [];
        const help = readParameterHelp(text);
        return splitTopLevel(block).map(piece => {
            const nameMatch = piece.match(/\$([\w]+)/g);
            if (!nameMatch) return null;
            // The name is the variable that is not inside an attribute.
            let rest = piece;
            const attributes = [];
            for (;;) {
                const trimmed = rest.trimStart();
                if (!trimmed.startsWith('[')) break;
                let depth = 0, end = -1;
                for (let i = 0; i < trimmed.length; i++) {
                    if (trimmed[i] === '[' || trimmed[i] === '(') depth++;
                    else if ((trimmed[i] === ']' || trimmed[i] === ')') && --depth === 0) { end = i; break; }
                }
                if (end === -1) break;
                attributes.push(trimmed.substring(1, end).trim());
                rest = trimmed.substring(end + 1);
            }
            const match = rest.match(/^\s*\$([\w]+)\s*(?:=\s*([\s\S]*))?$/);
            if (!match) return null;
            const name = match[1];
            const typeName = (attributes.filter(attr => !attr.includes('(')).pop() || '').toLowerCase().replace(/^system\./, '');
            const parameterAttr = attributes.find(attr => /^parameter\s*\(/i.test(attr)) || '';
            const mandatory = /\bmandatory\b(?!\s*=\s*\$false)/i.test(parameterAttr);
            const setAttr = attributes.find(attr => /^validateset\s*\(/i.test(attr));
            const choices = setAttr
                ? splitTopLevel(setAttr.substring(setAttr.indexOf('(') + 1, setAttr.lastIndexOf(')'))).map(readDefault).filter(choice => typeof choice === 'string')
                : null;
            let kind = 'text';
            if (/^switch(parameter)?$|^management\.automation\.switchparameter$/.test(typeName)) kind = 'switch';
            else if (/^bool(ean)?$/.test(typeName)) kind = 'bool';
            else if (choices && choices.length) kind = 'choice';
            else if (typeName.endsWith('[]')) kind = 'list';
            else if (/^(u?int(16|32|64)?|long|byte|sbyte|short|double|single|float|decimal)$/.test(typeName)) kind = 'number';
            return { name, kind, choices, defaultValue: readDefault(match[2]), mandatory, help: help[name.toLowerCase()] || '' };
        }).filter(Boolean);
    }
    /**
     * PowerShell that runs the script with the chosen values, and turns any error it hits into a failing
     * exit code: a thrown error, an error it writes, or a command that fails.
     */
    function buildBeforeCommitScript(scriptPath, parameters, values) {
        const args = [];
        parameters.forEach(param => {
            const value = values[param.name];
            switch (param.kind) {
                case 'switch':
                    if (value === true) args.push(`-${param.name}`);
                    else if (param.defaultValue === true) args.push(`-${param.name}:$false`);
                    break;
                case 'bool':
                    args.push(`-${param.name}:$${value === true ? 'true' : 'false'}`);
                    break;
                case 'list': {
                    const items = String(value ?? '').split(',').map(item => item.trim()).filter(Boolean);
                    if (items.length) args.push(`-${param.name} @(${items.map(quotePowerShell).join(', ')})`);
                    break;
                }
                case 'number':
                    if (`${value ?? ''}`.trim() === '') break;
                    args.push(`-${param.name} ${/^-?\d+(\.\d+)?$/.test(`${value}`.trim()) ? `${value}`.trim() : quotePowerShell(value)}`);
                    break;
                default:
                    if (`${value ?? ''}` === '') break;
                    args.push(`-${param.name} ${quotePowerShell(value)}`);
            }
        });
        return [
            `$ErrorActionPreference = 'Stop'`,
            `$PSNativeCommandUseErrorActionPreference = $true`,
            `$global:LASTEXITCODE = 0`,
            `& ${quotePowerShell(`./${scriptPath}`)}${args.length ? ' ' + args.join(' ') : ''}`,
            `if ($LASTEXITCODE) { exit $LASTEXITCODE }`,
            '',
        ].join('\n');
    }
    /** The value a parameter starts with: what was chosen before, or else the script's default. */
    function startingValue(param, saved) {
        if (saved && Object.hasOwn(saved, param.name)) return saved[param.name];
        if (param.kind === 'switch' || param.kind === 'bool') return param.defaultValue === true;
        if (param.kind === 'choice') return param.choices.includes(param.defaultValue) ? param.defaultValue : param.choices[0];
        return '';
    }
    const messageSyncDelay = 500;
    /**
     * Commit messages AI wrote for a project that wasn't open when they came, by `path|repo`, saved once it is. Kept
     * in app data, so a restart meanwhile doesn't lose them.
     */
    const PENDING_DRAFTS = 'app-ai-pending-commit-messages';
    const unsavedDrafts = {
        all: () => webui.getData(PENDING_DRAFTS) || {},
        set(key, entry) {
            webui.setData(PENDING_DRAFTS, { ...unsavedDrafts.all(), [key]: entry });
        },
        delete(key) {
            const all = { ...unsavedDrafts.all() };
            if (!(key in all)) return;
            delete all[key];
            webui.setData(PENDING_DRAFTS, Object.keys(all).length ? all : undefined);
        },
        values: () => Object.values(unsavedDrafts.all()),
    };
    const CHANGED_WHILE_WRITING = 'The commit message changed while AI was writing, so the draft wasn\'t used, to keep your changes. Write with AI again to replace it.';
    /** Stops saving drafts as projects load, while it is waiting to. */
    let stopWaitingForDrafts = null;
    /**
     * Puts a commit message AI wrote in the repo it was written for: in its box when a Git Controller shows that
     * repo, and saved with the project, at once when it is open or else once it is opened again. `before` is the
     * message when AI was asked: one changed since is kept, and the draft is not used. Returns false then, 'deferred'
     * when it will be put in once its project is open, and true when it was put in.
     */
    function keepDraft(path, repo, draft, before) {
        // While another project loads, projectData is still the one before, which can no longer be saved.
        if (!webui.proxy.projects.isLoaded || webui.projectData?.path !== path || !webui.projectData?.data) {
            unsavedDrafts.set(`${path}|${repo}`, { path, repo, draft, before });
            stopWaitingForDrafts ??= webui.proxy.projects.onLoaded?.(saveUnsavedDrafts) ?? null;
            return 'deferred';
        }
        unsavedDrafts.delete(`${path}|${repo}`);
        draftsNotUsed.delete(`${path}|${repo}`);
        if ((getCommitMessages()[repo] || '') !== before) return false;
        getCommitMessages()[repo] = draft;
        webui.proxy.syncProjectData();
        liveManagers.forEach(view => {
            if (view._messagePath === path && view._messageRepo === repo && view._message) {
                view._message.value = draft;
                view.refreshActions();
            }
        });
        return true;
    }
    /** The Git Controller on screen showing a project's repo, if one is. */
    function viewShowing(path, repo) {
        for (const view of liveManagers) {
            if (view.isConnected && view._messagePath === path && view._messageRepo === repo) return view;
        }
        return null;
    }
    /**
     * Drafts not used because the message changed, by `path|repo`, said by each Git Controller that shows that repo
     * until its message is edited or AI writes it again. The page can be drawn again as a project opens, which
     * replaces the Git Controller that said it first.
     */
    const draftsNotUsed = new Set();
    /** `atLoad`: saved as this code loads, when a Git Controller may still be drawn to say what happened. */
    function saveUnsavedDrafts({ atLoad = false } = {}) {
        unsavedDrafts.values().forEach(({ path, repo, draft, before }) => {
            if (webui.projectData?.path !== path || keepDraft(path, repo, draft, before)) return;
            // Said by the Git Controller showing that repo, or else in the app's alerts, since the button it was asked
            // from may be gone. As this code loads, it is left for the Git Controller to say when it shows that repo.
            const view = viewShowing(path, repo);
            if (view || atLoad) {
                draftsNotUsed.add(`${path}|${repo}`);
                view?.setAlert(CHANGED_WHILE_WRITING, 'warning');
            } else {
                appAlert(CHANGED_WHILE_WRITING, 'warning');
            }
        });
        waitForDrafts();
    }
    /**
     * Saves drafts as their projects open, whatever page they open on, while any are waiting, including those kept from
     * before a restart.
     */
    function waitForDrafts() {
        if (unsavedDrafts.values().length) {
            stopWaitingForDrafts ??= webui.proxy?.projects?.onLoaded?.(saveUnsavedDrafts) ?? null;
        } else if (stopWaitingForDrafts) {
            stopWaitingForDrafts();
            stopWaitingForDrafts = null;
        }
    }
    waitForDrafts();
    // This code can load after a project opened, as it does at startup when drafts are waiting, and onLoaded only
    // hears the projects opened after it.
    if (unsavedDrafts.values().length && webui.proxy?.projects?.isLoaded) saveUnsavedDrafts({ atLoad: true });
    const minPanesHeight = 360;
    /** The server a token is for, saved beside it in the same scope (services/git_controller.rs). */
    const PAT_HOST_KEY = 'git_pat_host';
    /** A server name as typed, without an address's scheme, path, or a trailing dot, in lower case. */
    function patHost(text) {
        return `${text ?? ''}`.trim().toLowerCase().replace(/^[a-z]+:\/\//, '').split(/[/?#]/)[0].replace(/\.$/, '');
    }
    const includeStates = { include: '1', exclude: '0', ignore: '2' };
    const includeTitle = 'Include: commit this file. Exclude: leave it out of this commit. Ignore: always leave it out.';
    const changeClasses = { Modify: 'modify', Add: 'add', Delete: 'delete', Conflict: 'conflict' };
    /**
     * Opens a file of the project in Files (wc/file-explorer.js), with the folders holding it open, by leaving it as
     * the file shown in the explorer's state.
     */
    function openInFiles(path) {
        if (!path || !webui.projectData?.data) return;
        const state = webui.projectData.data._explorer ??= { open: [], active: '', expanded: [] };
        if (!state.open.includes(path)) state.open.push(path);
        state.active = path;
        const parts = path.split('/');
        for (let at = 1; at < parts.length; at++) {
            const dir = parts.slice(0, at).join('/');
            if (!state.expanded.includes(dir)) state.expanded.push(dir);
        }
        webui.proxy.syncProjectData();
        webui.navigateTo('/files');
    }
    /** Shown as written or drawn, kept while switching files. */
    let renderMode = 'raw';
    /**
     * Waits for a Web UI element's definition. Elements in a template that has not joined the page yet
     * do not upgrade when the definition arrives, so upgrade them directly.
     */
    async function whenReady(el) {
        await customElements.whenDefined(el.localName);
        if (!customElements.get(el.localName) || el instanceof customElements.get(el.localName)) return el;
        customElements.upgrade(el);
        return el;
    }
    /** The element that scrolls the page, which the commit panes are sized to fit. */
    function findScroller(el) {
        let node = el.assignedSlot || el.parentElement || el.getRootNode().host;
        while (node && node !== document.documentElement) {
            const overflow = getComputedStyle(node).overflowY;
            if (overflow === 'auto' || overflow === 'scroll') return node;
            node = node.assignedSlot || node.parentElement || node.getRootNode().host;
        }
        return null;
    }
    /** The margins, borders, and padding below `el` up to the bottom of `container`, which it is inside. */
    function spaceBelow(el, container) {
        let space = 0;
        let node = el;
        while (node && node !== container) {
            const style = getComputedStyle(node);
            space += parseFloat(style.marginBottom) || 0;
            if (node !== el) space += (parseFloat(style.paddingBottom) || 0) + (parseFloat(style.borderBottomWidth) || 0);
            node = node.assignedSlot || node.parentElement || node.getRootNode().host;
        }
        if (node === container) {
            const style = getComputedStyle(container);
            space += (parseFloat(style.paddingBottom) || 0) + (parseFloat(style.borderBottomWidth) || 0);
        }
        return Math.ceil(space);
    }
    /** Parses one `git status` style line from the backend into what the file list shows. */
    function parseChange(line, repo) {
        let status = line.substring(0, 2);
        let fileName = line.substring(3).trim();
        if (status.includes('R') && fileName.includes(' -> ')) {
            fileName = fileName.split(' -> ')[1];
        }
        let change = 'Modify';
        if (status.includes('C')) {
            change = 'Conflict';
        } else if (status === '??' || status.includes('A')) {
            change = 'Add';
        } else if (status.includes('D')) {
            change = 'Delete';
        }
        const trimmed = fileName.endsWith('/') ? fileName.slice(0, -1) : fileName;
        const slash = trimmed.lastIndexOf('/');
        const name = trimmed.substring(slash + 1) + (fileName.endsWith('/') ? '/' : '');
        const folder = slash === -1 ? '' : trimmed.substring(0, slash);
        return {
            repo,
            change,
            fileName,
            name,
            folder,
            display: `<span class="change-type">${change}</span> <strong>${webui.escapeForHTML(name)}</strong>${folder ? ` <span class="folder">${webui.escapeForHTML(folder)}</span>` : ''}`,
            isIncluded: true,
            state: includeStates.include,
        };
    }
    /** A theme color as text on the page is hard to read, so status text shows on the color, in its paired text color. */
    function badge(theme, html) {
        return `<span class="badge" style="background: var(--color-${theme}); color: var(--color-${theme}-offset);">${html}</span>`;
    }
    /** A warning in a dialog, shown on the danger color so it is easy to read. */
    function dangerNote(html, bold) {
        return `<p style="background: var(--color-danger); color: var(--color-danger-offset); padding: 0.25em 0.5em; border-radius: var(--corners);${bold ? ' font-weight: bold;' : ''}">${html}</p>`;
    }
    /** A file's size now, and how much it grew or shrank since the last commit, when the backend gave them. */
    function sizeHtml({ size, savedSize }) {
        const known = value => typeof value === 'number' && Number.isFinite(value);
        if (!known(size) && !known(savedSize)) return '';
        const shown = known(size) ? ` <span class="size" title="Size now">${webui.formatBytes(size, 1)}</span>` : '';
        const change = (known(size) ? size : 0) - (known(savedSize) ? savedSize : 0);
        const sign = change > 0 ? '+' : change < 0 ? '-' : '±';
        return `${shown} <span class="size-change" title="Change in size since the last commit">${sign}${webui.formatBytes(Math.abs(change), 1)}</span>`;
    }
    function rowHtml(details, index, selected) {
        const isNew = details.change === 'Add';
        const options = [[includeStates.include, 'Include'], [includeStates.exclude, 'Exclude'], [includeStates.ignore, 'Ignore']]
            .map(([value, label]) => `<option value="${value}"${value === details.state ? ' selected' : ''}>${label}</option>`).join('');
        const path = webui.escapeForHTML(details.fileName);
        return `<div class="file-row ${changeClasses[details.change]}${selected ? ' selected' : ''}" data-index="${index}" data-path="${path}">`
            + `<select class="include" data-state="${details.state}" title="${includeTitle}" aria-label="Include ${path}">${options}</select>`
            + `<button type="button" class="file" title="${path}"><span class="change-type">${details.change}</span> <strong class="name">${webui.escapeForHTML(details.name)}</strong>`
            + (details.folder ? ` <span class="folder">${webui.escapeForHTML(details.folder)}</span>` : '')
            + sizeHtml(details)
            + `</button>`
            + `<button type="button" class="revert" title="${isNew ? 'Delete new file' : 'Revert changes to this file'}" aria-label="${isNew ? 'Delete' : 'Revert'} ${path}"><webui-icon icon="${isNew ? 'trash' : 'undo'}"></webui-icon></button>`
            + `</div>`;
    }
    /**
     * A list of up to this many files is drawn whole. A longer one draws only the rows in view and a few around them,
     * since tens of thousands of rows, each with a select, buttons and an icon, froze the window for minutes.
     */
    const drawAllUpTo = 300;
    /** Rows drawn above and below the ones in view, so scrolling shows rows already there. */
    const overscan = 30;
    // How often the Repo list asks again about CI runs that have not finished.
    const ciRecheck = 60000;
    webui.define("app-git-manager", {
        linkCss: true,
        watchVisibility: false,
        isInput: false,
        preload: 'tabs table select input-message input-text toggle-icon alert content-compare file-preview icon',
        constructor() {
            const t = this;
            t._repos = t.template.querySelector('webui-select[label="Repo"]');
            t._fileName = t.template.querySelector('.preview h2');
            t._filesContainer = t.template.querySelector('.files');
            t._diffViewer = t.template.querySelector('webui-content-compare');
            t._renderToggle = t.template.querySelector('.render-toggle');
            t._openInFiles = t.template.querySelector('button.open-in-files');
            // Opens the file selected now, never one the button was shown for before.
            t._openInFiles.addEventListener('click', () => {
                const path = t._openInFiles.dataset.path;
                const selected = (t._selectedRepo ? `${t._selectedRepo}/${t._selectedFile}` : `${t._selectedFile ?? ''}`).replace(/\\/g, '/');
                if (path && path === selected) openInFiles(path);
            });
            t._renderFrame = t.template.querySelector('iframe.rendered');
            t._iconPreview = t.template.querySelector('.icon-preview');
            t._renderToggle.querySelectorAll('button').forEach(button => button.addEventListener('click', () => {
                renderMode = button.dataset.mode;
                t.drawRender();
            }));
            t._filePreview = t.template.querySelector('webui-file-preview');
            t._previewPane = t.template.querySelector('.preview');
            t._message = t.template.querySelector('webui-input-message[label="Commit Message"]');
            t._alert = t.template.querySelector('webui-alert');
            t._pluginCards = t.template.querySelector('#plugin-branch-cards');
            t._pluginCards.addEventListener('plugin-refresh', () => t.loadBranchCards());
            t._btnRefresh = t.template.querySelector('webui-button[label="Refresh"]');
            t._btnRevertAll = t.template.querySelector('#btn-revert-all');
            t._btnStash = t.template.querySelector('#btn-stash');
            t._btnStashPop = t.template.querySelector('#btn-stash-pop');
            t._btnCommit = t.template.querySelector('webui-button[label="Commit"]');
            t._beforeScript = t.template.querySelector('#before-commit-script');
            t._beforeParams = t.template.querySelector('.before-commit-params');
            t._beforeParameters = [];
            t._btnToggleAll = t.template.querySelector('webui-button[label="Toggle All"]');
            t._toggleSync = t.template.querySelector('#toggle-sync');
            t._toggleQueue = t.template.querySelector('#toggle-queue');
            t._commitActions = t.template.querySelector('.commit-actions');
            t._commitState = t.template.querySelector('.commit-state');
            t._btnCancelCommit = t.template.querySelector('#btn-cancel-commit');
            t._btnCancelCommit.addEventListener('click', () => t.cancelCommit());
            t._queueTab = t.template.querySelector('#tab-queue');
            t._queueView = t.template.querySelector('.queue-view');
            // What a Cancel in the queue did is said under the queue, which is drawn again as commits move.
            t._queueView.setAttribute('data-action-row', '');
            t._queueView.addEventListener('click', ev => {
                const button = webui.closest(ev, '[data-cancel]');
                if (!button) return;
                clearActionNote(t._queueView);
                const job = commitJobs.active.find(job => job.id === button.dataset.cancel);
                if (!job) {
                    actionNote(t._queueView, ALREADY_FINISHED, 'info');
                    return;
                }
                cancelJob(job, err => actionNote(t._queueView, `${err}`, 'danger')).then(stopped => {
                    if (stopped === false) actionNote(t._queueView, PAST_CANCELLING, 'info');
                });
            });
            t._btnSync = t.template.querySelector('webui-button[label="Sync"]');
            t._btnPush = t.template.querySelector('webui-button[label="Push"]');
            t._btnPull = t.template.querySelector('webui-button[label="Pull"]');
            t._btnPullOverwrite = t.template.querySelector('#btn-pull-overwrite');
            t._btnFetch = t.template.querySelector('#btn-fetch');
            t._panes = t.template.querySelector('.commit-panes');
            t._fileFilter = t.template.querySelector('.file-filter');
            t._remoteStatusContainer = t.template.querySelector('#remote-status-container');
            t._valRemoteUrl = t.template.querySelector('#val-remote-url');
            t._valTrackingBranch = t.template.querySelector('#val-tracking-branch');
            t._valSyncStatus = t.template.querySelector('#val-sync-status');
            t._valCommitFiles = t.template.querySelector('#val-commit-files');
            t._valCommitLines = t.template.querySelector('#val-commit-lines');
            t._lineStats = new Map();
            t._branchTable = t.template.querySelector('#branch-table');
            t._inputPat = t.template.querySelector('#input-git-pat');
            t._inputPatHost = t.template.querySelector('#input-git-pat-host');
            t._dropdownPatScope = t.template.querySelector('#dropdown-pat-scope');
            t._btnSavePat = t.template.querySelector('#btn-save-pat');
            t._btnDeletePat = t.template.querySelector('#btn-delete-pat');
            t._hasPendingChanges = false;
            t._branchList = [];
            t._currentBranch = '';
            t._aiCommit = t.template.querySelector('#ai-commit');
            t._tabs = t.template.querySelector('webui-tabs');
            // The Review tab sits between Commit and Branches while code reviews are turned on (syncReviewTab).
            t._reviewTab = webui.create('webui-button', { slot: 'tabs', id: 'tab-review', text: 'Review' });
            t._reviewContent = webui.create('webui-content', { slot: 'content', nodetach: '', class: 'review-content' });
            t._review = webui.create('app-ai-review');
            t._reviewContent.appendChild(t._review);
            // The Ignore tab: the .gitignore file shown, its text as last saved, and the repo it is for.
            t._ignoreFile = t.template.querySelector('#ignore-file');
            t._ignoreNewPanel = t.template.querySelector('.ignore-new');
            t._ignoreNewFolder = t.template.querySelector('#ignore-new-folder');
            t._ignoreText = t.template.querySelector('#ignore-text');
            t._btnIgnoreNew = t.template.querySelector('#btn-ignore-new');
            t._btnIgnoreCreate = t.template.querySelector('#btn-ignore-create');
            t._btnIgnoreSave = t.template.querySelector('#btn-ignore-save');
            t._btnIgnoreRevert = t.template.querySelector('#btn-ignore-revert');
            t._ignoreState = t.template.querySelector('.ignore-state');
            t._ignoreCheckPath = t.template.querySelector('#ignore-check-path');
            t._btnIgnoreCheck = t.template.querySelector('#btn-ignore-check');
            t._ignoreResult = t.template.querySelector('.ignore-result');
            t._ignoreNames = [];
            t._ignoreSaved = '';
            t._ignoreShown = { repo: null, file: '' };
            t.refreshIgnoreActions();
        },
        /** Whether the Ignore tab's text has changes that are not saved. */
        ignoreDirty() {
            return this._ignoreText.value !== this._ignoreSaved;
        },
        /** Shows a message under the Ignore tab's buttons, in the colour of its severity. */
        setIgnoreState(message, severity = 'info') {
            this._ignoreState.textContent = message || '';
            this._ignoreState.dataset.severity = severity;
        },
        /** Save and Revert until the text changes, and Save until a repo is chosen. */
        refreshIgnoreActions() {
            const t = this;
            const dirty = t.ignoreDirty();
            const hasRepo = t._ignoreShown.repo != null && !!t._ignoreShown.file;
            t._btnIgnoreSave.toggleAttribute('disabled', !dirty || !hasRepo);
            t._btnIgnoreRevert.toggleAttribute('disabled', !dirty);
        },
        /**
         * Lists the repo's .gitignore files for the Ignore tab. A repo that changed starts on the top level's file. Else the
         * file kept, and its unsaved text too.
         */
        async loadIgnoreFiles() {
            const t = this;
            const repo = t._repos.value;
            if (repo == null) return;
            const changedRepo = repo !== t._ignoreShown.repo;
            if (changedRepo && t.ignoreDirty()) t._ignoreText.value = t._ignoreSaved;
            const files = await webui.proxy.git.listGitignores(repo, msg => t.setIgnoreState(`${msg}`, 'danger')) || [];
            // The top level's file is always offered, so one can be made for a repo that has none.
            const names = ['.gitignore', ...files.filter(name => name !== '.gitignore')];
            t._ignoreNames = names;
            t._ignoreFile.setOptions(names.map(name => ({
                id: name,
                value: name,
                display: name === '.gitignore' ? '.gitignore (top level)' : name,
            })));
            const keep = !changedRepo && names.includes(t._ignoreShown.file) ? t._ignoreShown.file : '.gitignore';
            if (!changedRepo && t.ignoreDirty()) {
                // Unsaved text is kept: only the list of files is refreshed.
                t._ignoreFile.value = t._ignoreShown.file;
                return;
            }
            t._ignoreFile.value = keep;
            await t.showIgnoreFile(keep);
        },
        /** Shows one .gitignore file's text, as saved, for the Ignore tab to edit. */
        async showIgnoreFile(file) {
            const t = this;
            const repo = t._repos.value;
            if (repo == null) return;
            t._ignoreShown = { repo, file };
            const text = await webui.proxy.git.readGitignore(repo, file, msg => t.setIgnoreState(`${msg}`, 'danger'));
            // A reply for a file or repo chosen since is dropped, as is one that failed (already shown).
            if (t._ignoreShown.repo !== repo || t._ignoreShown.file !== file) return;
            if (text === undefined) {
                t._ignoreText.value = '';
                t._ignoreSaved = '';
            } else {
                t._ignoreSaved = text;
                t._ignoreText.value = text;
                t.setIgnoreState(text ? '' : 'This file is empty or not made yet. Save to write it.', 'info');
            }
            t.refreshIgnoreActions();
        },
        /** Writes the shown .gitignore file, and lists it with the repo's changes, since it may be new. */
        async saveIgnoreFile() {
            const t = this;
            const { repo, file } = t._ignoreShown;
            if (repo == null || !file) return;
            const text = t._ignoreText.value;
            const message = await webui.proxy.git.saveGitignore(repo, file, text, msg => t.setIgnoreState(`${msg}`, 'danger'));
            if (message === undefined) return;
            if (t._ignoreShown.repo !== repo || t._ignoreShown.file !== file) return;
            t._ignoreSaved = text;
            t.refreshIgnoreActions();
            t.setIgnoreState(message, 'success');
            t.loadRepoChanges();
            await t.loadIgnoreFiles();
        },
        /** Makes a .gitignore for a folder, chosen on the Ignore tab, which is written when saved. */
        createIgnoreFile() {
            const t = this;
            if (t.ignoreDirty()) {
                t.setIgnoreState('Save or revert your changes before making another .gitignore.', 'warning');
                return;
            }
            const folder = t._ignoreNewFolder.value.trim().replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
            if (folder.split('/').includes('..')) {
                t.setIgnoreState('A folder cannot be outside the repo.', 'danger');
                return;
            }
            const file = folder ? `${folder}/.gitignore` : '.gitignore';
            if (!t._ignoreNames.includes(file)) {
                t._ignoreNames = [...t._ignoreNames, file];
                t._ignoreFile.setOptions(t._ignoreNames.map(name => ({ id: name, value: name, display: name === '.gitignore' ? '.gitignore (top level)' : name })));
            }
            t._ignoreNewFolder.value = '';
            t._ignoreNewPanel.hidden = true;
            t._ignoreFile.value = file;
            t.showIgnoreFile(file);
        },
        /** Says whether a path is ignored, and whether git tracks it, under the Check a path field. */
        async checkIgnorePath() {
            const t = this;
            const path = t._ignoreCheckPath.value.trim().replace(/\\/g, '/');
            const repo = t._repos.value;
            if (!path || repo == null) return;
            const result = await webui.proxy.git.checkIgnored(repo, path, msg => { t._ignoreResult.textContent = `${msg}`; });
            if (!result) return;
            t._ignoreResult.textContent = result.ignored
                ? (result.tracked
                    ? `${path} matches a pattern, but git already tracks it, so it stays in the repo.`
                    : `${path} is ignored: git will not add it.`)
                : (result.tracked ? `${path} is not ignored, and git tracks it.` : `${path} is not ignored.`);
        },
        /** The files included in the next commit, by their paths in the repo. */
        includedFiles() {
            const t = this;
            if (t._filesRepo !== t._repos.value) return [];
            return (t._files || []).filter(item => item.isIncluded).map(item => item.fileName);
        },
        /** Writes the commit message with AI from the included files, into the message box to review. */
        async writeMessage({ model, requestId, isCurrent }) {
            const t = this;
            const repo = t._repos.value;
            if (repo === undefined) throw 'No repo is set.';
            const files = t.includedFiles();
            if (!files.length) throw 'Include at least one file to write a commit message for.';
            // Goes to the project and repo it was written for, whatever is shown when it comes.
            const path = webui.projectData?.path;
            if (!path) throw 'Open a project to write a commit message for it.';
            const project = webui.getData('app-current-project')?.display || 'its project';
            const before = getCommitMessages()[repo] || '';
            const draft = await webui.proxy.ai.write({ integration: 'git', model, requestId, repo, files });
            if (!isCurrent()) return;
            const kept = keepDraft(path, repo, draft, before);
            if (!kept) throw CHANGED_WHILE_WRITING;
            if (kept === 'deferred') {
                const text = `The commit message AI wrote is saved for ${project}, and will be in its box when ${project} is opened again.`;
                // Another project is open, so it is said by a Git Controller on screen, or else in the app's alerts,
                // since this button shows that project's repo now.
                const view = [...liveManagers].find(view => view.isConnected);
                if (view) view.setAlert(text, 'info');
                else appAlert(text, 'info');
            }
        },
        /** Shows the Review tab between Commit and Branches while code reviews are on, keeping the tab shown. */
        syncReviewTab() {
            const t = this;
            const tabs = t._tabs;
            if (!tabs || typeof tabs.tabButtons !== 'function' || typeof tabs.tabContents !== 'function') return;
            const want = !!webui.proxy?.ai?.isOn('review');
            const has = t._reviewTab.parentNode === tabs;
            if (want === has) return;
            const buttons = tabs.tabButtons();
            const shown = buttons[tabs.currentTab?.() || 0];
            if (want) {
                const branches = buttons.find(button => button.id === 'tab-branches');
                const branchesContent = tabs.tabContents().find(content => content.id === 'content-branches');
                tabs.insertBefore(t._reviewTab, branches || null);
                tabs.insertBefore(t._reviewContent, branchesContent || null);
            } else {
                t._reviewTab.remove();
                t._reviewContent.remove();
            }
            tabs.render();
            const index = tabs.tabButtons().indexOf(shown);
            tabs.setTab(index >= 0 ? index : 0);
        },
        /** Keeps the tab chosen with the open project, by its id, since the Review tab moves the others. */
        rememberTab(id) {
            const t = this;
            t._tabChosen = true;
            const data = webui.projectData?.data;
            if (!data || data._gitTab === id) return;
            data._gitTab = id;
            webui.proxy.syncProjectData();
        },
        /** Shows the tab last chosen in the open project, or the first when that tab is not there, such as Review turned off. */
        async restoreTab() {
            const t = this;
            const path = webui.projectData?.path;
            await customElements.whenDefined('webui-tabs');
            await new Promise(resolve => requestAnimationFrame(resolve));
            // A tab chosen meanwhile, or another project opened, wins over the one saved.
            if (t._tabChosen || !t.isConnected || webui.projectData?.path !== path) return;
            t.syncReviewTab();
            const id = webui.projectData?.data?._gitTab;
            if (!id) return;
            const index = t._tabs.tabButtons().findIndex(button => button.id === id);
            t._tabs.setTab(index >= 0 ? index : 0);
        },
        /** Shows the message saved for the selected repo, and makes it the one that edits are saved to. */
        async restoreMessage() {
            const t = this;
            const repo = t._repos.value;
            t._messageRepo = repo;
            t._messagePath = webui.projectData.path;
            t.showCommitState();
            await customElements.whenDefined('webui-input-message');
            // A draft that came while this project wasn't open, before a restart, is saved now.
            if (webui.proxy.projects.isLoaded) saveUnsavedDrafts();
            if (draftsNotUsed.has(`${t._messagePath}|${repo}`)) t.setAlert(CHANGED_WHILE_WRITING, 'warning');
            t._message.value = (repo !== undefined && getCommitMessages()[repo]) || '';
            t.refreshActions();
            // Shows whether AI is writing this repo's message, which may have been asked for before it was drawn.
            t._aiCommit?.refresh?.();
        },
        rememberMessage(value) {
            const t = this;
            // Only save into the project and repo the message was loaded for.
            if (t._messageRepo === undefined || webui.projectData.path !== t._messagePath) return;
            // Edited since, so a draft not used is no longer news.
            draftsNotUsed.delete(`${t._messagePath}|${t._messageRepo}`);
            const messages = getCommitMessages();
            if (value) {
                messages[t._messageRepo] = value;
            } else {
                delete messages[t._messageRepo];
            }
            clearTimeout(t._messageSyncTimer);
            t._messageSyncTimer = setTimeout(() => webui.proxy.syncProjectData(), messageSyncDelay);
        },
        clearMessage() {
            const t = this;
            t._message.value = '';
            t.rememberMessage('');
            t.refreshActions();
        },
        /** Lists the project's scripts, and shows the one the selected repo runs before a commit. */
        async loadBeforeCommit() {
            const t = this;
            const repo = t._repos.value;
            t._beforeRepo = repo;
            t._beforePath = webui.projectData.path;
            const selected = repo === undefined ? '' : (getBeforeCommit().scripts[repo] || '');
            const scripts = (await webui.proxy.getScripts(() => []) || []).filter(path => !path.includes('taskproxy_tmp_')).sort();
            // A script that was chosen stays listed if it has gone, so it is clear why commits fail.
            if (selected && !scripts.includes(selected)) scripts.unshift(selected);
            // The repo can change while scripts load.
            if (t._repos.value !== repo) return;
            await whenReady(t._beforeScript);
            t._loadingBeforeCommit = true;
            t._beforeScript.setOptions([{ id: '', value: '', display: 'Nothing', icon: 'xmark' }, ...fileOptions(scripts)]);
            t._beforeScript.value = selected;
            t._loadingBeforeCommit = false;
            await t.showBeforeCommitParameters(selected);
        },
        chooseBeforeCommit(path) {
            const t = this;
            if (t._loadingBeforeCommit || path === t._shownBeforeScript) return;
            // Only save into the project and repo the choice was loaded for.
            if (t._beforeRepo === undefined || webui.projectData.path !== t._beforePath) return;
            const settings = getBeforeCommit();
            if (path) {
                settings.scripts[t._beforeRepo] = path;
            } else {
                delete settings.scripts[t._beforeRepo];
            }
            webui.proxy.syncProjectData();
            t.showBeforeCommitParameters(path);
        },
        /** Shows a field for each of the script's parameters, filled with the values chosen last time. */
        async showBeforeCommitParameters(path) {
            const t = this;
            t._shownBeforeScript = path;
            t._beforeParameters = [];
            t._beforeParams.innerHTML = '';
            if (!path) return;
            const text = await webui.proxy.getProjectFile(path, () => null);
            if (t._shownBeforeScript !== path) return;
            if (typeof text !== 'string') {
                t._beforeParams.innerHTML = `<p class="note">${webui.escapeForHTML(path)} could not be read.</p>`;
                return;
            }
            const parameters = readScriptParameters(text);
            const saved = getBeforeCommit().values[path] || {};
            t._buildingBeforeParams = true;
            try {
                const fields = parameters.map(param => {
                    const label = `${param.name}${param.mandatory ? ' (required)' : ''}`;
                    let el;
                    if (param.kind === 'switch' || param.kind === 'bool') {
                        el = webui.create('webui-toggle-icon', { label, 'theme-on': 'primary' });
                    } else if (param.kind === 'choice') {
                        el = webui.create('webui-select', { label });
                    } else {
                        el = webui.create('webui-input-text', { label });
                        if (param.kind === 'number') el.setAttribute('type', 'number');
                        const shown = param.defaultValue === undefined || typeof param.defaultValue === 'boolean' ? '' : String(param.defaultValue);
                        if (shown) el.setAttribute('placeholder', shown);
                        else if (param.kind === 'list') el.setAttribute('placeholder', 'Separate items with commas');
                    }
                    el.dataset.param = param.name;
                    const help = param.help || (param.kind === 'list' ? 'Separate items with commas.' : '');
                    if (help) el.setAttribute('title', help);
                    t._beforeParams.appendChild(el);
                    return { el, param };
                });
                await Promise.all(fields.map(async ({ el, param }) => {
                    await whenReady(el);
                    const value = startingValue(param, saved);
                    if (param.kind === 'choice') {
                        el.setOptions(param.choices.map(choice => ({ id: choice, value: choice, display: choice })));
                    }
                    el.value = value;
                }));
            } finally {
                t._buildingBeforeParams = false;
            }
            if (t._shownBeforeScript !== path) return;
            t._beforeParameters = parameters;
        },
        /** The value of each parameter field shown, by parameter name. */
        readBeforeCommitValues() {
            const t = this;
            const values = {};
            t._beforeParameters.forEach(param => {
                const el = t._beforeParams.querySelector(`[data-param="${CSS.escape(param.name)}"]`);
                if (!el) return;
                values[param.name] = param.kind === 'switch' || param.kind === 'bool'
                    ? el.value === true || el.value === 'true'
                    : `${el.value ?? ''}`;
            });
            return values;
        },
        rememberBeforeCommitValues() {
            const t = this;
            const path = t._shownBeforeScript;
            if (t._buildingBeforeParams || !path || !t._beforeParameters.length || webui.projectData.path !== t._beforePath) return;
            getBeforeCommit().values[path] = t.readBeforeCommitValues();
            clearTimeout(t._beforeSyncTimer);
            t._beforeSyncTimer = setTimeout(() => webui.proxy.syncProjectData(), messageSyncDelay);
        },
        /**
         * Checks a commit can be made, then makes it now, or queues it when Queue is on. What it runs, and with
         * what, is taken now, so changes made while it waits do not change it.
         */
        async commit() {
            const t = this;
            const message = t._message.value.trim();
            t.setAlert();
            if (!message) {
                t.setAlert('You forgot to set your message!');
                return;
            }
            const repo = t._repos.value;
            if (repo === undefined) {
                t.setAlert('No repo is set!');
                return;
            }
            const origin = currentOrigin();
            if (jobFor(origin.path, repo)) return;
            // The files have not loaded yet when Commit is clicked straight after the page opens or another repo is chosen,
            // and the list still showing belongs to the repo chosen before.
            if (t._filesRepo !== repo) {
                t.setAlert('The changes are still loading. Commit again once they are listed.', 'warning');
                return;
            }
            const listed = t._files || [];
            const files = listed.filter(item => item.isIncluded).map(item => item.fileName);
            if (files.length === 0) {
                t.setAlert('Select at least one file to commit.', 'warning');
                return;
            }
            const script = await t.prepareBeforeCommit(repo);
            if (script === false) return;
            // Taken again, since the user can start the same commit while the script prompt was open.
            if (jobFor(origin.path, repo)) return;
            listenForJobs();
            // Rust runs the commit, so it finishes whatever happens to this screen.
            const job = await webui.proxy.git.commitEnqueue({
                project: origin.path,
                repo,
                message,
                files,
                excluded: listed.filter(file => file.state === includeStates.exclude).map(file => file.fileName),
                ignored: [...getIgnoredFiles()],
                syncAfter: isOn(t._toggleSync),
                script: script ? { path: script.path, content: buildBeforeCommitScript(script.path, script.parameters, script.values) } : null,
                queue: isOn(t._toggleQueue),
            }, msg => t.setAlert(msg, 'danger'));
            if (job) originData.set(job.id, origin.data);
        },
        /**
         * The repo's before commit script and its values, null when it has none, or false when it cannot run,
         * such as when a required value is missing or the user does not trust the project.
         */
        async prepareBeforeCommit(repo) {
            const t = this;
            const path = getBeforeCommit().scripts[repo];
            if (!path) return null;
            const text = await webui.proxy.getProjectFile(path, () => null);
            if (typeof text !== 'string') {
                t.setAlert(`${path} could not be read, so nothing was committed.`, 'danger');
                return false;
            }
            const parameters = readScriptParameters(text);
            const values = path === t._shownBeforeScript && t._beforeParameters.length ? t.readBeforeCommitValues() : (getBeforeCommit().values[path] || {});
            const missing = parameters.filter(param => param.mandatory && param.kind !== 'switch' && param.kind !== 'bool' && `${values[param.name] ?? ''}`.trim() === '');
            if (missing.length) {
                t.setAlert(`Fill in ${missing.map(param => param.name).join(', ')} for ${path} before committing.`, 'warning');
                return false;
            }
            if (!await webui.proxy.confirmProjectScript(text)) return false;
            return { path, parameters, values };
        },
        /** Shows the commit buttons, or what the repo's commit is doing while it waits or runs. */
        showCommitState() {
            const t = this;
            const repo = t._repos.value;
            const job = repo === undefined ? null : jobFor(webui.projectData?.path, repo);
            const state = job ? job.state : 'ready';
            t._commitActions.dataset.state = state;
            t._commitState.textContent = {
                queued: 'Currently Queued',
                script: `Running ${job?.script?.path.split('/').pop()}`,
                committing: 'Processing Commit',
            }[state] || '';
            t._btnCancelCommit.setAttribute('label', state === 'script' ? 'Cancel' : 'Cancel Queue');
            if (state === 'queued') {
                const ahead = job.ahead ?? 0;
                t._commitState.title = ahead > 0 ? `${ahead} ahead of it in the queue` : 'Next in the queue';
            } else {
                t._commitState.removeAttribute('title');
            }
            t.refreshActions();
        },
        /** Takes a queued commit out of the queue, or stops the script a running one waits on. */
        async cancelCommit() {
            const t = this;
            const job = jobFor(webui.projectData?.path, t._repos.value);
            if (!job) return;
            const wasQueued = job.state === 'queued';
            const stopped = await cancelJob(job, err => t.setAlert(`${err}`, 'danger'));
            if (stopped === false) t.setAlert(PAST_CANCELLING, 'info');
            else if (stopped && wasQueued) t.setAlert('The commit was taken out of the queue, so nothing was committed.', 'info');
        },
        /**
         * The Queue tab: the commit running now and those waiting, in every project and repo, then those that ended
         * this session. Commit messages and names come from the user's projects, so they are escaped.
         */
        showQueue() {
            const t = this;
            const active = commitJobs.active;
            t._queueTab.textContent = active.length ? `Queue (${active.length})` : 'Queue';
            const esc = text => webui.escapeForHTML(`${text ?? ''}`);
            const repoName = repo => repo === '' ? 'Root' : repo;
            const stateOf = job => {
                if (job.state === 'script') return `Running ${job.script.path.split('/').pop()}`;
                if (job.state === 'committing') return 'Processing Commit';
                const place = job.place ?? 0;
                return place > 0 ? `Queued, ${place === 1 ? 'next' : `number ${place}`}` : 'Queued';
            };
            const row = (job, state, action, detail) => `<tr>
                <td>${esc(job.origin.name)}</td>
                <td>${esc(repoName(job.repo))}</td>
                <td class="queue-message" title="${esc(job.message)}">${esc(job.message.split('\n')[0])}</td>
                <td>${job.script ? esc(job.script.path) : 'None'}</td>
                <td>${job.syncAfter ? 'Yes' : 'No'}</td>
                <td class="queue-state">${esc(state)}${detail ? `<div class="queue-detail">${esc(detail)}</div>` : ''}</td>
                <td>${action}</td>
            </tr>`;
            const head = last => `<thead><tr><th>Project</th><th>Repo</th><th>Message</th><th>Run Before Commit</th><th>Sync</th><th>${last}</th><th></th></tr></thead>`;
            let html = '<h2>Queued and Running</h2>';
            if (active.length) {
                html += `<table class="queue-table">${head('State')}<tbody>${active.map(job => {
                    const cancel = job.state === 'script' ? 'Cancel' : job.state === 'queued' ? 'Cancel Queue' : '';
                    return row(job, stateOf(job), cancel ? `<webui-button theme="danger" data-cancel="${esc(job.id)}">${cancel}</webui-button>` : '');
                }).join('')}</tbody></table>`;
            } else {
                html += '<p class="note">No commits are queued or running. Turn on Queue beside Commit to queue them.</p>';
            }
            if (commitJobs.finished.length) {
                html += `<h2>Finished</h2><table class="queue-table">${head('Result')}<tbody>${commitJobs.finished.map(job =>
                    row(job, job.outcome.state, `<span class="note">${esc(new Date(job.endedAt).toLocaleTimeString())}</span>`, job.outcome.text)).join('')}</tbody></table>`;
            }
            t._queueView.innerHTML = html;
        },
        async loadRepos() {
            let t = this;
            await whenProxyReady();
            let repos = await webui.proxy.git.getRepos() || [];
            if (repos.length === 0) {
                t._repos.classList.add('hidden');
                webui.setData('git-branches', []);
            } else {
                t._repoList = repos;
                // On a slow load the select's definition can arrive after this component starts.
                await whenReady(t._repos);
                t.renderRepoOptions();
                t._repos.classList.remove('hidden');
                let selectedGitRepo = webui.getProjectData('selectedGitRepo');
                if (selectedGitRepo) {
                    t._repos.value = selectedGitRepo;
                }
                await t.restoreMessage();
                t.loadBeforeCommit();
                // The changes don't wait on the branches, so both load at once.
                t.loadRepoChanges();
                await t.loadBranches();
            }
        },
        async loadBranches() {
            let t = this;
            let repo = t._repos.value;
            if (repo === undefined) return;
            const load = t._branchesLoad = (t._branchesLoad || 0) + 1;
            const project = webui.projectData?.path;
            await whenProxyReady();
            let branchInfo = await webui.proxy.git.getBranches(repo, msg => t.setAlert(msg));
            // Another repo or project was chosen while this one loaded: its branches would show, and be acted on, as
            // the other repo's.
            if (load !== t._branchesLoad || repo !== t._repos.value || project !== webui.projectData?.path || !t.isConnected) return;
            if (branchInfo && branchInfo.branches) {
                t._branchList = branchInfo.branches;
                t._currentBranch = branchInfo.currentBranch;
            } else {
                t._branchList = [];
                t._currentBranch = '';
            }
            t.renderBranchesTable();
            t.loadBranchCards();
        },
        /** Cards from plugins about the current branch, such as the Jira issue it is for. */
        async loadBranchCards() {
            const t = this;
            const load = t._cardLoad = (t._cardLoad || 0) + 1;
            const cards = await webui.proxy.plugins.branchInfo();
            if (load !== t._cardLoad) return;
            t._pluginCards.replaceChildren();
            (cards || []).filter(item => item.card).forEach(item => {
                const view = webui.create('app-plugin-page', { class: 'plugin-branch-card' });
                t._pluginCards.appendChild(view);
                whenReady(view).then(() => view.showNode(item.card, item.id));
            });
        },
        renderBranchesTable() {
            let t = this;
            if (!t._branchTable) return;
            let tableData = (t._branchList || []).map(b => {
                let isCurrent = b.isCurrent;
                // Branch names come from the remote, and can contain markup, or a quote that would end an attribute.
                let name = webui.escapeForHTML(b.name);
                return {
                    ...b,
                    nameHtml: `${isCurrent ? '<webui-icon icon="star|fill|theme:warning" style="margin-right: 0.5rem;"></webui-icon>' : ''}${name}`,
                    actionsHtml: `
                        <webui-flex gap="0.5rem" justify="right" align="center">
                            ${!isCurrent ? `<webui-button theme="info" class="btn-switch" data-branch="${name}" style="padding: 0.25rem 0.5rem; min-height: unset; font-size: 0.85rem;">Switch</webui-button>` : `<span class="badge" style="background: var(--color-success); color: var(--color-success-offset); font-size: 0.85rem; font-weight: bold;">Active</span>`}
                            <webui-button theme="secondary" class="btn-new" data-branch="${name}" style="padding: 0.25rem 0.5rem; min-height: unset; font-size: 0.85rem;">New</webui-button>
                            ${!isCurrent ? `<webui-button theme="warning" class="btn-merge" data-branch="${name}" style="padding: 0.25rem 0.5rem; min-height: unset; font-size: 0.85rem;">Merge</webui-button>` : ''}
                            ${!isCurrent ? `<webui-button theme="danger" class="btn-delete" data-branch="${name}" style="padding: 0.25rem 0.5rem; min-height: unset; font-size: 0.85rem;">Delete</webui-button>` : ''}
                        </webui-flex>
                    `
                };
            });
            webui.setData('git-branches', tableData);
        },
        loadExistingPat() {
            let t = this;
            let projPat = webui.projectData.data['git_pat'];
            let globPat = webui.taskProxyData.data['git_pat'];
            if (projPat) {
                t._inputPat.placeholder = projPat.length > 5 ? `${projPat.substring(0,3)}***${projPat.substring(projPat.length-3)}` : projPat;
                t._dropdownPatScope.value = 'Project';
                t.showPatHost(webui.projectData.data[PAT_HOST_KEY]);
            } else if (globPat) {
                t._inputPat.placeholder = globPat.length > 5 ? `${globPat.substring(0,3)}***${globPat.substring(globPat.length-3)}` : globPat;
                t._dropdownPatScope.value = 'Global';
                t.showPatHost(webui.taskProxyData.data[PAT_HOST_KEY]);
            } else {
                t._inputPat.placeholder = undefined;
                t.showPatHost('');
            }
            t.refreshActions();
        },
        /** Shows the server the saved token is for. */
        showPatHost(host) {
            const t = this;
            if (typeof t._inputPatHost?.setValue === 'function') t._inputPatHost.setValue(host || '');
            else if (t._inputPatHost) t._inputPatHost.value = host || '';
        },
        /** Keep remote status current without a network call on every refresh. */
        async autoFetch(repo) {
            let t = this;
            t._lastFetch ??= {};
            if (Date.now() - (t._lastFetch[repo] || 0) < autoFetchInterval) return;
            t._lastFetch[repo] = Date.now();
            let result = await webui.proxy.git.fetchQuiet(repo);
            if (result && t._repos.value === repo) {
                t.loadRemoteStatus();
            }
        },
        /** Totals the files set to Include, so the counts match what Commit sends. */
        updateCommitStats() {
            const t = this;
            t.refreshActions();
            const files = t._files || [];
            if (files.length === 0) {
                t._valCommitFiles.textContent = 'No changes';
                t._valCommitLines.textContent = '';
                return;
            }
            const included = files.filter(f => f.isIncluded);
            t._valCommitFiles.textContent = `${included.length} of ${files.length}`;
            if (t._lineStats === undefined) {
                t._valCommitLines.innerHTML = '<em>Counting</em>';
                return;
            }
            if (!t._lineStats) {
                t._valCommitLines.innerHTML = '<em>Unavailable</em>';
                return;
            }
            let additions = 0, deletions = 0, binary = 0;
            included.forEach(file => {
                const stats = t._lineStats.get(file.fileName);
                if (!stats) return;
                if (stats.binary) {
                    binary++;
                    return;
                }
                additions += stats.additions;
                deletions += stats.deletions;
            });
            const binaryNote = binary ? ` <span class="binary-note">(${binary} binary ${binary === 1 ? 'file' : 'files'} not counted)</span>` : '';
            t._valCommitLines.innerHTML = `${badge('success', `+${additions.toLocaleString()}`)} ${badge('danger', `-${deletions.toLocaleString()}`)}${binaryNote}`;
        },
        /**
         * Turns off the actions that can't act yet, each with a title saying what it needs: Commit until there is a
         * message and an included file, Toggle All until the filter shows a file it can change, Revert All and Stash
         * until there are changes, Save Token until a token is typed, and Delete Token until one is saved in the chosen scope.
         */
        refreshActions() {
            const t = this;
            if (!t._btnCommit) return;
            const setState = (button, why, title) => {
                if (!button) return;
                button.toggleAttribute('disabled', !!why);
                if (why) button.setAttribute('title', why);
                else if (title) button.setAttribute('title', title);
                else button.removeAttribute('title');
            };
            const repo = t._repos?.value;
            const loaded = repo !== undefined && t._filesRepo === repo;
            const files = loaded ? (t._files || []) : [];
            let commitWhy = '';
            if (repo === undefined) commitWhy = 'No repo is set';
            else if (!loaded) commitWhy = 'The changes are still loading';
            else if (!`${t._message?.value ?? ''}`.trim()) commitWhy = 'Write a commit message to commit';
            else if (!files.some(file => file.isIncluded)) commitWhy = 'Include at least one file to commit';
            setState(t._btnCommit, commitWhy, 'Commit the included files');
            const canToggle = loaded && (t._shown || []).some(index => files[index] && files[index].state !== includeStates.ignore);
            setState(t._btnToggleAll, canToggle ? '' : 'No files shown to include or exclude', 'Include or exclude every file shown');
            const pending = loaded && t._hasPendingChanges;
            setState(t._btnRevertAll, pending ? '' : 'No pending changes to revert', 'Discard every uncommitted change in this repo');
            setState(t._btnStash, pending ? '' : 'No pending changes to stash', 'Stash every uncommitted change in this repo');
            const token = `${t._inputPat?.value ?? ''}`.trim();
            const scope = t._dropdownPatScope?.value;
            let saved = '';
            // Before a project has loaded there is no project data to read.
            try { saved = scope === 'Global' ? webui.getGlobalData('git_pat') : webui.getProjectData('git_pat'); } catch { saved = ''; }
            const scopeName = scope === 'Global' ? 'global' : 'project';
            setState(t._btnSavePat, token ? '' : 'Type a token to save', `Save the token to the ${scopeName} scope`);
            setState(t._btnDeletePat, saved ? '' : `No ${scopeName} token is saved to delete`, `Delete the ${scopeName} token`);
        },
        /** Each repo's name in the Repo list, with its CI result, changed files, and commits behind and ahead. */
        renderRepoOptions() {
            const t = this;
            if (!t._repoList) return;
            const status = webui.proxy.git.withCiStatus(t._repoStatus, t._repoCi);
            // A nested repo is shown by its folder's name, with its path as the tooltip.
            const named = new Map(fileOptions(t._repoList.filter(repo => repo !== '')).map(option => [option.id, option]));
            t._repos.setOptions(t._repoList.map(repo => ({
                ...(named.get(repo) || { id: repo, value: repo, display: 'Root', title: 'The project folder' }),
                badge: webui.proxy.git.statusMarkersHtml(status[repo]),
            })));
        },
        async loadRepoStatus() {
            const t = this;
            await whenProxyReady();
            const status = await webui.proxy.git.getRepoStatus(() => null);
            if (!status) return;
            t._repoStatus = status;
            t.renderRepoOptions();
            t.loadRepoCiStatus();
        },
        /** The CI result for each repo's last push, which waits on Git servers, so it comes after the counts. */
        async loadRepoCiStatus() {
            const t = this;
            if (t._loadingCi) return;
            t._loadingCi = true;
            try {
                const ci = await webui.proxy.git.getRepoCiStatus();
                if (ci && JSON.stringify(ci) !== JSON.stringify(t._repoCi)) {
                    t._repoCi = ci;
                    t.renderRepoOptions();
                }
            } finally {
                t._loadingCi = false;
            }
            // Nothing else reloads the repo list while the page sits open, so check again until runs finish.
            clearTimeout(t._ciTimer);
            if (t.isConnected && Object.values(t._repoCi || {}).some(ci => ci.state === 'running')) {
                t._ciTimer = setTimeout(() => t.loadRepoCiStatus(), ciRecheck);
            }
        },
        async loadRemoteStatus() {
            let t = this;
            let repo = t._repos.value;
            if (repo === undefined) return;
            const load = t._remoteLoad = (t._remoteLoad || 0) + 1;
            const project = webui.projectData?.path;
            t._valSyncStatus.innerHTML = '<em>Checking remote sync status...</em>';
            t.loadExistingPat();
            await whenProxyReady();
            // Called after changes load and after every fetch, pull, and push, so the Repo list's counts follow.
            t.loadRepoStatus();
            let status = await webui.proxy.git.getRemoteStatus(repo, msg => t.setAlert(msg));
            // Another repo or project was chosen while this one loaded.
            if (load !== t._remoteLoad || repo !== t._repos.value || project !== webui.projectData?.path || !t.isConnected) return;
            if (!status) {
                t._valSyncStatus.innerHTML = badge('danger', '<em>Failed to retrieve remote status.</em>');
                return;
            }
            // A URL can hold a token, as in https://user:token@host.
            t._valRemoteUrl.textContent = (status.remoteUrl || 'No origin defined').replace(/\/\/[^/@]+@/, '//');
            if (status.hasUpstream) {
                t._valTrackingBranch.textContent = status.upstreamName;
                let syncHtml = '';
                if (status.ahead === 0 && status.behind === 0) {
                    syncHtml = badge('success', 'Up to date with remote');
                } else {
                    if (status.ahead > 0) syncHtml += `${badge('info', `${status.ahead} Commits Ahead (Pending Push)`)} `;
                    if (status.behind > 0) syncHtml += badge('warning', `${status.behind} Commits Behind (Pending Pull)`);
                }
                t._valSyncStatus.innerHTML = syncHtml;
            } else {
                t._valTrackingBranch.innerHTML = '<em>None</em>';
                t._valSyncStatus.innerHTML = badge('danger', 'No remote tracking branch set. Publish this branch to synchronize.');
            }
        },
        async loadFileDiff(changeDetail) {
            let t = this;
            const request = t._diffRequest = {};
            const showError = msg => t.setAlert(msg, 'warning');
            await customElements.whenDefined('webui-content-compare');
            t._fileName.innerHTML = `<em>Loading</em> ${changeDetail.display}`;
            t.setOpenInFiles(null);
            t._diffViewer.clear?.();
            t.showFilePreview(false);
            // The same file loading again, as after a refresh, keeps its switch, so a click on it is not lost.
            if (t._render?.name !== changeDetail.fileName) t.setRenderable('', undefined);
            if (changeDetail.fileName.endsWith('/')) {
                return;
            }
            await whenProxyReady();
            let data = { change: changeDetail.change, isCompare: false };
            let fullFilePath = changeDetail.repo === '' ? changeDetail.fileName : `${changeDetail.repo}/${changeDetail.fileName}`;
            // A deleted file has nothing left to open. Files names paths with slashes, and Windows names nested
            // repos with backslashes.
            t.setOpenInFiles(changeDetail.change === 'Delete' ? null : fullFilePath.replace(/\\/g, '/'));
            // Files that are not text are previewed as they are. Reading or diffing them as text first would load all
            // of a large file, such as a video, into memory for nothing.
            // Which files are binary comes with the line counts, which a file selected as the list loads waits for.
            if (t._lineStats === undefined && t._lineStatsLoad && !isMediaFile(changeDetail.fileName)) {
                await t._lineStatsLoad;
                if (t._diffRequest !== request) return;
            }
            const knownBinary = !!t._lineStats?.get(changeDetail.fileName)?.binary || isMediaFile(changeDetail.fileName);
            if (knownBinary) {
                if (changeDetail.change === 'Delete') {
                    t._fileName.innerHTML = changeDetail.display;
                    return;
                }
                await t.loadFilePreview(changeDetail, fullFilePath, request);
                return;
            }
            // The file is read while its diff is worked out, rather than after: neither waits on the other.
            let readError = null;
            const reading = changeDetail.change !== 'Delete'
                ? webui.proxy.getProjectFile(fullFilePath, err => { readError = `${err}`; })
                : null;
            data.fileDiff = changeDetail.change !== 'Add' ? await webui.proxy.git.getFileDiff(changeDetail.repo, changeDetail.fileName, showError) : '';
            if (t._diffRequest !== request) return;
            data.isCompare = data.fileDiff !== undefined && changeDetail.change !== 'Add' && changeDetail.change !== 'Delete';
            if (changeDetail.change === 'Delete') {
                if (data.fileDiff) {
                    let lines = data.fileDiff.split('\n');
                    let contentLines = [];
                    let inDiff = false;
                    for (let line of lines) {
                        if (line.startsWith('@@')) {
                            inDiff = true;
                            continue;
                        }
                        if (inDiff) {
                            if (line.startsWith('-') || line.startsWith(' ')) {
                                contentLines.push(line.substring(1));
                            }
                        }
                    }
                    data.fileContent = contentLines.join('\n');
                } else {
                    data.fileContent = '';
                }
            } else {
                data.fileContent = await reading;
                if (t._diffRequest !== request) return;
                // Git can call a file text that is not valid UTF-8, and only reading it shows that. A file too large
                // to read as text is previewed too, which loads only what it shows.
                const isBinary = data.fileContent === undefined && /UTF-8|too large/i.test(readError || '');
                if (readError && !isBinary) showError(readError);
                if (isBinary) {
                    await t.loadFilePreview(changeDetail, fullFilePath, request);
                    return;
                }
            }
            if (data.fileContent !== undefined) {
                let result = await webui.proxy.worker.send('processFileDiff', data);
                if (t._diffRequest !== request) return;
                if (typeof t._diffViewer.setDiff !== 'function') {
                    customElements.upgrade(t._diffViewer);
                }
                t._diffViewer.setDiff?.(result.old, result.new, changeDetail.change);
                // A deleted file previews what it was, and any other its new content.
                t.setRenderable(changeDetail.fileName, data.fileContent);
            }
            t._fileName.innerHTML = changeDetail.display;
        },
        /** A branch with commits no other branch has is deleted only once the user says so, knowing they are lost. */
        confirmUnmergedDelete(repo, branch, why) {
            const t = this;
            webui.dialog({
                title: 'Delete Unmerged Branch?',
                content: `<p>${webui.escapeForHTML(why)}</p>${dangerNote('Its commits can only be found again through Git\'s reflog, and only for a while.', true)}`,
                confirm: 'Delete Anyway',
                cancel: 'Keep Branch',
                onconfirm: async (data, content) => {
                    const result = await webui.proxy.git.deleteBranch(repo, branch, msg => content.alert(webui.escapeForHTML(`${msg}`)), true);
                    if (!result) return false;
                    t.setAlert(result, 'success');
                    await t.loadBranches();
                    return true;
                },
            }).catch(() => undefined);
        },
        /** Shows Open in Files for the file shown, or hides it with none. */
        setOpenInFiles(path) {
            const t = this;
            t._openInFiles.hidden = !path;
            t._openInFiles.dataset.path = path || '';
        },
        /** Offers to show a file drawn, for files that show something, such as markdown, HTML, SVG, and Web UI icons. */
        setRenderable(name, text) {
            const t = this;
            const kind = text === undefined ? '' : fileRenderKind(name, text);
            t._render = kind ? { kind, text, name } : null;
            t._renderToggle.hidden = !kind;
            t.drawRender();
        },
        /** Shows the file as written, as its comparison, or drawn, in the sandboxed frame or, for an icon, by Web UI. */
        drawRender() {
            const t = this;
            const preview = !!t._render && renderMode === 'preview';
            t._renderToggle.querySelectorAll('button').forEach(button => {
                const on = button.dataset.mode === (preview ? 'preview' : 'raw');
                button.setAttribute('aria-pressed', `${on}`);
                button.classList.toggle('active', on);
            });
            t._previewPane.classList.toggle('showing-render', preview);
            const icon = preview && t._render.kind === 'icon';
            t._renderFrame.hidden = !preview || icon;
            t._iconPreview.hidden = !icon;
            if (!preview) {
                // The hidden frame keeps its page. Emptying it loads a blank page, and when the next file is drawn
                // straight after, as when moving between two files that can be, that load can finish last and
                // leave the preview blank.
                t._iconPreview.replaceChildren();
                return;
            }
            if (icon) {
                drawIconPreview(t._iconPreview, () => t._render?.text);
                return;
            }
            // Setting the same page again would reload the frame, as when the same file loads again after a refresh.
            const page = filePreviewDocument(t._render.kind, t._render.text);
            if (t._renderFrame.getAttribute('srcdoc') !== page) t._renderFrame.srcdoc = page;
        },
        /** Shows the file preview in place of the comparison, or the comparison again. */
        showFilePreview(show) {
            const t = this;
            t._previewPane.classList.toggle('showing-file', show);
            if (!show) t._filePreview.clear?.();
        },
        /** Previews a file from its address, so the window only loads what it shows, a piece at a time for video. */
        async loadFilePreview(changeDetail, fullFilePath, request) {
            const t = this;
            const showError = msg => t.setAlert(msg, 'warning');
            const [size, url] = await Promise.all([
                webui.proxy.getProjectFileSize(fullFilePath, showError),
                webui.proxy.projectFileUrl(fullFilePath, showError),
            ]);
            if (t._diffRequest !== request) return;
            t._fileName.innerHTML = changeDetail.display;
            if (size === undefined || url === undefined) return;
            await customElements.whenDefined('webui-file-preview');
            if (t._diffRequest !== request) return;
            if (typeof t._filePreview.setFile !== 'function') customElements.upgrade(t._filePreview);
            t.showFilePreview(true);
            // The name's extension tells the preview what kind of file it is.
            t._filePreview.setFile({ name: changeDetail.fileName.split('/').pop(), url, size });
        },
        /** `excluded` lists files to keep out of the commit, which a refresh would otherwise include again. */
        async loadRepoChanges(excluded) {
            let t = this;
            let repo = t._repos.value;
            if (repo === undefined) return;
            await whenProxyReady();
            const load = t._changesLoad = (t._changesLoad || 0) + 1;
            // Line counts and sizes read every changed file, which takes a while with many, so the files are listed
            // first and they are added when they come. A failure shows as unavailable rather than an alert.
            const lineStats = Promise.resolve(webui.proxy.git.getChangeStats(repo, () => { })).catch(() => null);
            let changes = await webui.proxy.git.getChanges(repo);
            // The page replaced this view while it waited, as a project reload does, so there is nothing to show.
            if (!t.isConnected || load !== t._changesLoad) return;
            changes = changes || [];
            // Another repo starts at the top of its list, and the same one keeps its place.
            const sameList = t._filesRepo === repo && t._filesPath === webui.projectData?.path;
            t._lineStats = undefined;
            t._hasPendingChanges = changes.length > 0;
            const ignoredFiles = new Set(getIgnoredFiles());
            t._files = changes
                .filter(line => line && line.length >= 3)
                .map(line => parseChange(line, repo));
            t._filesRepo = repo;
            t._filesPath = webui.projectData?.path;
            t._review?.showReport?.();
            t._files.forEach(details => {
                if (ignoredFiles.has(`${details.repo}/${details.fileName}`)) {
                    details.state = includeStates.ignore;
                    details.isIncluded = false;
                } else if (excluded?.has(details.fileName)) {
                    details.state = includeStates.exclude;
                    details.isIncluded = false;
                }
            });
            if (!sameList) t._filesContainer.scrollTop = 0;
            t.applyFileFilter();
            t.updateCommitStats();
            // Kept so a file selected before they come waits for them, since they say which files are binary.
            t._lineStatsLoad = lineStats.then(stats => {
                if (load !== t._changesLoad || !t.isConnected) return;
                t._lineStats = stats ? new Map(stats.map(item => [item.path, item])) : null;
                t._files.forEach(details => {
                    const item = t._lineStats?.get(details.fileName);
                    details.size = item?.size;
                    details.savedSize = item?.savedSize;
                });
                t.drawFiles(true);
                t.updateCommitStats();
            }).catch(() => {
                // Counts that could not be read end as unavailable, rather than counting for ever.
                if (load !== t._changesLoad || !t.isConnected) return;
                t._lineStats = null;
                t.updateCommitStats();
            });
            // Keep the file that was open, when it still has changes.
            const keep = t._files.findIndex(f => f.fileName === t._selectedFile && f.repo === t._selectedRepo);
            const index = keep !== -1 ? keep : (t._files.length ? 0 : -1);
            if (index === -1) {
                t._selectedFile = undefined;
                t._fileName.innerHTML = '';
                t.setOpenInFiles(null);
                t._diffViewer.clear?.();
                t.showFilePreview(false);
            } else {
                t.selectFile(index);
                // A long list draws only the rows in view, so the open file is scrolled to, to draw its row, within
                // the list only, since the list itself may be below the page's fold.
                if (!sameList || keep === -1) t.scrollToFile(index, true);
            }
            t.loadRemoteStatus();
            t.autoFetch(repo);
            webui.proxy.reloadProjectFiles();
            document.dispatchEvent(new CustomEvent('app-git-changes'));
        },
        /** The file's row, when it is drawn: a long list draws only the rows in view. */
        getRow(index) {
            return this._filesContainer.querySelector(`.file-row[data-index="${index}"]`);
        },
        /**
         * Draws the rows of the files the filter shows. Plain elements in one pass, since a component per row is slow
         * with hundreds of files, and only those in view in a long list, with space above and below for the rest so it
         * scrolls as the whole list would. `force` draws them again when nothing scrolled, as when a row's details
         * changed.
         */
        drawFiles(force, depth = 0, focus) {
            const t = this;
            const shown = t._shown || [];
            const container = t._filesContainer;
            let first = 0, last = shown.length;
            let pitch = 0, top = 0;
            if (shown.length > drawAllUpTo) {
                pitch = t.rowPitch();
                // Where the list is scrolled to, in rows, by the height the drawn space was made with, since a row's
                // height can change after it is drawn, as fonts and icons load.
                const drawnPitch = t._drawn?.shown === shown && t._drawn.pitch || pitch;
                const inView = Math.ceil((container.clientHeight || 0) / pitch);
                // No further than the last rows, as when the list got shorter while it was scrolled down.
                top = Math.min(container.scrollTop / drawnPitch, Math.max(0, shown.length - inView));
                first = Math.max(0, Math.floor(top) - overscan);
                last = Math.min(shown.length, first + Math.max(inView, overscan) + 2 * overscan);
                if (drawnPitch !== pitch) force = true;
            }
            if (!force && t._drawn && t._drawn.first === first && t._drawn.last === last && t._drawn.shown === shown) return;
            t._drawn = { first, last, shown, pitch };
            // A row with focus that is drawn again gets it back, so moving with the keys or scrolling keeps the place.
            // The draw again after measuring a row is given what had it, since the first draw took it away.
            if (!focus) {
                const active = t.shadowRoot?.activeElement || document.activeElement;
                const focused = container.contains(active) ? active : null;
                focus = {
                    index: focused?.closest('.file-row')?.dataset.index,
                    cls: focused?.classList.contains('revert') ? 'revert' : focused?.classList.contains('include') ? 'include' : 'file',
                };
            }
            let html = pitch ? `<div class="files-space" style="height:${first * pitch}px"></div>` : '';
            for (let at = first; at < last; at++) {
                const index = shown[at];
                const details = t._files[index];
                html += rowHtml(details, index, details.fileName === t._selectedFile && details.repo === t._selectedRepo);
            }
            if (pitch) html += `<div class="files-space" style="height:${(shown.length - last) * pitch}px"></div>`;
            container.innerHTML = html;
            if (pitch) {
                // Kept on the same row when the space above it was made with another height.
                const scrollTop = Math.round(top * pitch);
                if (Math.abs(container.scrollTop - scrollTop) > 1) container.scrollTop = scrollTop;
                // The first draw guesses the row height, so it draws again once a row is measured.
                if (depth < 2 && Math.abs(t.rowPitch() - pitch) > 0.5) {
                    t.drawFiles(true, depth + 1, focus);
                    return;
                }
            }
            if (focus.index !== undefined) container.querySelector(`.file-row[data-index="${focus.index}"] .${focus.cls}`)?.focus({ preventScroll: true });
        },
        /** The height of a row and the gap after it, measured once a row is drawn, as text size changes it. */
        rowPitch() {
            const t = this;
            const rows = t._filesContainer.querySelectorAll('.file-row');
            if (rows.length > 1) {
                const measured = rows[1].getBoundingClientRect().top - rows[0].getBoundingClientRect().top;
                if (measured > 0) t._rowPitch = measured;
            }
            return t._rowPitch || 30;
        },
        /** Scrolls a long list so the file's row is drawn and in view, and with `listOnly`, scrolls nothing else. */
        scrollToFile(index, listOnly) {
            const t = this;
            const position = (t._shown || []).indexOf(index);
            if (position === -1 || t.getRow(index)?.offsetParent && t.rowInView(index)) return;
            if ((t._shown || []).length > drawAllUpTo) {
                const pitch = t.rowPitch();
                const container = t._filesContainer;
                const top = position * pitch;
                if (top < container.scrollTop) container.scrollTop = top;
                else if (top + pitch > container.scrollTop + container.clientHeight) container.scrollTop = top + pitch - container.clientHeight;
                t.drawFiles();
            }
            if (!listOnly) t.getRow(index)?.scrollIntoView?.({ block: 'nearest' });
        },
        rowInView(index) {
            const row = this.getRow(index);
            if (!row) return false;
            const box = row.getBoundingClientRect();
            const view = this._filesContainer.getBoundingClientRect();
            return box.top >= view.top && box.bottom <= view.bottom;
        },
        selectFile(index) {
            const t = this;
            const details = t._files[index];
            if (!details) return;
            t._filesContainer.querySelector('.file-row.selected')?.classList.remove('selected');
            const row = t.getRow(index);
            row?.classList.add('selected');
            t._selectedFile = details.fileName;
            t._selectedRepo = details.repo;
            t.loadFileDiff(details);
        },
        setIncludeState(index, state) {
            const t = this;
            const details = t._files[index];
            if (!details) return;
            details.state = state;
            details.isIncluded = state === includeStates.include;
            const select = t.getRow(index)?.querySelector('select.include');
            if (select) {
                select.value = state;
                select.dataset.state = state;
            }
        },
        applyFileFilter() {
            const t = this;
            const filter = (t._fileFilter.value || '').trim().toLowerCase();
            const files = t._files || [];
            t._shown = [];
            files.forEach((details, index) => {
                if (!filter || details.fileName.toLowerCase().includes(filter)) t._shown.push(index);
            });
            t.drawFiles(true);
            t.refreshActions();
        },
        /** The files the filter shows, drawn or not. */
        visibleIndexes() {
            return [...(this._shown || [])];
        },
        confirmRevert(index) {
            const t = this;
            const details = t._files[index];
            if (!details) return;
            const isNew = details.change === 'Add';
            const name = webui.escapeForHTML(details.name);
            const repo = details.repo;
            webui.dialog({
                title: isNew ? 'Delete File' : 'Revert File',
                content: isNew
                    ? `<p>Are you sure you want to permanently delete <strong>${name}</strong>?</p>${dangerNote(`This action cannot be undone.`)}`
                    : `<p>Are you sure you want to discard all uncommitted changes in <strong>${name}</strong>?</p>${dangerNote(`This action cannot be undone.`)}`,
                confirm: isNew ? 'Delete' : 'Revert',
                cancel: 'Cancel',
                onconfirm: async (data, content) => {
                    let result;
                    if (isNew) {
                        result = await webui.proxy.git.deleteFile(repo, details.fileName, msg => content.alert(webui.escapeForHTML(`${msg}`)));
                    } else {
                        result = await webui.proxy.git.restoreFile(repo, details.fileName, msg => content.alert(webui.escapeForHTML(`${msg}`)));
                    }
                    if (result) {
                        t.setAlert(result, 'success');
                        t.loadRepoChanges();
                        return true;
                    }
                }
            }).catch(() => { });
        },
        /** Sizes the commit panes to the visible page, so the file list and preview each scroll on their own. */
        fitPanes() {
            const t = this;
            const panes = t._panes;
            if (!panes || !panes.isConnected) return;
            t._scroller ??= findScroller(t);
            const scroller = t._scroller;
            if (!scroller) return;
            const panesRect = panes.getBoundingClientRect();
            // A hidden tab has no size, so leave it until it shows.
            if (panesRect.width === 0) return;
            const scrollerRect = scroller.getBoundingClientRect();
            const style = getComputedStyle(scroller);
            const bottom = scrollerRect.bottom - (parseFloat(style.borderBottomWidth) || 0) - (parseFloat(style.paddingBottom) || 0);
            // Measured as if the page were scrolled to the top, so scrolling does not change the size.
            const top = panesRect.top + scroller.scrollTop;
            // Borders and padding below the panes, such as the tabs' border, would still make the page scroll.
            // Added up from styles rather than measured, since a measured gap grows as the panes shrink whenever
            // anything else holds this element's height, and each fit would shrink the panes further.
            const below = spaceBelow(panes, t);
            const height = Math.max(minPanesHeight, Math.floor(bottom - top - below));
            if (Math.abs(height - (t._panesHeight || 0)) > 1) {
                t._panesHeight = height;
                panes.style.setProperty('--panes-height', `${height}px`);
            }
        },
        setAlert(msg, severity) {
            let t = this;
            t._alert.setValue(!msg ? null : { theme: severity, text: `${msg}` });
        },
        connected() {
            const t = this;
            liveManagers.add(t);
            listenForJobs();
            // A plugin installed, updated, removed, or turned on or off changes which cards the branch has.
            t._onPluginsChanged ??= () => { if (t._pluginCards) t.loadBranchCards(); };
            window.addEventListener('plugins-changed', t._onPluginsChanged);
            t.showCommitState();
            t.showQueue();
            setTimeout(async () => {
                await whenProxyReady();
                webui.proxy.projects.runWhenLoaded(() => {
                    t.loadRepos();
                    t._restoringTab = t.restoreTab();
                });
            }, 50);
            t._message.addEventListener('input', _ => {
                t.rememberMessage(t._message.value);
                t.refreshActions();
            });
            t._inputPat.addEventListener('input', () => t.refreshActions());
            t._dropdownPatScope.addEventListener('change', () => t.refreshActions());
            t._aiCommit.action = args => t.writeMessage(args);
            // A message is for the open project's selected repo, and is written whatever is shown meanwhile.
            t._aiCommit.job = () => t._repos.value === undefined ? '' : `${webui.projectData?.path ?? ''}|${t._repos.value}`;
            t._review.source = { repo: () => t._repos.value, files: () => t.includedFiles() };
            t.dataset.subscribe = 'app-ai-integrations:syncReviewTab';
            customElements.whenDefined('webui-tabs').then(() => requestAnimationFrame(() => t.syncReviewTab()));
            // The tab chosen is kept with the project, so coming back to it shows the same tab (restoreTab).
            t._tabChosen = false;
            t._tabs.addEventListener('click', ev => {
                const button = ev.composedPath().find(node => node.parentNode === t._tabs && node.getAttribute?.('slot') === 'tabs');
                if (button?.id) t.rememberTab(button.id);
                if (button?.id === 'tab-ignore') t.loadIgnoreFiles();
            });
            t._beforeScript.addEventListener('change', _ => t.chooseBeforeCommit(t._beforeScript.value || ''));
            t._beforeParams.addEventListener('change', _ => t.rememberBeforeCommitValues());
            t._beforeParams.addEventListener('input', _ => t.rememberBeforeCommitValues());
            t._repos.addEventListener('change', async _ => {
                await webui.wait(20);
                await t.restoreMessage();
                t.loadBeforeCommit();
                // The changes don't wait on the branches, so both load at once.
                t.loadRepoChanges();
                t.loadIgnoreFiles();
                await t.loadBranches();
            });
            t._ignoreFile.addEventListener('change', () => {
                const next = t._ignoreFile.value;
                if (!next || next === t._ignoreShown.file) return;
                // Unsaved text is not thrown away by choosing another file: it is saved or reverted first.
                if (t.ignoreDirty()) {
                    t._ignoreFile.value = t._ignoreShown.file;
                    t.setIgnoreState('Save or revert your changes before choosing another file.', 'warning');
                    return;
                }
                t.showIgnoreFile(next);
            });
            t._ignoreText.addEventListener('input', () => t.refreshIgnoreActions());
            t._btnIgnoreSave.addEventListener('click', () => t.saveIgnoreFile());
            t._btnIgnoreRevert.addEventListener('click', () => {
                t._ignoreText.value = t._ignoreSaved;
                t.setIgnoreState('');
                t.refreshIgnoreActions();
            });
            t._btnIgnoreNew.addEventListener('click', () => { t._ignoreNewPanel.hidden = !t._ignoreNewPanel.hidden; });
            t._btnIgnoreCreate.addEventListener('click', () => t.createIgnoreFile());
            t._ignoreNewFolder.addEventListener('keydown', ev => { if (ev.key === 'Enter') t.createIgnoreFile(); });
            t._btnIgnoreCheck.addEventListener('click', () => t.checkIgnorePath());
            t._ignoreCheckPath.addEventListener('keydown', ev => { if (ev.key === 'Enter') t.checkIgnorePath(); });
            t._branchTable.addEventListener('click', async ev => {
                let btn = webui.closest(ev, 'webui-button');
                if (!btn) return;
                let targetBranch = btn.getAttribute('data-branch');
                if (!targetBranch) return;
                let safeBranch = webui.escapeForHTML(targetBranch);
                let repo = t._repos.value;
                if (btn.classList.contains('btn-switch') || btn.classList.contains('btn-new')) {
                    if (t._hasPendingChanges) {
                        t.setAlert('Cannot change branches with uncommitted changes. Please commit or stash your changes first.', 'warning');
                        return;
                    }
                }
                if (btn.classList.contains('btn-switch')) {
                    t.setAlert();
                    let result = await webui.proxy.git.switchBranch(repo, targetBranch, msg => {
                        t.setAlert(msg);
                        t.loadBranches();
                    });
                    if (result) {
                        t.setAlert(result, 'success');
                        await t.loadBranches();
                        t.loadRepoChanges();
                    }
                } else if (btn.classList.contains('btn-new')) {
                    await webui.dialog({
                        title: `Create New Branch from '${safeBranch}'`,
                        content: `<webui-flex column><webui-input-text name="branchName" label="New Branch Name"></webui-input-text></webui-flex>`,
                        confirm: 'Create',
                        cancel: 'Cancel',
                        onconfirm: async (data, content) => {
                            let formData = Object.fromEntries(data);
                            let inputEl = content.querySelector('[name="branchName"]');
                            let branchName = (formData.branchName || (inputEl ? inputEl.value : '')).trim();
                            if (!branchName) return content.alert('Branch name cannot be empty.');
                            let result = await webui.proxy.git.createBranch(repo, branchName, targetBranch, msg => content.alert(webui.escapeForHTML(`${msg}`)));
                            if (result) {
                                t.setAlert(result, 'success');
                                await t.loadBranches();
                                t.loadRepoChanges();
                                return true;
                            }
                        }
                    });
                } else if (btn.classList.contains('btn-merge')) {
                    await webui.dialog({
                        title: 'Merge Branch',
                        content: `<p>Are you sure you want to merge <strong>${safeBranch}</strong> into the current branch (<strong>${webui.escapeForHTML(t._currentBranch)}</strong>)?</p>`,
                        confirm: 'Merge',
                        cancel: 'Cancel',
                        onconfirm: async (data, content) => {
                            let result = await webui.proxy.git.mergeBranch(repo, targetBranch, msg => content.alert(webui.escapeForHTML(`${msg}`)));
                            if (result) {
                                t.setAlert(result, 'success');
                                await t.loadBranches();
                                t.loadRepoChanges();
                                return true;
                            }
                        }
                    });
                } else if (btn.classList.contains('btn-delete')) {
                    await webui.dialog({
                        title: 'Delete Branch',
                        content: targetBranch.startsWith('origin/')
                            ? `<p>Are you sure you want to delete <strong>${safeBranch}</strong> from the remote?</p>${dangerNote(`This removes the branch for everyone using this remote.`)}`
                            : `<p>Are you sure you want to delete the branch <strong>${safeBranch}</strong>?</p>`,
                        confirm: 'Delete',
                        cancel: 'Cancel',
                        onconfirm: async (data, content) => {
                            let unmerged = null;
                            let result = await webui.proxy.git.deleteBranch(repo, targetBranch, msg => {
                                if (/isn't merged/.test(`${msg}`)) unmerged = `${msg}`;
                                else content.alert(webui.escapeForHTML(`${msg}`));
                            });
                            if (unmerged) {
                                // Asked again, with what would be lost, once this dialog has closed.
                                setTimeout(() => t.confirmUnmergedDelete(repo, targetBranch, unmerged), 0);
                                return true;
                            }
                            if (result) {
                                t.setAlert(result, 'success');
                                await t.loadBranches();
                                return true;
                            }
                        }
                    });
                }
            });
            t._btnRevertAll.addEventListener('click', async _ => {
                let repo = t._repos.value;
                if (repo === undefined) return t.setAlert('No repo is set!');
                if (!t._hasPendingChanges) return t.setAlert('No pending changes to revert.', 'info');
                await webui.dialog({
                    title: 'Revert All Changes',
                    content: `
                        <p>Are you sure you want to discard <strong>all</strong> uncommitted changes in this repository?</p>
                        ${dangerNote('This action cannot be undone. All modified tracked files and untracked additions will be deleted. Files you always leave out of commits, and other repositories inside this one, are kept.', true)}
                    `,
                    confirm: 'Revert All',
                    cancel: 'Cancel',
                    onconfirm: async (data, content) => {
                        // Files the user always leaves out of commits, such as local settings, are kept as they are.
                        const prefix = `${repo}/`;
                        const kept = getIgnoredFiles().filter(key => key.startsWith(prefix)).map(key => key.slice(prefix.length));
                        let result = await webui.proxy.git.restoreAll(repo, msg => content.alert(webui.escapeForHTML(`${msg}`)), kept);
                        if (result) {
                            t.setAlert(result, 'success');
                            await t.loadRepoChanges();
                            return true;
                        }
                    }
                });
            });
            t._btnStash.addEventListener('click', async _ => {
                let repo = t._repos.value;
                if (repo === undefined) return t.setAlert('No repo is set!');
                if (!t._hasPendingChanges) return t.setAlert('No pending changes to stash.', 'info');
                t.setAlert('Stashing changes...', 'info');
                let message = t._message.value.trim() || '';
                let result = await webui.proxy.git.stash(repo, message, msg => t.setAlert(msg));
                if (result) {
                    t.setAlert(result, 'success');
                    t.clearMessage();
                    await t.loadRepoChanges();
                }
            });
            t._btnStashPop.addEventListener('click', async _ => {
                let repo = t._repos.value;
                if (repo === undefined) return t.setAlert('No repo is set!');
                t.setAlert('Popping stash...', 'info');
                let result = await webui.proxy.git.stashPop(repo, msg => t.setAlert(msg));
                if (result) {
                    t.setAlert(result, 'success');
                    await t.loadRepoChanges();
                }
            });
            // Applies to the files shown by the filter, and leaves ignored files alone.
            t._btnToggleAll.addEventListener('click', _ => {
                const indexes = t.visibleIndexes().filter(index => t._files[index].state !== includeStates.ignore);
                if (indexes.length === 0) return;
                const includedCount = indexes.filter(index => t._files[index].isIncluded).length;
                const target = includedCount > Math.floor(indexes.length / 2) ? includeStates.exclude : includeStates.include;
                indexes.forEach(index => t.setIncludeState(index, target));
                t.updateCommitStats();
            });
            t._filesContainer.addEventListener('change', ev => {
                const select = ev.target.closest('select.include');
                if (!select) return;
                const index = Number(select.closest('.file-row').dataset.index);
                const details = t._files[index];
                const ignoredFiles = getIgnoredFiles();
                const fullPath = `${details.repo}/${details.fileName}`;
                const ignoredIndex = ignoredFiles.indexOf(fullPath);
                if (select.value === includeStates.ignore) {
                    if (ignoredIndex === -1) ignoredFiles.push(fullPath);
                } else if (ignoredIndex !== -1) {
                    ignoredFiles.splice(ignoredIndex, 1);
                }
                webui.proxy.syncProjectData();
                t.setIncludeState(index, select.value);
                t.updateCommitStats();
            });
            t._filesContainer.addEventListener('click', ev => {
                const button = ev.target.closest('button');
                if (!button) return;
                const index = Number(button.closest('.file-row').dataset.index);
                if (button.classList.contains('revert')) {
                    t.confirmRevert(index);
                } else if (button.classList.contains('file')) {
                    t.selectFile(index);
                }
            });
            // Up and down move through the files shown.
            t._filesContainer.addEventListener('keydown', ev => {
                if (ev.key !== 'ArrowDown' && ev.key !== 'ArrowUp') return;
                const button = ev.target.closest('button.file');
                if (!button) return;
                const visible = t.visibleIndexes();
                const position = visible.indexOf(Number(button.closest('.file-row').dataset.index));
                const next = visible[position + (ev.key === 'ArrowDown' ? 1 : -1)];
                if (next === undefined) return;
                ev.preventDefault();
                t.scrollToFile(next);
                t.getRow(next)?.querySelector('button.file').focus();
                t.selectFile(next);
            });
            t._fileFilter.addEventListener('input', () => t.applyFileFilter());
            // A long list draws the rows coming into view as it scrolls.
            t._filesContainer.addEventListener('scroll', () => {
                if (t._scrollFrame) return;
                t._scrollFrame = requestAnimationFrame(() => {
                    t._scrollFrame = 0;
                    t.drawFiles();
                });
            });
            // Anything above the panes that grows or shrinks moves them, such as the alert or the status lines.
            // Sized in the next frame, since resizing what is observed from inside the callback makes the browser
            // report a ResizeObserver loop.
            t._resizeObserver = new ResizeObserver(() => {
                if (t._fitFrame) return;
                t._fitFrame = requestAnimationFrame(() => {
                    t._fitFrame = 0;
                    t.fitPanes();
                    // The list may now have room for more rows, or fewer.
                    t.drawFiles();
                });
            });
            t._resizeObserver.observe(t);
            t._resizeObserver.observe(t._panes);
            [t._alert, t._remoteStatusContainer, t._repos.parentElement, t.template.querySelector('webui-tabs')].forEach(el => {
                if (el) t._resizeObserver.observe(el);
            });
            webui.wait(() => !!findScroller(t)).then(() => {
                t._scroller = findScroller(t);
                if (t._scroller && t._resizeObserver) t._resizeObserver.observe(t._scroller);
                t.fitPanes();
            });
            // The app's header, footer, and drawers can move the page without resizing anything observed
            // here, so check again now and then. It only measures, and writes when the size changes.
            clearInterval(t._fitTimer);
            t._fitTimer = setInterval(() => {
                if (!document.hidden) t.fitPanes();
            }, 500);
            t._btnFetch.addEventListener('click', async _ => {
                let repo = t._repos.value;
                if (repo === undefined) return t.setAlert('No repo is set!');
                t.setAlert('Fetching updates from remote...', 'info');
                let result = await webui.proxy.git.fetch(repo, msg => t.setAlert(msg));
                if (result) {
                    t.setAlert(result, 'success');
                    await t.loadRemoteStatus();
                }
            });
            whenReady(t._dropdownPatScope).then(() => {
                t._dropdownPatScope.setOptions([
                    { value: 'Project', display: 'Project Level' },
                    { value: 'Global', display: 'Global Level' }
                ]);
                t._dropdownPatScope.value = 'Project';
                t.refreshActions();
            });
            t._btnDeletePat.addEventListener('click', () => {
                const scope = t._dropdownPatScope.value;
                if (scope === 'Project') {
                    if (!webui.getProjectData('git_pat')) return;
                    webui.dialog.confirm(`Confirm you want to delete this project's PAT token.`, async () => {
                        webui.deleteProjectData('git_pat');
                        webui.deleteProjectData(PAT_HOST_KEY);
                        await webui.proxy.saveProjectData();
                        t.loadExistingPat();
                        t.refreshActions();
                        t.setAlert('Project PAT successfully deleted.', 'success');
                        return true;
                    });
                } else {
                    if (!webui.getGlobalData('git_pat')) return;
                    webui.dialog.confirm(`Confirm you want to delete your global PAT token.`, async () => {
                        webui.deleteGlobalData('git_pat');
                        webui.deleteGlobalData(PAT_HOST_KEY);
                        await webui.proxy.saveAppData();
                        t.loadExistingPat();
                        t.refreshActions();
                        t.setAlert('Global PAT successfully deleted.', 'success');
                        return true;
                    });
                }
            });
            t._btnSavePat.addEventListener('click', async () => {
                let token = t._inputPat.value.trim();
                let scope = t._dropdownPatScope.value;
                if (!token) return;
                // The token is only sent to this server, github.com when none is given.
                const host = patHost(t._inputPatHost?.value);
                const setHost = (set, remove) => host ? set(PAT_HOST_KEY, host) : remove(PAT_HOST_KEY);
                if (scope === 'Project') {
                    webui.setProjectData('git_pat', token);
                    setHost(webui.setProjectData.bind(webui), webui.deleteProjectData.bind(webui));
                    await webui.proxy.saveProjectData();
                } else {
                    webui.deleteProjectData('git_pat');
                    webui.deleteProjectData(PAT_HOST_KEY);
                    await webui.proxy.saveProjectData();
                    webui.setGlobalData('git_pat', token);
                    setHost(webui.setGlobalData.bind(webui), webui.deleteGlobalData.bind(webui));
                    await webui.proxy.saveAppData();
                }
                t._inputPat.value = ''
                t._inputPat.placeholder = token.length > 5 ? `${token.substring(0,3)}***${token.substring(token.length-3)}` : token;
                t.refreshActions();
                t.setAlert(`PAT successfully saved to ${scope} scope.`, 'success');
            });
            t._btnCommit.addEventListener('click', async _ => {
                if (t._committing) return;
                t._committing = true;
                try {
                    await t.commit();
                } finally {
                    t._committing = false;
                }
            });
            t._btnPull.addEventListener('click', async _ => {
                t.setAlert();
                let repo = t._repos.value;
                if (repo === undefined) {
                    t.setAlert('No repo is set!');
                    return;
                }
                let result = await webui.proxy.git.pull(repo, msg => t.setAlert(msg));
                if (result) {
                    t.setAlert(result, 'success');
                }
                t.loadRepoChanges();
            });
            t._btnPullOverwrite.addEventListener('click', async _ => {
                t.setAlert();
                let repo = t._repos.value;
                if (repo === undefined) {
                    t.setAlert('No repo is set!');
                    return;
                }
                await webui.dialog({
                    title: 'Force Pull (Overwrite Local)',
                    content: `<p>Are you sure you want to pull and <strong>overwrite all local changes</strong>?</p>${dangerNote(`This action cannot be undone.`)}`,
                    confirm: 'Overwrite',
                    cancel: 'Cancel',
                    onconfirm: async (data, content) => {
                        let result = await webui.proxy.git.pullOverwrite(repo, msg => content.alert(webui.escapeForHTML(`${msg}`)));
                        if (result) {
                            t.setAlert(result, 'success');
                            await t.loadRepoChanges();
                            return true;
                        }
                    }
                });
            });
            t._btnRefresh.addEventListener('click', async _ => {
                await t.loadRepos();
            });
            t._btnPush.addEventListener('click', async _ => {
                t.setAlert();
                let repo = t._repos.value;
                if (repo === undefined) {
                    t.setAlert('No repo is set!');
                    return;
                }
                let result = await webui.proxy.git.push(repo, msg => t.setAlert(msg));
                if (result) {
                    t.setAlert(result, 'success');
                }
                t.loadRemoteStatus();
            });
            t._btnSync.addEventListener('click', async _ => {
                t.setAlert();
                let repo = t._repos.value;
                if (repo === undefined) {
                    t.setAlert('No repo is set!');
                    return;
                }
                let result = await webui.proxy.git.sync(repo, msg => t.setAlert(msg));
                if (result) {
                    t.setAlert(result, 'success');
                }
                t.loadRepoChanges();
            });
        },
        disconnected() {
            const t = this;
            liveManagers.delete(t);
            window.removeEventListener('plugins-changed', t._onPluginsChanged);
            t._resizeObserver?.disconnect();
            t._resizeObserver = null;
            cancelAnimationFrame(t._fitFrame);
            t._fitFrame = 0;
            clearInterval(t._fitTimer);
            clearTimeout(t._ciTimer);
            t._scroller = null;
        },
        shadowTemplate: `
<style type="text/css">
:host {
    display: flex;
    flex-direction: column;
    gap: var(--padding);
}
pre {
    margin:0;
    padding:0;
}
.status {
    padding: var(--padding);
    background: var(--site-background-color);
    color: var(--site-background-offset);
    border: 1px solid var(--color-info);
    border-radius: 4px;
}
.status-lines {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    min-width: 0;
}
.status-line {
    display: flex;
    flex-wrap: wrap;
    column-gap: 1.5rem;
    row-gap: 0.25rem;
}
#val-remote-url {
    overflow-wrap: anywhere;
}
.binary-note {
    opacity: 0.8;
    font-size: 0.9em;
}
.commit-panes {
    display: grid;
    grid-template-columns: minmax(320px, 2fr) 3fr;
    gap: var(--padding);
    height: var(--panes-height, 70vh);
    min-height: 360px;
}
.commit-side,
.preview {
    display: flex;
    flex-direction: column;
    gap: var(--padding);
    min-height: 0;
    min-width: 0;
}
.commit-actions,
.list-tools {
    display: flex;
    align-items: center;
    gap: var(--padding);
}
.commit-actions {
    justify-content: flex-end;
    flex-wrap: wrap;
}
/* The script picker fills the row beside the commit buttons, and wraps above them in a narrow window. */
#before-commit-script {
    flex: 1 1 18em;
    min-width: 0;
}
.commit-controls {
    display: flex;
    align-items: center;
    gap: var(--padding);
    margin-left: auto;
}
.commit-actions:not([data-state="ready"]) .when-ready,
.commit-actions[data-state="ready"] .when-busy,
.commit-actions:not([data-state="queued"]):not([data-state="script"]) .when-cancellable {
    display: none;
}
.commit-state {
    font-weight: bold;
}
.queue-view {
    margin-top: var(--padding);
    overflow-x: auto;
}
.queue-view h2 {
    margin: var(--padding) 0 calc(0.5 * var(--padding));
}
.ignore-panel {
    margin-top: var(--padding);
    display: flex;
    flex-direction: column;
    gap: var(--padding);
    max-width: 60em;
}
.ignore-bar, .ignore-new, .ignore-check, .ignore-actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--padding);
    align-items: center;
}
.ignore-bar > webui-select {
    min-width: 20em;
}
.ignore-new input, .ignore-check input {
    flex: 1 1 16em;
}
.ignore-text {
    width: 100%;
    min-height: 20em;
    box-sizing: border-box;
    padding: 0.5em;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.95em;
}
.ignore-state, .ignore-result {
    margin: 0;
}
.ignore-state[data-severity="danger"], .ignore-state[data-severity="warning"] {
    font-weight: 600;
}
.ignore-state[data-severity="success"] {
    color: var(--success, inherit);
}
.queue-table {
    width: 100%;
    border-collapse: collapse;
}
.queue-table th,
.queue-table td {
    padding: calc(0.5 * var(--padding));
    border-bottom: 1px solid var(--color-background-offset);
    text-align: left;
    vertical-align: top;
}
.queue-message {
    max-width: 30em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}
.queue-detail {
    font-size: 0.9em;
    opacity: 0.8;
}
.before-commit-params {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: calc(0.5 * var(--padding)) var(--padding);
    max-height: 30vh;
    overflow: auto;
}
.before-commit-params:empty {
    display: none;
}
.before-commit-params > webui-input-text,
.before-commit-params > webui-select {
    flex: 1 1 10em;
}
.before-commit-params .note {
    margin: 0;
    font-size: 0.9em;
}
.file-filter {
    flex: 1;
    min-width: 0;
    font: inherit;
    padding: 0.25rem 0.5rem;
    border: 1px solid var(--color-info);
    border-radius: var(--corners);
    background: var(--site-background-color);
    color: var(--site-background-offset);
}
.files {
    flex: 1;
    min-height: 0;
    overflow: auto;
    /* A long list swaps its rows as it scrolls, and the browser moving the scroll to keep a row in place undid that. */
    overflow-anchor: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
}
/* Room for the rows of a long list that aren't drawn. */
.files-space {
    flex: none;
}
.file-row {
    flex: none;
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr) max-content;
    gap: 2px;
    --row-color: var(--color-info);
    --row-color-offset: var(--color-info-offset);
}
.file-row[hidden] {
    display: none;
}
.file-row.add {
    --row-color: var(--color-success);
    --row-color-offset: var(--color-success-offset);
}
.file-row.delete {
    --row-color: var(--color-danger);
    --row-color-offset: var(--color-danger-offset);
}
.file-row.conflict {
    --row-color: var(--color-warning);
    --row-color-offset: var(--color-warning-offset);
}
.file-row select,
.file-row button {
    font: inherit;
    border: none;
    border-radius: var(--corners);
    cursor: pointer;
}
select.include {
    font-size: 0.85em;
    padding: 0 0.25rem;
    background: var(--color-success);
    color: var(--color-success-offset);
}
select.include[data-state="0"] {
    background: var(--color-info);
    color: var(--color-info-offset);
}
select.include[data-state="2"] {
    background: var(--color-warning);
    color: var(--color-warning-offset);
}
button.file {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    min-width: 0;
    padding: 0.2rem 0.5rem;
    text-align: left;
    background: var(--row-color);
    color: var(--row-color-offset);
}
.file-row.selected button.file {
    box-shadow: inset 0 0 0 2px var(--row-color-offset);
}
button.file .name {
    white-space: nowrap;
}
.size, .size-change {
    white-space: nowrap;
    font-size: 0.85em;
    font-weight: normal;
}
.folder {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 0.85em;
    font-weight: normal;
}
.badge {
    padding: 0 0.4em;
    border-radius: var(--corners);
}
button.revert {
    padding: 0 0.5rem;
    background: var(--color-danger);
    color: var(--color-danger-offset);
}
.preview h2 {
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}
.preview webui-content-compare {
    flex: 1;
    min-height: 0;
}
.preview webui-file-preview {
    flex: 1;
    min-height: 0;
    overflow: auto;
}
.preview.showing-file webui-content-compare,
.preview:not(.showing-file) webui-file-preview,
.preview.showing-render webui-content-compare {
    display: none;
}
.preview-head {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-width: 0;
}
.preview-head h2 {
    flex: 1;
    min-width: 0;
}
.render-toggle {
    display: flex;
    flex: none;
}
.render-toggle[hidden],
.preview iframe.rendered[hidden],
.preview .icon-preview[hidden] {
    display: none;
}
.render-toggle button {
    padding: 0.2rem 0.75rem;
    border: 1px solid var(--color-info);
    background: transparent;
    color: inherit;
    cursor: pointer;
}
.render-toggle button:first-child {
    border-radius: var(--corners) 0 0 var(--corners);
}
.render-toggle button:last-child {
    border-radius: 0 var(--corners) var(--corners) 0;
}
.render-toggle button.active {
    background: var(--color-info);
    color: var(--color-info-offset);
}
.open-in-files {
    flex: none;
    padding: 0.2rem 0.75rem;
    border: 1px solid var(--color-info);
    border-radius: var(--corners);
    background: transparent;
    color: inherit;
    cursor: pointer;
}
.open-in-files[hidden] {
    display: none;
}
.preview iframe.rendered {
    flex: 1;
    min-height: 0;
    width: 100%;
    border: 1px solid color-mix(in srgb, currentColor 20%, transparent);
    background: var(--color-background);
}
.preview .icon-preview {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 1rem;
    padding: 1rem;
}
.preview .icon-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 1.5rem;
}
/* Side by side panes are too narrow on small windows, so stack them and let the page scroll. */
@media (max-width: 900px) {
    .commit-panes {
        grid-template-columns: 1fr;
        height: auto;
    }
    .files {
        max-height: 50vh;
    }
    .preview webui-content-compare {
        height: 60vh;
    }
}
</style>
<webui-flex align="center">
    <webui-button theme="info" label="Refresh"></webui-button>
    <webui-select class="hidden" data-bind="project.selectedGitRepo" label="Repo" title="Repos"></webui-select>
    <webui-flex align="center" gap="0.5rem" style="margin-left: auto;">
        <webui-button id="btn-revert-all" theme="danger" label="Revert All"></webui-button>
        <webui-button id="btn-stash" theme="warning" label="Stash"></webui-button>
        <webui-button id="btn-stash-pop" theme="secondary" label="Pop Stash"></webui-button>
    </webui-flex>
</webui-flex>
<webui-flex id="remote-status-container" class="status" justify="space-between" align="center" gap="var(--padding)" wrap>
    <div class="status-lines">
        <div class="status-line">
            <span><strong>Remote URL:</strong> <span id="val-remote-url"></span></span>
            <span><strong>Tracking Branch:</strong> <span id="val-tracking-branch"></span></span>
            <span><strong>Sync Status:</strong> <span id="val-sync-status"></span></span>
        </div>
        <div class="status-line">
            <span><strong>Files to Commit:</strong> <span id="val-commit-files"></span></span>
            <span><strong>Lines Changed:</strong> <span id="val-commit-lines"></span></span>
        </div>
    </div>
    <webui-flex gap="var(--padding)" grow>
        <webui-flex grow></webui-flex>
        <webui-button theme="info" label="Fetch" id="btn-fetch"></webui-button>
        <webui-button theme="tertiary" label="Pull"></webui-button>
        <webui-button theme="danger" label="Force Pull" id="btn-pull-overwrite" title="Pull and overwrite local changes"></webui-button>
        <webui-button theme="secondary" label="Push"></webui-button>
        <webui-button theme="success" label="Sync"></webui-button>
    </webui-flex>
</webui-flex>
<webui-flex id="plugin-branch-cards" column gap="0.5rem"></webui-flex>
<webui-alert></webui-alert>
<webui-tabs theme="secondary" index="0" transition-timing="200">
    <webui-button slot="tabs" id="tab-commit">Commit</webui-button>
    <webui-content slot="content" nodetach>
        <div class="commit-panes">
            <div class="commit-side">
                <webui-input-message theme="title" label="Commit Message" max-height="12em"></webui-input-message>
                <app-ai-action id="ai-commit" integration="git" label="Write with AI" busy-label="Writing the message"></app-ai-action>
                <div class="commit-actions" data-state="ready">
                    <webui-select id="before-commit-script" label="Run Before Commit" title="A script in this project to run before each commit. If it fails, nothing is committed."></webui-select>
                    <div class="commit-controls">
                        <webui-toggle-icon id="toggle-queue" class="when-ready" label="Queue" data-bind="app-git-queue" theme-on="primary" title="Wait for earlier queued commits, so commits run one at a time and in order"></webui-toggle-icon>
                        <webui-toggle-icon id="toggle-sync" class="when-ready" label="Sync after commit" data-bind="app-git-autosync" theme-on="primary"></webui-toggle-icon>
                        <webui-button theme="primary" class="when-ready" label="Commit"></webui-button>
                        <span class="commit-state when-busy" role="status"></span>
                        <webui-button theme="danger" class="when-cancellable" id="btn-cancel-commit" label="Cancel Queue"></webui-button>
                    </div>
                </div>
                <div class="before-commit-params"></div>
                <div class="list-tools">
                    <webui-button theme="info" label="Toggle All" title="Include or exclude every file shown"></webui-button>
                    <input type="search" class="file-filter" placeholder="Filter files" aria-label="Filter files" />
                </div>
                <div class="files"></div>
            </div>
            <div class="preview">
                <div class="preview-head">
                    <h2></h2>
                    <div class="render-toggle" role="group" aria-label="Show the file" hidden>
                        <button type="button" data-mode="raw" title="Show the changes as written">Raw</button>
                        <button type="button" data-mode="preview" title="Show the file drawn, in a sandbox that runs nothing from it">Preview</button>
                    </div>
                    <button type="button" class="open-in-files" title="Open this file in Files, to view or edit all of it" hidden>Open in Files</button>
                </div>
                <webui-content-compare></webui-content-compare>
                <iframe class="rendered" sandbox="" referrerpolicy="no-referrer" title="Preview of the file" hidden></iframe>
                <div class="icon-preview" hidden></div>
                <webui-file-preview nodownload noframes></webui-file-preview>
            </div>
        </div>
    </webui-content>
    <webui-button slot="tabs" id="tab-branches">Branches</webui-button>
    <webui-content slot="content" nodetach id="content-branches">
        <div style="margin-top: var(--padding); overflow-x: auto;">
            <webui-table
                id="branch-table"
                theme="secondary"
                columns="Branch|nameHtml;Updated|updatedDate;:Actions:|actionsHtml"
                column-formats="nameHtml:html;actionsHtml:html"
                sortable="nameHtml;updatedDate"
                data-subscribe="git-branches:setData"
                bordered>
            </webui-table>
        </div>
    </webui-content>
    <webui-button slot="tabs" id="tab-ignore">Ignore</webui-button>
    <webui-content slot="content" nodetach id="content-ignore">
        <div class="ignore-panel">
            <div class="ignore-bar">
                <webui-select id="ignore-file" label=".gitignore file" title="The .gitignore files in this repo"></webui-select>
                <webui-button id="btn-ignore-new" label="New .gitignore" title="Make a .gitignore for a folder that has none"></webui-button>
            </div>
            <div class="ignore-new" hidden>
                <input type="text" id="ignore-new-folder" placeholder="Folder, such as src. Leave empty for the top level" aria-label="Folder for the new .gitignore" />
                <webui-button id="btn-ignore-create" theme="success" label="Create"></webui-button>
            </div>
            <textarea id="ignore-text" class="ignore-text" spellcheck="false" aria-label="Patterns in the chosen .gitignore" placeholder="One pattern per line, such as node_modules/ or *.log. A # starts a comment."></textarea>
            <div class="ignore-actions">
                <webui-button id="btn-ignore-save" theme="primary" label="Save" title="Write the .gitignore file"></webui-button>
                <webui-button id="btn-ignore-revert" label="Revert" title="Put back the text as it was saved"></webui-button>
                <p class="ignore-state" role="status"></p>
            </div>
            <h2>Check a path</h2>
            <div class="ignore-check">
                <input type="text" id="ignore-check-path" placeholder="A file or folder, such as build/app.log" aria-label="Path to check" />
                <webui-button id="btn-ignore-check" label="Check"></webui-button>
            </div>
            <p class="ignore-result" role="status"></p>
            <p class="note">Patterns apply to the folder their .gitignore is in, and to the folders below it. A file that git already tracks stays in the repo, whatever the patterns say.</p>
        </div>
    </webui-content>
    <webui-button slot="tabs" id="tab-remote">Auth</webui-button>
    <webui-content slot="content" nodetach>
        <webui-flex column gap="var(--padding)">
            <h2>Authentication Settings</h2>
            <p class="pa-1">Set your Personal Access Token (PAT) for remote Git operations. It is only sent to the server named here, over https: github.com when none is given.</p>
            <webui-grid columns="1fr minmax(10em, max-content) max-content max-content max-content" gap="var(--padding)" align="end">
                <webui-input-text id="input-git-pat" label="Personal Access Token (PAT)"></webui-input-text>
                <webui-input-text id="input-git-pat-host" label="Server" placeholder="github.com" title="The server the token is for, such as gitlab.example.com. It is never sent to any other."></webui-input-text>
                <webui-select id="dropdown-pat-scope" label="Scope"></webui-select>
                <webui-button id="btn-save-pat" theme="success" label="Save Token"></webui-button>
                <webui-button id="btn-delete-pat" theme="danger" start-icon="trash" label="Delete Token"></webui-button>
            </webui-grid>
        </webui-flex>
    </webui-content>
    <webui-button slot="tabs" id="tab-queue">Queue</webui-button>
    <webui-content slot="content" nodetach>
        <div class="queue-view"></div>
    </webui-content>
</webui-tabs>
`
    });
}
