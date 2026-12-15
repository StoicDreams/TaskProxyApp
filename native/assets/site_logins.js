// Run in a website's web view on a click of its key button (native/src/site_logins.rs), never by itself: fills a
// login into the sign-in fields shown ("fill"), or gives back what's typed in them ("read"). Nothing of the page's is
// used before the site is checked, so a page that isn't the login's never sees it.
(how, site, user, password) => {
    'use strict';
    if (location.origin !== site) return ['site'];
    const inputs = [];
    const look = root => {
        for (const el of root.querySelectorAll('*')) {
            if (el instanceof HTMLInputElement && !el.disabled && !el.readOnly && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== 'hidden') inputs.push(el);
            // (Fields inside a component's own open root)
            if (el.shadowRoot) look(el.shadowRoot);
        }
    };
    look(document);
    const asks = (el, what) => (el.getAttribute('autocomplete') || '').toLowerCase().split(/\s+/).includes(what);
    // (A password shown as text by the page's own eye button is still a password)
    const isPassword = el => el.type === 'password' || asks(el, 'current-password');
    const isName = el => ['text', 'email', 'tel'].includes(el.type) && !isPassword(el) && !asks(el, 'one-time-code');
    const named = el => /user|login|e-?mail|account/i.test([el.name, el.id, el.placeholder, el.getAttribute('aria-label')].join(' '));
    const passwords = inputs.filter(isPassword);
    // The password asked for to sign in, else the first that isn't a new one's
    const passwordField = passwords.find(el => asks(el, 'current-password')) || passwords.find(el => !asks(el, 'new-password')) || passwords[0];
    // The name asked for with it: the one marked so, else the nearest before it in its form. With no password shown (a
    // sign-in that asks for the name first), only a field that says it's a name.
    const names = inputs.filter(isName).filter(el => !passwordField || el.form === passwordField.form);
    const before = passwordField ? names.filter(el => inputs.indexOf(el) < inputs.indexOf(passwordField)) : [];
    const nameField = names.find(el => asks(el, 'username')) || before.filter(named).pop() || before.pop()
        || (passwordField ? undefined : names.find(el => asks(el, 'email') || el.type === 'email') || names.find(named));
    if (how === 'read') return ['typed', nameField ? nameField.value : '', passwordField ? passwordField.value : ''];
    const put = (el, value) => {
        // (Through the browser's own setter, and the events typing makes, so the page's framework takes it as typed)
        el.focus();
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value);
        el.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true, inputType: 'insertReplacementText' }));
        el.dispatchEvent(new Event('change', { bubbles: true, composed: true }));
    };
    const filledName = Boolean(nameField && user);
    if (filledName) put(nameField, user);
    if (passwordField) put(passwordField, password);
    return [passwordField ? 'filled' : filledName ? 'name' : 'none'];
}
