/*
 * The Plugins tool's Languages tab: the language packs installed and in the catalog (services/languages.rs).
 *
 * A pack says which language server the Files editor starts for which files. Task Proxy never installs a server
 * itself: each installed pack shows whether its server was found, and the steps that install or update it, each run
 * in the Terminal Manager with its Run button.
 */
"use strict"
{
    const el = (tag, attrs = {}, text) => {
        const node = webui.create(tag, attrs);
        if (text !== undefined) node.textContent = text;
        return node;
    };
    const button = (cls, label, onClick, icon, theme) => {
        const node = webui.create('webui-button', { class: cls, label, theme, 'start-icon': icon });
        node.addEventListener('click', onClick);
        return node;
    };
    const STATES = { ready: 'Ready', missing: 'Needs its server', broken: 'Server doesn\'t run', available: 'Not installed' };
    const newer = (a, b) => {
        const parts = text => `${text}`.split('.').map(part => Number.parseInt(part, 10) || 0);
        const [x, y] = [parts(a), parts(b)];
        for (let at = 0; at < Math.max(x.length, y.length); at++) {
            if ((x[at] || 0) !== (y[at] || 0)) return (x[at] || 0) > (y[at] || 0);
        }
        return false;
    };

    webui.define("app-language-manager", {
        constructor() {
            const t = this;
            t._installed = [];
            t._catalog = [];
        },
        connected() {
            const t = this;
            t.replaceChildren(el('p', { class: 'languages-intro' }, 'Language packs give the Files editor completion, errors as you type, go to definition, rename and more, from each language\'s own language server. A server starts only in projects you trust, since it reads the project and can run its code.'));
            t._list = el('div', { class: 'languages-installed' });
            t._available = el('div', { class: 'languages-available' });
            t._installedHead = el('h3', {}, 'Installed');
            t._availableHead = el('h3', {}, 'Available');
            t.append(t._installedHead, t._list, t._availableHead, t._available);
            whenProxyReady().then(() => t.isConnected && t.load());
        },
        async load() {
            const t = this;
            t._list.replaceChildren(el('p', {}, 'Loading…'));
            t._available.replaceChildren(el('p', {}, 'Loading…'));
            const quiet = () => undefined;
            const [installed, catalog] = await Promise.all([
                webui.proxy.languages.installed(err => {
                    t._loadError = `${err}`;
                    return undefined;
                }),
                webui.proxy.languages.catalog(err => {
                    t._catalogError = `${err}`;
                    return quiet();
                }),
            ]);
            if (!t.isConnected) return;
            t._installed = Array.isArray(installed) ? installed : [];
            t._catalog = Array.isArray(catalog) ? catalog : null;
            t.draw();
        },
        draw() {
            const t = this;
            const remote = !!webui.proxy.remote;
            t._installedHead.textContent = t._installed.length ? `Installed (${t._installed.length})` : 'Installed';
            const rows = t._installed.map(pack => t.installedCard(pack, remote));
            if (!rows.length) rows.push(el('p', { class: 'none' }, t._loadError || 'No language packs are installed yet.'));
            t._list.replaceChildren(...rows);
            if (t._catalog === null) {
                t._available.replaceChildren(el('webui-alert', { variant: 'warning', show: '' }, `The language catalog couldn't be reached. ${t._catalogError || ''}`.trim()));
                return;
            }
            const installedIds = new Set(t._installed.map(pack => pack.id));
            const left = t._catalog.filter(entry => !installedIds.has(entry.id));
            t._availableHead.textContent = left.length ? `Available (${left.length})` : 'Available';
            const available = t._catalog.filter(entry => !installedIds.has(entry.id)).map(entry => t.availableCard(entry, remote));
            if (!available.length) available.push(el('p', { class: 'none' }, 'Every pack in the catalog is installed.'));
            t._available.replaceChildren(...available);
        },
        installedCard(pack, remote) {
            const t = this;
            const listed = (t._catalog || []).find(entry => entry.id === pack.id);
            const state = pack.server ? 'ready' : pack.problem ? 'broken' : 'missing';
            const card = t.card(pack, state);
            const server = el('p', { class: pack.server ? 'server found' : 'server missing' });
            server.textContent = pack.server
                ? `Its server, ${pack.command}, is at ${pack.server}.`
                : pack.problem
                    ? `Its server, ${pack.command}, was found but doesn't run: ${pack.problem} Install it with the steps below, then check again.`
                    : `Its server, ${pack.command}, wasn't found. Install it with the steps below, then check again.`;
            // Said in the card, not in an alert, since it stays true until the server is installed and can't be closed.
            card.append(server);
            if (!pack.server && pack.install?.length) {
                card.append(el('h5', {}, `Install ${pack.command}`), t.steps(pack.install, `Install ${pack.name}`));
            }
            if (pack.server && pack.update?.length) {
                const details = el('details', { class: 'update-steps' });
                details.append(el('summary', {}, `Update ${pack.command}`), t.steps(pack.update, `Update ${pack.name}`));
                card.append(details);
            }
            // The primary action on the right, and Remove, the one that takes something away, on the left.
            const row = el('div', { class: 'actions', 'data-action-row': '' });
            if (!remote) {
                const remove = button('remove-language', 'Remove', () => t.remove(pack, remove), 'trash', 'danger');
                row.append(remove);
            }
            if (pack.homepage) row.append(button('language-site', 'Website', () => webui.proxy.openUrl(pack.homepage), 'globe', 'secondary'));
            row.append(button('check-language', pack.server ? 'Check Again' : 'Check for the Server', () => t.load(), 'refresh', 'info'));
            if (!remote && listed && newer(listed.version, pack.version)) {
                const update = button('update-language', `Update Pack to ${listed.version}`, () => t.install(pack.id, update), 'download', 'primary');
                row.append(update);
            }
            card.append(row);
            return card;
        },
        availableCard(entry, remote) {
            const t = this;
            const card = t.card(entry, 'available');
            if (!remote) {
                const row = el('div', { class: 'actions', 'data-action-row': '' });
                const install = button('install-language', 'Install', () => t.install(entry.id, install), 'download', 'success');
                row.append(install);
                card.append(row);
            }
            return card;
        },
        /** A pack's card: its name, the pack's version, a word on its state, what it's for, and the files it's for. */
        card(pack, state) {
            const card = el('section', { class: `language-pack ${state}`, 'data-pack': pack.id });
            const head = el('div', { class: 'pack-head' });
            head.append(
                el('h4', {}, pack.name),
                el('span', { class: 'pack-version', title: 'The language pack\'s version, not its server\'s' }, `Pack ${pack.version}`),
                el('span', { class: `pack-state ${state}` }, STATES[state]),
            );
            card.append(head);
            if (pack.description) card.append(el('p', { class: 'pack-description' }, pack.description));
            const extensions = pack.extensions || [];
            if (extensions.length) {
                const files = el('p', { class: 'files', 'aria-label': `Files: ${extensions.join(', ')}` });
                files.append(...extensions.map(ext => el('code', {}, ext)));
                card.append(files);
            }
            return card;
        },
        /** A pack's steps, each a command with a Run button that runs it in the Terminal Manager. */
        steps(steps, name) {
            const t = this;
            const list = el('ol', { class: 'steps' });
            for (const step of steps) {
                const item = el('li', { 'data-action-row': '' });
                const box = el('div', { class: 'step-command' });
                const run = button('run-step', 'Run', () => t.runStep(name, step.command, run), 'play', 'success');
                box.append(el('pre', {}, step.command), run);
                item.append(el('span', { class: 'step-title' }, step.title), box);
                list.append(item);
            }
            return list;
        },
        async runStep(name, command, button) {
            clearActionNote(button);
            if (!webui.projectData?.id) {
                actionNote(button, 'Open a project first. Its commands run in the Terminal Manager.', 'warning');
                return;
            }
            const helpers = webui.proxy.terminalHelpers;
            helpers.ensureListeners();
            try {
                await helpers.runScript(name, command);
                helpers.getState().activeId = name;
                document.querySelector('app-terminals')?.openDrawer({ run: true, terminalId: name });
            } catch (err) {
                actionNote(button, `${err}`, 'danger');
            }
        },
        async install(id, button) {
            const t = this;
            button.disabled = true;
            const done = await webui.proxy.languages.install(id, err => actionNote(button, `${err}`, 'danger'));
            button.disabled = false;
            if (!done) return;
            await t.load();
            const card = t.querySelector(`.languages-installed [data-pack="${CSS.escape(id)}"] .actions`);
            if (card) actionNote(card.firstElementChild, `${done.name} ${done.version} is installed.${done.server ? '' : ' Install its server with the steps above.'}`, 'success');
        },
        async remove(pack, button) {
            const t = this;
            const removed = await webui.proxy.languages.remove(pack.id, err => actionNote(button, `${err}`, 'danger'));
            if (!removed) return;
            await t.load();
            actionNote(t._list.firstElementChild || t._list, `${pack.name} was removed. Its server stays installed on this computer.`, 'success');
        },
    });
}
