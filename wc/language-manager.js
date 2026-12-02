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
            t.append(el('h3', {}, 'Installed'), t._list, el('h3', {}, 'Available'), t._available);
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
            const rows = t._installed.map(pack => t.installedCard(pack, remote));
            if (!rows.length) rows.push(el('p', { class: 'none' }, t._loadError || 'No language packs are installed yet.'));
            t._list.replaceChildren(...rows);
            if (t._catalog === null) {
                t._available.replaceChildren(el('webui-alert', { variant: 'warning', show: '' }, `The language catalog couldn't be reached. ${t._catalogError || ''}`.trim()));
                return;
            }
            const installedIds = new Set(t._installed.map(pack => pack.id));
            const available = t._catalog.filter(entry => !installedIds.has(entry.id)).map(entry => t.availableCard(entry, remote));
            if (!available.length) available.push(el('p', { class: 'none' }, 'Every pack in the catalog is installed.'));
            t._available.replaceChildren(...available);
        },
        installedCard(pack, remote) {
            const t = this;
            const card = el('section', { class: 'language-pack', 'data-pack': pack.id });
            card.append(el('h4', {}, `${pack.name} ${pack.version}`));
            if (pack.description) card.append(el('p', {}, pack.description));
            card.append(el('p', { class: 'files' }, `Files: ${(pack.extensions || []).join(', ')}`));
            const server = el('p', { class: pack.server ? 'server found' : 'server missing' });
            server.textContent = pack.server
                ? `Its server, ${pack.command}, is at ${pack.server}.`
                : pack.problem
                    ? `Its server, ${pack.command}, was found but doesn't run: ${pack.problem} Install it with the steps below, then check again.`
                    : `Its server, ${pack.command}, wasn't found. Install it with the steps below, then check again.`;
            card.append(server);
            if (!pack.server && pack.install?.length) card.append(t.steps(pack.install, `Install ${pack.name}`));
            if (pack.server && pack.update?.length) {
                const details = el('details', { class: 'update-steps' });
                details.append(el('summary', {}, 'Update the server'), t.steps(pack.update, `Update ${pack.name}`));
                card.append(details);
            }
            const row = el('div', { class: 'actions', 'data-action-row': '' });
            const check = el('button', { type: 'button', class: 'check-language' }, 'Check Again');
            check.addEventListener('click', () => t.load());
            row.append(check);
            const listed = (t._catalog || []).find(entry => entry.id === pack.id);
            if (!remote && listed && newer(listed.version, pack.version)) {
                const update = el('button', { type: 'button', class: 'update-language' }, `Update to ${listed.version}`);
                update.addEventListener('click', () => t.install(pack.id, update));
                row.append(update);
            }
            if (!remote) {
                const remove = el('button', { type: 'button', class: 'remove-language' }, 'Remove');
                remove.addEventListener('click', () => t.remove(pack, remove));
                row.append(remove);
            }
            if (pack.homepage) {
                const site = el('button', { type: 'button', class: 'language-site' }, 'Website');
                site.addEventListener('click', () => webui.proxy.openUrl(pack.homepage));
                row.append(site);
            }
            card.append(row);
            return card;
        },
        availableCard(entry, remote) {
            const t = this;
            const card = el('section', { class: 'language-pack', 'data-pack': entry.id });
            card.append(el('h4', {}, `${entry.name} ${entry.version}`));
            if (entry.description) card.append(el('p', {}, entry.description));
            if (entry.extensions?.length) card.append(el('p', { class: 'files' }, `Files: ${entry.extensions.join(', ')}`));
            if (!remote) {
                const row = el('div', { class: 'actions', 'data-action-row': '' });
                const install = el('button', { type: 'button', class: 'install-language' }, 'Install');
                install.addEventListener('click', () => t.install(entry.id, install));
                row.append(install);
                card.append(row);
            }
            return card;
        },
        /** A pack's steps, each a command with a Run button that runs it in the Terminal Manager. */
        steps(steps, name) {
            const t = this;
            const list = el('ol', { class: 'steps' });
            for (const step of steps) {
                const item = el('li', { 'data-action-row': '' });
                item.append(el('span', {}, step.title), ' ', el('code', {}, step.command), ' ');
                const run = el('button', { type: 'button', class: 'run-step' }, 'Run');
                run.addEventListener('click', () => t.runStep(name, step.command, run));
                item.append(run);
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
