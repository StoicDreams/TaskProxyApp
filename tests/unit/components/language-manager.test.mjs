import { test, expect, openApp, openTool, calls } from '../support/app.mjs';
import { actionNote } from '../../support/wait.mjs';

// The Plugins tool's Languages tab (wc/language-manager.js): installed language packs and the catalog, from
// services/languages.rs.
const rust = {
    id: 'rust', name: 'Rust', version: '2.1.0', description: 'rust-analyzer for Rust.', homepage: '', extensions: ['.rs'],
    command: 'rust-analyzer', server: '/home/me/.cargo/bin/rust-analyzer',
    install: [{ title: 'Install rust-analyzer', command: 'rustup component add rust-analyzer' }],
    update: [{ title: 'Update rust-analyzer', command: 'rustup update' }],
};
const csharp = { id: 'csharp', name: 'C#', version: '2.0.0', description: 'csharp-ls for C#.', extensions: ['.cs'], pack: 'x', packSignature: 'y' };
const languages = async (page, state) => {
    await openApp(page, state);
    const tab = await openTool(page, 'plugins');
    await tab.locator('webui-button.plugins-tab-languages').click();
    return tab.locator('app-language-manager');
};

test('an installed pack says where its server is, and a missing server shows the steps that install it', async ({ page }) => {
    const manager = await languages(page, { languages: [rust, { ...rust, id: 'ps', name: 'PowerShell', command: 'pwsh-es', server: null }] });
    const found = manager.locator('.languages-installed [data-pack="rust"]');
    await expect(found.locator('.server')).toHaveText('Its server, rust-analyzer, is at /home/me/.cargo/bin/rust-analyzer.');
    await expect(found.locator('.pack-state')).toHaveText('Ready');
    await expect(found.locator('details.update-steps summary')).toHaveText('Update rust-analyzer');
    const missing = manager.locator('.languages-installed [data-pack="ps"]');
    await expect(missing.locator('.pack-state')).toHaveText('Needs its server');
    await expect(missing.locator('.server')).toContainText("wasn't found");
    await expect(missing.locator('h5')).toHaveText('Install pwsh-es');
    await missing.locator('webui-button.run-step').click();
    await expect.poll(() => calls(page, 'run_script').then(list => list.map(call => [call.terminalId, call.scriptContent])))
        .toEqual([['Install PowerShell', 'rustup component add rust-analyzer']]);
});

test('a server that is found but fails its check says why, with its install steps', async ({ page }) => {
    const manager = await languages(page, { languages: [{ ...rust, server: null, problem: "error: Unknown binary 'rust-analyzer' in official toolchain 'stable'." }] });
    const card = manager.locator('.languages-installed [data-pack="rust"]');
    await expect(card.locator('.server')).toHaveText("Its server, rust-analyzer, was found but doesn't run: error: Unknown binary 'rust-analyzer' in official toolchain 'stable'. Install it with the steps below, then check again.");
    await expect(card.locator('.pack-state')).toHaveText("Server doesn't run");
    await expect(card.locator('ol.steps li .step-title')).toHaveText('Install rust-analyzer');
});

test('a pack from the catalog is installed, and an installed one removed', async ({ page }) => {
    const manager = await languages(page, { languages: [rust], languageCatalog: [{ ...rust, pack: 'x', packSignature: 'y' }, { ...csharp, installs: { ...csharp, command: 'csharp-ls' } }] });
    const available = manager.locator('.languages-available [data-pack="csharp"]');
    await expect(available.locator('h4')).toHaveText('C#');
    await expect(available.locator('.pack-version')).toHaveText('Pack 2.0.0');
    await expect(available.locator('.pack-state')).toHaveText('Not installed');
    // Rust is installed already, so it is only listed as installed.
    await expect(manager.locator('.languages-available [data-pack="rust"]')).toHaveCount(0);
    await available.locator('webui-button.install-language').click();
    await expect.poll(() => calls(page, 'language_install')).toEqual([{ id: 'csharp' }]);
    const installed = manager.locator('.languages-installed [data-pack="csharp"]');
    await expect(installed).toBeVisible();
    await actionNote(installed, 'C# 2.0.0 is installed. Install its server with the steps above.');
    await installed.locator('webui-button.remove-language').click();
    await expect.poll(() => calls(page, 'language_remove')).toEqual([{ id: 'csharp' }]);
    await expect(manager.locator('.languages-installed [data-pack="csharp"]')).toHaveCount(0);
    await expect(manager.locator('.languages-available [data-pack="csharp"]')).toBeVisible();
});

test('a newer version in the catalog can be installed over the one installed', async ({ page }) => {
    const manager = await languages(page, { languages: [rust], languageCatalog: [{ ...rust, version: '2.2.0', pack: 'x', packSignature: 'y', installs: { ...rust, version: '2.2.0' } }] });
    const card = manager.locator('.languages-installed [data-pack="rust"]');
    await card.locator('webui-button.update-language').click();
    await expect.poll(() => calls(page, 'language_install')).toEqual([{ id: 'rust' }]);
    await expect(card.locator('.pack-version')).toHaveText('Pack 2.2.0');
    await expect(card.locator('webui-button.update-language')).toHaveCount(0);
});

test('when the catalog can\'t be reached, the installed packs still show', async ({ page }) => {
    await openApp(page, { languages: [rust] });
    await page.evaluate(() => { window.__backend.handlers.language_catalog = () => { throw 'Could not reach the language catalog.'; }; });
    const tab = await openTool(page, 'plugins');
    await tab.locator('webui-button.plugins-tab-languages').click();
    const manager = tab.locator('app-language-manager');
    await expect(manager.locator('.languages-installed [data-pack="rust"]')).toBeVisible();
    await expect(manager.locator('.languages-available webui-alert')).toContainText("The language catalog couldn't be reached. Could not reach the language catalog.");
});

test('the Plugins tool opens on its Languages tab when asked', async ({ page }) => {
    await openApp(page, { languages: [rust] });
    await page.evaluate(() => document.querySelector('app-plugins-drawer').open(undefined, { languages: true }));
    await expect(page.locator('webui-drawer.shared app-language-manager [data-pack="rust"]')).toBeVisible();
});
