"use strict"
{
    /**
     * An AI draft without a <webui-page-segment> wrapper around all of it, which the model can copy from the page it
     * is shown, and which would nest one segment in another once this one wraps it. Kept as it is when it holds
     * other segment tags.
     */
    function unwrapSegment(text) {
        const match = /^\s*<webui-page-segment\b[^>]*>([\s\S]*)<\/webui-page-segment>\s*$/i.exec(text);
        if (!match || /<\/?webui-page-segment\b/i.test(match[1])) return text;
        return match[1].trim();
    }
    const SEGMENT = 'segment';
    const LINE_BREAK = 'line break';
    const HEADINGS = ['h1', 'h2', 'h3', 'h4', 'h5', 'h6'];
    const TYPES = [SEGMENT, ...HEADINGS, LINE_BREAK];
    const SEGMENT_OPEN = '<webui-page-segment>';
    const SEGMENT_CLOSE = '</webui-page-segment>';
    const LINE_BREAK_MARKDOWN = '<webui-line></webui-line>';
    // Pages are files in .taskproxy/pages, so their relative images and videos load from there in the project.
    const PAGES_FOLDER = '.taskproxy/pages';
    let mediaBase;
    let mediaBaseLoad;
    function loadMediaBase() {
        mediaBaseLoad ??= (async () => {
            await whenProxyReady();
            mediaBase = await webui.proxy.fileServerBase(() => undefined);
        })();
        return mediaBaseLoad;
    }
    function pageHtml(markdown) {
        return sanitizeProjectHtml(webui.applyAppDataToContent(withoutAppTokens(markdown)), { mediaBase, mediaFrom: PAGES_FOLDER });
    }
    /**
     * Works out a segment's type and text from its markdown. `exact` is true when the markdown is
     * already in that type's form, so it can be kept as written until the text or type changes.
     */
    function parseSegment(markdown) {
        const trimmed = (markdown || '').trim();
        if (/^<webui-line\s*>\s*<\/webui-line>$/i.test(trimmed)) {
            return { type: LINE_BREAK, text: '', exact: true };
        }
        // A heading is one line. Text such as #hashtag, with no space, is not a heading.
        const heading = trimmed.match(/^(#{1,6})[ \t]+(.*)$/);
        if (heading && !trimmed.includes('\n')) {
            return { type: HEADINGS[heading[1].length - 1], text: heading[2].trim(), exact: true };
        }
        const segment = trimmed.match(/^(<webui-page-segment\b[^>]*>)([\s\S]*)<\/webui-page-segment>$/i);
        if (segment && !/<\/?webui-page-segment\b/i.test(segment[2])) {
            return { type: SEGMENT, open: segment[1], text: segment[2].trim(), exact: true };
        }
        // Anything else is content that belongs inside a page segment.
        return { type: SEGMENT, text: trimmed, exact: false };
    }
    function isHeading(type) {
        return HEADINGS.includes(type);
    }
    webui.define("app-markdown-segment", {
        linkCss: true,
        preload: 'switch button flex input-text input-message content',
        constructor() {
            const t = this;
            t._content = t.template.querySelector('webui-content');
            t._btnEdit = t.template.querySelector('#btn-edit');
            t._btnUndo = t.template.querySelector('#btn-undo');
            t._btnDelete = t.template.querySelector('#btn-delete');
            t._inputMessage = t.template.querySelector('webui-input-message');
            t._inputText = t.template.querySelector('webui-input-text');
            t._type = t.template.querySelector('webui-switch');
            t._inputOptions = t.template.querySelector('.input-options');
            t._ai = t.template.querySelector('#ai-segment');
            t._isEditing = false;
            t._parsed = parseSegment('');
            t._segmentType = SEGMENT;
            t._inputValue = '';
        },
        /**
         * This segment's markdown as the page's file has it, which Revert puts back: what it was made with, unless the
         * page sets it, as for a new segment (empty) or one brought back with the page's unsaved changes.
         */
        getSavedMarkdown() {
            const t = this;
            return t._saved ?? t.dataset.saved ?? t.dataset.markdown ?? '';
        },
        setSavedMarkdown(value) {
            this._saved = `${value ?? ''}`;
            this.showChanged();
        },
        /** Whether this segment differs from the page's file. */
        isChanged() {
            return this.getMarkdown().trim() !== this.getSavedMarkdown().trim();
        },
        /**
         * Marks this segment changed or not, enables Revert only when there is something to revert, and tells the page,
         * which keeps its unsaved changes (wc/page-handler.js).
         */
        showChanged() {
            const t = this;
            const changed = t.isChanged();
            t.classList.toggle('changed', changed);
            t._btnUndo.toggleAttribute('disabled', !changed);
            t._btnUndo.setAttribute('title', changed ? 'Revert this segment to how the page is saved, and close' : 'This segment has no changes to revert');
            t.dispatchEvent(new CustomEvent('segment-change', { bubbles: true }));
        },
        /** Shows the editor's markdown as it will look, while editing. */
        showLive() {
            const t = this;
            clearTimeout(t._liveTimer);
            t._liveTimer = 0;
            if (!t._isEditing) return;
            t._content.setHtml(pageHtml(t.buildFinalMarkdown()));
        },
        /**
         * Shows the preview once typing pauses briefly. Parsing, cleaning and drawing the whole segment on every key
         * made typing in a long segment lag.
         */
        showLiveSoon() {
            const t = this;
            clearTimeout(t._liveTimer);
            t._liveTimer = setTimeout(() => t.showLive(), 120);
        },
        /**
         * Writes this segment with AI from what the user asked, with the whole page as context, into the editor. Undo
         * puts back what was there before editing.
         */
        async writeWithAi({ model, requestId, asked, isCurrent }) {
            const t = this;
            const type = t._segmentType;
            // A line break has no text, so a draft for it would go nowhere.
            if (type === LINE_BREAK) throw 'A line break has no text to write. Choose Segment or a heading first.';
            const heading = isHeading(type);
            const current = heading ? t._inputText.value : t._inputMessage.value;
            const marker = '[THE PART TO WRITE]';
            const segments = [...(t.parentNode?.children || [])].filter(node => node.localName === 'app-markdown-segment');
            const page = segments.map(segment => segment === t ? marker : segment.getMarkdown()).filter(Boolean).join('\n\n');
            const title = webui.getData('page-title') || '';
            const context = `The page${title ? `, "${title}"` : ''}, with ${marker} where the part goes:\n\n${page}`;
            const request = `${asked}\n\n${heading ? 'It is a heading: reply with the heading text only, on one line.' : 'Reply with the markdown for that part only, without the <webui-page-segment> tags around it.'}${current.trim() ? `\n\nWhat the part says now:\n\n${current}` : ''}`;
            const draft = await webui.proxy.ai.write({ integration: 'pages', model, requestId, request, context });
            if (!isCurrent()) return;
            if (!t._isEditing || !t.isConnected) throw 'The editor was closed before AI finished, so the draft wasn\'t used. Edit the part and Write with AI again.';
            // What was typed while it wrote is kept, and the draft, written from the text before, is not used.
            const now = heading ? t._inputText.value : t._inputMessage.value;
            if (t._segmentType !== type || now !== current) throw 'This part changed while AI was writing, so the draft wasn\'t used, to keep your changes. Write with AI again to start from it as it is now.';
            const text = unwrapSegment(typeof draft === 'string' ? draft : '');
            const line = text.split('\n').map(part => part.replace(/^#+\s*/, '').trim()).find(Boolean);
            if (!text.trim() || (heading && !line)) throw 'The AI answer was empty, so this part was left as it was. Try again, or with another model.';
            // A segment tag left in it would end this part, or start another inside it, once saved, breaking the page.
            if (/<\/?webui-page-segment\b/i.test(text)) throw 'The AI answer held page segment tags, which would break the page when saved, so this part was left as it was. Try again, or with another model.';
            if (heading) t._inputText.value = line;
            else t._inputMessage.value = text;
            t.showLive();
            t.showChanged();
        },
        /** The markdown for the type and text in the editor. */
        buildFinalMarkdown() {
            const t = this;
            const type = t._segmentType;
            if (type === LINE_BREAK) return LINE_BREAK_MARKDOWN;
            const text = isHeading(type) ? t._inputText.value : t._inputMessage.value;
            t._inputValue = text;
            // Unchanged markdown keeps how it was written, such as its spacing and attributes.
            if (t._parsed.exact && type === t._parsed.type && text === t._parsed.text) {
                return t._markdown.trim();
            }
            if (isHeading(type)) {
                return `${'#'.repeat(HEADINGS.indexOf(type) + 1)} ${text.replace(/\s*\n\s*/g, ' ').trim()}`;
            }
            const open = t._parsed.type === SEGMENT && t._parsed.open ? t._parsed.open : SEGMENT_OPEN;
            return `${open}\n\n${text.trim()}\n\n${SEGMENT_CLOSE}`;
        },
        connected() {
            const t = this;
            if (t._skipReconnect) {
                return;
            }
            // The switch can still be loading, even though it is preloaded, so wait for it before using it.
            if (typeof t._type.setOptions !== 'function') {
                customElements.whenDefined('webui-switch').then(() => {
                    customElements.upgrade(t._type);
                    if (t.isConnected) t.connected();
                });
                return;
            }
            t._type.setOptions(TYPES);
            t.setMarkdown(t.dataset.markdown || '');
            const liveUpdate = () => {
                t.showLiveSoon();
                t.showChanged();
            };
            t._ai.action = args => t.writeWithAi(args);
            t._inputMessage.addEventListener('input', liveUpdate);
            t._inputText.addEventListener('input', liveUpdate);
            t._btnEdit.addEventListener('click', _ => {
                t._isEditing = !t._isEditing;
                if (t._isEditing) {
                    t.classList.add('isEditing');
                    t.showChanged();
                } else {
                    t.classList.remove('isEditing');
                    t.setMarkdown(t.buildFinalMarkdown());
                }
            });
            // Puts back the segment as the page's file has it, changes made before this edit included.
            t._btnUndo.addEventListener('click', _ => {
                if (!t._isEditing || !t.isChanged()) return;
                t._isEditing = false;
                t.classList.remove('isEditing');
                t.setMarkdown(t.getSavedMarkdown());
            });
            t._btnDelete.addEventListener('click', _ => {
                // The page leaves this segment out from now on. Leaving the page without saving brings it back.
                t.dispatchEvent(new CustomEvent('segment-delete', { bubbles: true }));
                t.remove();
            });
            t._type.addEventListener('change', _ => {
                const type = t._type.value;
                if (type === t._segmentType) return;
                // The text carries over, so changing the type never loses what was typed.
                t._inputValue = isHeading(t._segmentType) ? t._inputText.value : (t._segmentType === LINE_BREAK ? t._inputValue : t._inputMessage.value);
                t.setSegmentType(type);
                liveUpdate();
            });
        },
        disconnected() {
            const t = this;
            t._skipReconnect = true;
        },
        /** Shows the input for a type, filled with the current text. */
        setSegmentType(type) {
            const t = this;
            t._segmentType = TYPES.includes(type) ? type : SEGMENT;
            if (t._type.value !== t._segmentType) t._type.setValue(t._segmentType);
            t._inputOptions.classList.remove('it-single', 'it-multi');
            // Write with AI writes text, which a line break has none of. Set here, as its own hidden follows the settings.
            t._ai.style.display = t._segmentType === LINE_BREAK ? 'none' : '';
            if (isHeading(t._segmentType)) {
                const text = t._inputValue.replace(/\s*\n\s*/g, ' ').trim();
                if (t._inputText.value !== text) t._inputText.value = text;
                t._inputOptions.classList.add('it-single');
            } else if (t._segmentType === SEGMENT) {
                if (t._inputMessage.value !== t._inputValue) t._inputMessage.value = t._inputValue;
                t._inputOptions.classList.add('it-multi');
            }
        },
        setMarkdown(markdown) {
            const t = this;
            t._markdown = markdown || '';
            t._parsed = parseSegment(t._markdown);
            t._inputValue = t._parsed.text;
            t.setSegmentType(t._parsed.type);
            t.render();
            t.showChanged();
        },
        /** The type shown in the editor: segment, h1 to h6, or line break. */
        getSegmentType() {
            return this._segmentType;
        },
        getMarkdown() {
            const t = this;
            if (t._isEditing) {
                return t.buildFinalMarkdown();
            }
            // Before it connects, which waits for its components to load, a segment still has the markdown it was made with.
            return t._markdown ?? t.dataset.markdown ?? '';
        },
        async render() {
            const t = this;
            await Promise.all([customElements.whenDefined('webui-content'), loadMediaBase()]);
            t._content.setHtml(pageHtml(t._markdown));
        },
        shadowTemplate: `
<style type="text/css">
:host {
display: flex;
align-items: stretch;
position: relative;
width: 100%;
}
.tools {
display: flex;
flex-direction: column;
gap: 4px;
flex: 0 0 36px;
margin-right: var(--padding);
}
.tools webui-button {
flex-grow: 1;
min-height: 36px;
}
#btn-undo { display: none; }
:host(.changed) .tools { box-shadow: inset 3px 0 0 var(--color-warning, #d69e2e); }
:host(.isEditing) #btn-undo { display: inline-flex; }
:host div.content {
position: relative;
display: grid;
grid-template-columns: 1fr;
flex: 1 1 0%;
min-width: 0;
}
:host(.isEditing) div.content {
grid-template-columns: 1fr 1fr;
gap: var(--padding);
}
:host div.input {
display: flex;
flex-direction: column;
align-items: stretch;
gap: var(--padding);
position: relative;
width: 100%;
min-height: 100%;
z-index: 1;
top: 0;
left: 0;
}
:host(:not(.isEditing)) div.input {
display: none;
}
.input-options {
display: flex;
flex-direction: column;
flex-grow: 1;
}
.input-options > webui-input-text,
.input-options > webui-input-message {
flex-grow: 1;
}
.input-options:not(.it-single) > webui-input-text,
.input-options:not(.it-multi) > webui-input-message {
display: none;
}
</style>
<div class="tools">
<webui-button id="btn-edit" class="drag-handle" title="Edit segment. Drag, or press Alt+Up or Alt+Down, to move it" start-icon="pencil" theme="info"></webui-button>
<webui-button id="btn-undo" title="This segment has no changes to revert" disabled start-icon="circle_arrow|rotate:180|bordered|inverted|theme:warning" theme="warning"></webui-button>
</div>
<div class="content">
<div class="input">
<webui-flex align="center" gap="var(--padding)">
<webui-switch label="Segment type"></webui-switch>
<webui-flex grow></webui-flex>
<app-ai-action id="ai-segment" integration="pages" label="Write with AI" ask="What should this part of the page say? Describe it, or how to change what is there now."></app-ai-action>
<webui-button id="btn-delete" theme="danger" start-icon="trash" label="Delete" title="Delete this segment"></webui-button>
</webui-flex>
<div class="input-options">
<webui-input-text aria-label="Heading text"></webui-input-text>
<webui-input-message aria-label="Segment content"></webui-input-message>
</div>
</div>
<webui-content></webui-content>
</div>
`
    });
}
